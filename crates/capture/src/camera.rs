//! The facecam: a live picture, and its own file next to a recording. The two use the same frames,
//! so the camera runs once, however many use it.

mod direct;

use std::fmt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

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
use objc2_core_foundation::{CFMutableDictionary, CFRetained, kCFBooleanTrue};
use objc2_core_media::{
    CMSampleBuffer, CMVideoFormatDescriptionGetDimensions,
    kCMSampleAttachmentKey_DisplayImmediately,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetHeight, CVPixelBufferGetWidth, kCVPixelBufferHeightKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSActivityOptions, NSArray, NSNumber, NSProcessInfo, NSString, ns_string};

use crate::timeline::{Timeline, now};
use direct::Direct;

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
fn facecam_size(width: i32, height: i32) -> (i32, i32) {
    let scale = (f64::from(HEIGHT) / f64::from(height)).min(1.0);
    let even = |side: i32| (f64::from(side) * scale / 2.0).round() as i32 * 2;
    (even(width), even(height))
}

fn size_of(format: &AVCaptureDeviceFormat) -> (i32, i32) {
    // SAFETY: a plain read of a video format.
    let size = unsafe { CMVideoFormatDescriptionGetDimensions(&format.formatDescription()) };
    (size.width, size.height)
}

/// The smallest format with enough pixels for a facecam.
fn small_format(
    device: &AVCaptureDevice,
    is_usable: impl Fn(&AVCaptureDeviceFormat) -> bool,
) -> Option<Retained<AVCaptureDeviceFormat>> {
    // SAFETY: a plain property read.
    let formats = unsafe { device.formats() };
    let formats = formats.iter().filter(|format| size_of(format).1 >= HEIGHT);
    let formats = formats.filter(|format| is_usable(format));
    formats.min_by_key(|format| {
        let (width, height) = size_of(format);
        (height, width)
    })
}

/// The camera without AVFoundation, unless something needs it: an effect that was turned on in
/// macOS, or pictures that are compressed.
fn without_effects(device: &AVCaptureDevice) -> Option<Direct> {
    // SAFETY: plain property reads.
    unsafe {
        if AVCaptureDevice::isPortraitEffectEnabled()
            || AVCaptureDevice::isStudioLightEnabled()
            || AVCaptureDevice::isBackgroundReplacementEnabled()
            || AVCaptureDevice::isCenterStageEnabled()
        {
            return None;
        }
        let format = small_format(device, |format| {
            let is_plain = [b"420v", b"420f", b"2vuy", b"yuvs"]
                .map(|kind| u32::from_be_bytes(*kind))
                .contains(&format.formatDescription().media_sub_type());
            // Some cameras only send large pictures that often if they are compressed.
            let rates = format.videoSupportedFrameRateRanges();
            is_plain && rates.iter().any(|rate| rate.maxFrameRate() > 29.0)
        })?;
        Direct::find(&device.uniqueID().to_string(), &format.formatDescription())
    }
}

/// A camera that sent nothing for this long is stuck. This happens when a program keeps the neural
/// engine busy, which macOS also needs for the camera.
const STUCK: i64 = 2 * SECOND;
/// Instead of the time of the last picture, while the camera starts.
const STARTING: i64 = i64::MAX;

/// Where the pictures of a camera go.
struct Sink {
    /// When the last one came.
    last: AtomicI64,
    /// Nothing, unless a recording is running.
    file: Mutex<Option<CameraFile>>,
    /// The live picture, if there is one.
    screen: Mutex<Option<Retained<AVSampleBufferVideoRenderer>>>,
}

// SAFETY: the renderer is made for pictures from any thread, and both are behind locks.
unsafe impl Send for Sink {}
// SAFETY: see above.
unsafe impl Sync for Sink {}

impl Sink {
    fn new() -> Self {
        Self {
            last: AtomicI64::new(STARTING),
            file: Mutex::default(),
            screen: Mutex::default(),
        }
    }

