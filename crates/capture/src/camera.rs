//! The facecam: a live picture, and its own file next to a recording. The two use the same frames,
//! so the camera runs once, however many use it.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use dispatch2::{
    DispatchAutoReleaseFrequency, DispatchQoS, DispatchQueue, DispatchQueueAttr, DispatchRetained,
};
use media::{
    Codec, Reason, SECOND, create_writer, finish_writer, guarded, settings, start_writer, time,
};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::*;
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMSampleBuffer, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetHeight, CVPixelBufferGetWidth, kCVPixelBufferHeightKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSActivityOptions, NSArray, NSNumber, NSProcessInfo, NSString, ns_string};

use crate::timeline::Timeline;

/// What replaces the extension of a video for its facecam.
const EXTENSION: &str = "camera.mov";

/// Pixels. Enough for a facecam, which is never as large as the screen.
const HEIGHT: i32 = 720;

/// The connected cameras, each with its ID and name.
pub fn cameras() -> Vec<(String, String)> {
    // SAFETY: plain lookups.
    unsafe {
        let types = [
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            AVCaptureDeviceTypeExternal,
            AVCaptureDeviceTypeContinuityCamera,
        ];
        let session =
            AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
                &NSArray::from_slice(&types),
                AVMediaTypeVideo,
                AVCaptureDevicePosition::Unspecified,
            );
        let devices = session.devices();
        let devices = devices.iter();
        devices
            .map(|d| (d.uniqueID().to_string(), d.localizedName().to_string()))
            .collect()
    }
}

/// The shape of the camera's picture, but not larger than a facecam needs.
fn facecam_size(device: &AVCaptureDevice) -> (i32, i32) {
    // SAFETY: plain property reads.
    let size = unsafe {
        CMVideoFormatDescriptionGetDimensions(&device.activeFormat().formatDescription())
    };
    let scale = (f64::from(HEIGHT) / f64::from(size.height)).min(1.0);
    let even = |side: i32| (f64::from(side) * scale / 2.0).round() as i32 * 2;
    (even(size.width), even(size.height))
}

/// Makes the camera send no more pixels than a facecam needs.
fn use_small_format(device: &AVCaptureDevice) {
    // SAFETY: plain calls, and the format is one of the camera's own.
    unsafe {
        let height = |format: &AVCaptureDeviceFormat| {
            CMVideoFormatDescriptionGetDimensions(&format.formatDescription()).height
        };
        let formats = device.formats();
        let formats = formats.iter().filter(|format| height(format) >= HEIGHT);
        let smallest = formats.min_by_key(|format| height(format));
        // Without it, the camera keeps its own format, which is fine as well.
        if let Some(format) = smallest
            && device.lockForConfiguration().is_ok()
        {
            device.setActiveFormat(&format);
            device.unlockForConfiguration();
        }
    }
}

/// Where the frames go. Nowhere, unless a recording is running.
#[derive(Default)]
struct Ivars {
    file: Mutex<Option<CameraFile>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "FrameRecorderCameraOutput"]
    #[ivars = Ivars]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Output {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(
            &self,
            _: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _: &AVCaptureConnection,
        ) {
            if let Some(file) = &mut *self.ivars().file.lock().unwrap() {
                autoreleasepool(|_| file.add(sample));
            }
        }
    }
);

/// A camera that is on. It turns off when the last copy of this is gone.
#[derive(Clone)]
pub struct Camera(Arc<Running>);

struct Running {
    session: Retained<AVCaptureSession>,
    output: Retained<Output>,
    /// Without this, macOS slows the app down while another one is in front.
    activity: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    /// Starting and stopping takes a moment, so it does not happen on the caller's thread.
    queue: DispatchRetained<DispatchQueue>,
}

// SAFETY: AVCaptureSession may be used from any thread, and `Output` only holds a lock.
unsafe impl Send for Running {}
// SAFETY: see above.
unsafe impl Sync for Running {}

impl fmt::Debug for Camera {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Camera")
    }
}