    fn take(&self, sample: &CMSampleBuffer) {
        self.last.store(now(), Ordering::Relaxed);
        // First, because nobody misses a live picture later.
        if let Some(file) = &mut *self.file.lock().unwrap() {
            file.add(sample);
        }
        if let Some(screen) = &*self.screen.lock().unwrap() {
            show(screen, sample);
        }
    }
}

/// Shows a picture right away, whatever its time says.
fn show(screen: &AVSampleBufferVideoRenderer, sample: &CMSampleBuffer) {
    // SAFETY: the list holds one changeable dictionary for each picture, and the key takes a
    // boolean.
    unsafe {
        if screen.status() == AVQueuedSampleBufferRenderingStatus::Failed {
            screen.flush();
        }
        if !screen.isReadyForMoreMediaData() {
            return;
        }
        if let Some(all) = sample.sample_attachments_array(true)
            && all.count() > 0
        {
            let first = all.value_at_index(0).cast::<CFMutableDictionary>();
            CFMutableDictionary::set_value(
                first.as_ref(),
                ptr::from_ref(kCMSampleAttachmentKey_DisplayImmediately).cast(),
                kCFBooleanTrue.map_or(ptr::null(), |yes| ptr::from_ref(yes).cast()),
            );
        }
        screen.enqueueSampleBuffer(sample);
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "FrameRecorderCameraOutput"]
    #[ivars = Arc<Sink>]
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
            autoreleasepool(|_| self.ivars().take(sample));
        }
    }
);

/// The camera with the effects of macOS.
struct Session {
    session: Retained<AVCaptureSession>,
    /// The session does not keep it.
    _output: Retained<Output>,
}

// SAFETY: AVCaptureSession may be used from any thread, and `Output` only holds locks.
unsafe impl Send for Session {}
// SAFETY: see above.
unsafe impl Sync for Session {}

impl Session {
    fn new(
        device: &AVCaptureDevice,
        queue: &DispatchQueue,
        sink: Arc<Sink>,
    ) -> Result<Self, Reason> {
        // SAFETY: AVFoundation's constants exist on every macOS we support, and the settings hold
        // the types that it documents for each key.
        unsafe {
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(device)
                .map_err(|error| error.localizedDescription().to_string())?;
            let session = AVCaptureSession::new();
            if !session.canAddInput(&input) {
                return Err("the camera cannot be used".into());
            }
            session.addInput(&input);
            // Without it, the camera keeps its own format, which is fine as well.
            if let Some(format) = small_format(device, |_| true)
                && device.lockForConfiguration().is_ok()
            {
                device.setActiveFormat(&format);
                device.unlockForConfiguration();
            }
            let output: Retained<Output> = msg_send![super(Output::alloc().set_ivars(sink)), init];
            let frames = AVCaptureVideoDataOutput::new();
            let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            let key: &NSString = kCVPixelBufferPixelFormatTypeKey.as_ref();
            let (width, height) = size_of(&device.activeFormat());
            let (width, height) = facecam_size(width, height);
            let (width, height) = (NSNumber::new_i32(width), NSNumber::new_i32(height));
            frames.setVideoSettings(Some(&settings(&[
                (key, &format),
                (kCVPixelBufferWidthKey.as_ref(), &width),
                (kCVPixelBufferHeightKey.as_ref(), &height),
            ])));
            frames.setAlwaysDiscardsLateVideoFrames(true);
            let delegate = ProtocolObject::from_ref(&*output);
            frames.setSampleBufferDelegate_queue(Some(delegate), Some(queue));
            if !session.canAddOutput(&frames) {
                return Err("the camera cannot be used".into());
            }
            session.addOutput(&frames);
            Ok(Self {
                session,
                _output: output,
            })
        }
    }
}

enum Source {
    Direct(Direct),
    Session(Session),
}

impl Source {
    /// Takes a moment, like `stop`.
    fn start(&self, sink: &Arc<Sink>) {
        match self {
            Self::Direct(direct) => direct.start(queue().clone(), sink.clone()),
            // SAFETY: a plain call.
            Self::Session(own) => unsafe { own.session.startRunning() },
        }
        sink.last.store(now(), Ordering::Relaxed);
    }