impl Camera {
    /// Turns on the camera with this ID, or the one macOS prefers. Needs the camera permission.
    pub fn start(id: Option<&str>) -> Result<Self, Reason> {
        // SAFETY: AVFoundation's constants exist on every macOS we support, and the settings hold
        // the types that it documents for each key.
        unsafe {
            let chosen =
                id.and_then(|id| AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(id)));
            let device =
                chosen.or_else(|| AVCaptureDevice::defaultDeviceWithMediaType(AVMediaTypeVideo?));
            let device = device.ok_or("no camera is connected")?;
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
                .map_err(|error| error.localizedDescription().to_string())?;
            let session = AVCaptureSession::new();
            if !session.canAddInput(&input) {
                return Err("the camera cannot be used".into());
            }
            session.addInput(&input);
            use_small_format(&device);

            // Frees what a frame leaves behind right after it. With frames coming all the time, it
            // would pile up otherwise. A busy Mac must not make the camera stutter either.
            let attributes = DispatchQueueAttr::with_qos_class(
                Some(&DispatchQueueAttr::with_autorelease_frequency(
                    DispatchQueueAttr::SERIAL,
                    DispatchAutoReleaseFrequency::WORK_ITEM,
                )),
                DispatchQoS::UserInteractive,
                0,
            );
            let queue = DispatchQueue::new("Frame Recorder camera", Some(&attributes));
            let output: Retained<Output> =
                msg_send![super(Output::alloc().set_ivars(Ivars::default())), init];
            let frames = AVCaptureVideoDataOutput::new();
            let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            let key: &NSString = kCVPixelBufferPixelFormatTypeKey.as_ref();
            let (width, height) = facecam_size(&device);
            let (width, height) = (NSNumber::new_i32(width), NSNumber::new_i32(height));
            frames.setVideoSettings(Some(&settings(&[
                (key, &format),
                (kCVPixelBufferWidthKey.as_ref(), &width),
                (kCVPixelBufferHeightKey.as_ref(), &height),
            ])));
            frames.setAlwaysDiscardsLateVideoFrames(true);
            frames.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*output)),
                Some(&queue),
            );
            if !session.canAddOutput(&frames) {
                return Err("the camera cannot be used".into());
            }
            session.addOutput(&frames);
            let running = Arc::new(Running {
                session,
                output,
                activity: NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                    NSActivityOptions::UserInitiatedAllowingIdleSystemSleep
                        | NSActivityOptions::LatencyCritical,
                    ns_string!("The camera is on"),
                ),
                queue,
            });
            let starting = running.clone();
            running
                .queue
                .exec_async(move || starting.session.startRunning());
            Ok(Self(running))
        }
    }

    /// Shows what the camera sees, like a mirror.
    pub fn preview(&self) -> Retained<AVCaptureVideoPreviewLayer> {
        // SAFETY: plain calls.
        unsafe {
            let layer = AVCaptureVideoPreviewLayer::layerWithSession(&self.0.session);
            if let Some(fill) = AVLayerVideoGravityResizeAspectFill {
                layer.setVideoGravity(fill);
            }
            if let Some(connection) = layer.connection().filter(|c| c.isVideoMirroringSupported()) {
                connection.setAutomaticallyAdjustsVideoMirroring(false);
                connection.setVideoMirrored(true);
            }
            layer
        }
    }

    /// Writes the facecam of the recording `video` from now on, in the time of `timeline`.
    pub(crate) fn record(&self, video: &Path, timeline: Arc<Timeline>) {
        let file = CameraFile {
            path: video.with_extension(EXTENSION),
            timeline,
            writer: None,
            last: -1,
        };
        *self.0.output.ivars().file.lock().unwrap() = Some(file);
    }

    /// Completes the file at `end`, and returns it if the camera sent anything.
    pub(crate) fn finish(&self, end: i64) -> Option<PathBuf> {
        let file = self.0.output.ivars().file.lock().unwrap().take()?;
        autoreleasepool(|_| file.finish(end))
    }

    /// Stops writing and deletes the file.
    pub(crate) fn discard(&self) {
        let file = self.0.output.ivars().file.lock().unwrap().take();
        if let Some(file) = file {
            file.remove();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: it comes from `beginActivityWithOptions_reason`, and is ended once.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.activity) };
        // SAFETY: a plain call. The session is retained until it has stopped.
        let session = Stopping(self.session.clone());
        self.queue.exec_async(move || session.stop());
    }
}