    fn stop(&self) {
        match self {
            Self::Direct(direct) => direct.stop(),
            // SAFETY: a plain call.
            Self::Session(own) => unsafe { own.session.stopRunning() },
        }
    }
}

/// Where cameras start, stop, and send their pictures. There is one for all, so that a camera has
/// stopped before it starts again.
fn queue() -> &'static DispatchRetained<DispatchQueue> {
    static QUEUE: OnceLock<DispatchRetained<DispatchQueue>> = OnceLock::new();
    QUEUE.get_or_init(|| {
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
        DispatchQueue::new("Frame Recorder camera", Some(&attributes))
    })
}

/// A camera that is on. It turns off when the last copy of this is gone.
#[derive(Clone)]
pub struct Camera(Arc<Running>);

struct Running {
    source: Arc<Source>,
    sink: Arc<Sink>,
    /// Without this, macOS slows the app down while another one is in front.
    activity: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

// SAFETY: the activity is only used to end it, which works from any thread.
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
        // SAFETY: plain lookups with constants that exist on every macOS we support.
        let device = unsafe {
            id.and_then(|id| AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(id)))
                .or_else(|| AVCaptureDevice::defaultDeviceWithMediaType(AVMediaTypeVideo?))
        };
        let device = device.ok_or("no camera is connected")?;
        let sink = Arc::new(Sink::new());
        let source = Arc::new(match without_effects(&device) {
            Some(direct) => Source::Direct(direct),
            None => Source::Session(Session::new(&device, queue(), sink.clone())?),
        });
        let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep
                | NSActivityOptions::LatencyCritical,
            ns_string!("The camera is on"),
        );
        // Starting and stopping takes a moment, so it does not happen on this thread.
        let (starting, pictures) = (source.clone(), sink.clone());
        queue().exec_async(move || starting.start(&pictures));
        Ok(Self(Arc::new(Running {
            source,
            sink,
            activity,
        })))
    }

    /// Shows what the camera sees. There is one such picture at a time.
    pub fn preview(&self) -> Retained<AVSampleBufferDisplayLayer> {
        // SAFETY: plain calls.
        unsafe {
            let layer = AVSampleBufferDisplayLayer::new();
            if let Some(fill) = AVLayerVideoGravityResizeAspectFill {
                layer.setVideoGravity(fill);
            }
            *self.0.sink.screen.lock().unwrap() = Some(layer.sampleBufferRenderer());
            layer
        }
    }

    /// Turns the camera off and on again if it is stuck.
    pub(crate) fn look_after(&self) {
        let last = &self.0.sink.last;
        if now().saturating_sub(last.load(Ordering::Relaxed)) > STUCK {
            last.store(STARTING, Ordering::Relaxed);
            let camera = self.clone();
            queue().exec_async(move || {
                camera.0.source.stop();
                camera.0.source.start(&camera.0.sink);
            });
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
        *self.0.sink.file.lock().unwrap() = Some(file);
    }

    /// Completes the file at `end`, and returns it if the camera sent anything.
    pub(crate) fn finish(&self, end: i64) -> Option<PathBuf> {
        let file = self.0.sink.file.lock().unwrap().take()?;
        autoreleasepool(|_| file.finish(end))
    }

    /// Stops writing and deletes the file.
    pub(crate) fn discard(&self) {
        let file = self.0.sink.file.lock().unwrap().take();
        if let Some(file) = file {
            file.remove();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: it comes from `beginActivityWithOptions_reason`, and is ended once.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.activity) };
        let source = self.source.clone();
        queue().exec_async(move || source.stop());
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
        let width = CVPixelBufferGetWidth(picture) as i32;
        let (width, height) = facecam_size(width, CVPixelBufferGetHeight(picture) as i32);
        // SAFETY: AVFoundation's constants exist on every macOS we support.
        unsafe {
            let writer = create_writer(path, AVFileTypeQuickTimeMovie.unwrap())?;
            let video_settings =
                media::video_settings(width as u32, height as u32, Codec::Hevc, true);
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