struct Stopping(Retained<AVCaptureSession>);

// SAFETY: AVCaptureSession may be used from any thread.
unsafe impl Send for Stopping {}

impl Stopping {
    fn stop(self) {
        // SAFETY: a plain call.
        unsafe { self.0.stopRunning() };
    }
}

struct CameraFile {
    path: PathBuf,
    timeline: Arc<Timeline>,
    /// Created with the first frame, which shows the size. An error ends only this file.
    writer: Option<Result<Writer, Reason>>,
    last: i64,
}

struct Writer {
    writer: Retained<AVAssetWriter>,
    input: Retained<AVAssetWriterInput>,
    pixels: Retained<AVAssetWriterInputPixelBufferAdaptor>,
}

// SAFETY: these objects may move between threads. They live behind the lock in `Ivars`.
unsafe impl Send for Writer {}

impl CameraFile {
    fn add(&mut self, sample: &CMSampleBuffer) {
        // SAFETY: plain property reads.
        let (picture, shown) = unsafe { (sample.image_buffer(), sample.presentation_time_stamp()) };
        let Some(picture) = picture.filter(|_| shown.timescale > 0) else {
            return;
        };
        // The camera uses the same clock as the screen.
        let shown = i128::from(shown.value) * i128::from(SECOND) / i128::from(shown.timescale);
        let Some(at) = self
            .timeline
            .at(shown as i64)
            .filter(|at| *at >= 0 && *at > self.last)
        else {
            return;
        };
        let writer = self.writer.get_or_insert_with(|| {
            let _ = std::fs::remove_file(&self.path);
            Writer::create(&self.path, &picture)
        });
        if let Ok(open) = writer {
            match open.add(&picture, at) {
                Ok(()) => self.last = at,
                Err(error) => *writer = Err(error),
            }
        }
    }

    fn finish(self, end: i64) -> Option<PathBuf> {
        let Writer { writer, input, .. } = self.writer?.ok()?;
        // SAFETY: a plain call, guarded against a failed writer.
        guarded(|| unsafe { input.markAsFinished() }).ok()?;
        finish_writer(&writer, end.max(self.last + 1)).ok()?;
        Some(self.path)
    }

    fn remove(self) {
        if let Some(Ok(open)) = &self.writer {
            // SAFETY: a plain call, guarded against a failed writer.
            let _ = guarded(|| unsafe { open.writer.cancelWriting() });
        }
        let _ = std::fs::remove_file(self.path);
    }
}

impl Writer {
    fn create(path: &Path, picture: &CVPixelBuffer) -> Result<Self, Reason> {
        let width = CVPixelBufferGetWidth(picture) as u32;
        let height = CVPixelBufferGetHeight(picture) as u32;
        // SAFETY: AVFoundation's constants exist on every macOS we support.
        unsafe {
            let writer = create_writer(path, AVFileTypeQuickTimeMovie.unwrap())?;
            let video_settings = media::video_settings(width, height, Codec::Hevc, true);
            let input = guarded(|| {
                AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    AVMediaTypeVideo.unwrap(),
                    Some(&video_settings),
                )
            })?;
            input.setExpectsMediaDataInRealTime(true);
            let pixels = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&input, None);
            guarded(|| writer.addInput(&input))?;
            start_writer(&writer)?;
            Ok(Self {
                writer,
                input,
                pixels,
            })
        }
    }

    fn add(&self, picture: &CFRetained<CVPixelBuffer>, at: i64) -> Result<(), Reason> {
        // SAFETY: plain calls, guarded against a failed writer.
        unsafe {
            // A frame less does not matter. Waiting would hold up the camera.
            let is_written = !self.input.isReadyForMoreMediaData()
                || guarded(|| {
                    self.pixels
                        .appendPixelBuffer_withPresentationTime(picture, time(at, SECOND))
                })?;
            if is_written {
                Ok(())
            } else {
                Err(media::reason(&self.writer))
            }
        }
    }
}
