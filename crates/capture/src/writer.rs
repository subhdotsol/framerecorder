//! Writes the video file with AVAssetWriter. Frames are passed on without copying their pixels.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::thread::sleep;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_av_foundation::*;
use objc2_core_foundation::CFRetained;
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, kCVImageBufferTransferFunction_sRGB,
    kCVImageBufferTransferFunctionKey,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use screencapturekit::prelude::CMSampleBuffer as Sample;

use crate::Codec;
use crate::sound::{Converter, SoundFile, Track};
use crate::timeline::Timeline;

pub(crate) const SECOND: i64 = 1_000_000_000;
/// The rate the video is meant for. Sets the bitrate and the length of the last frame.
const VIDEO_FPS: i64 = 60;
/// Seconds. At most this much is lost if the app is killed.
const PIECE: i64 = 5;

pub(crate) fn time(value: i64, timescale: i64) -> CMTime {
    // SAFETY: plain values.
    unsafe { CMTime::new(value, timescale as i32) }
}

/// Why the file could not be written.
pub(crate) type Reason = String;

/// AVAssetWriter throws when it is used after a failure, and it can fail at any moment.
pub(crate) fn guarded<T>(call: impl FnOnce() -> T) -> Result<T, Reason> {
    objc2::exception::catch(AssertUnwindSafe(call))
        .map_err(|exception| exception.map_or_else(unknown, |e| e.to_string()))
}

pub(crate) fn settings(
    entries: &[(&NSString, &AnyObject)],
) -> Retained<NSDictionary<NSString, AnyObject>> {
    let (keys, values): (Vec<_>, Vec<_>) = entries.iter().copied().unzip();
    NSDictionary::from_slices(&keys, &values)
}

/// Where sound comes from. The number is its place in a mix.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SoundSource {
    System = 0,
    Microphone = 1,
}

/// The sources that a recording has.
#[derive(Clone, Copy)]
pub(crate) struct Sources {
    pub system: bool,
    pub microphone: bool,
}

pub(crate) struct Writer {
    writer: Retained<AVAssetWriter>,
    video: Retained<AVAssetWriterInput>,
    pixels: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    /// All sound together, so that the video can be played as it is.
    sound: Option<Track>,
    /// Each source on its own, for editing. Only there if there is more than one.
    files: [Option<SoundFile>; 2],
    converters: [Converter; 2],
    timeline: Arc<Timeline>,
    /// The last frame and its video time. Written again while the screen is still.
    last: Option<(CFRetained<CVPixelBuffer>, i64)>,
    pub frames: u64,
    /// Frames that came while the encoder was too busy to take them.
    pub skipped: u64,
    error: Option<Reason>,
}

// SAFETY: these objects may move between threads. Access is one thread at a time, as `Writer` is
// not `Sync` and lives behind a lock.
unsafe impl Send for Writer {}

impl Writer {
    pub fn create(
        path: &Path,
        size: (u32, u32),
        codec: Codec,
        sources: Sources,
        timeline: Arc<Timeline>,
    ) -> Result<Self, Reason> {
        // Without the pool, a leftover reference keeps the encoder and its 200 MB alive.
        autoreleasepool(|_| Self::create_in_pool(path, size, codec, sources, timeline))
    }

    fn create_in_pool(
        path: &Path,
        (width, height): (u32, u32),
        codec: Codec,
        sources: Sources,
        timeline: Arc<Timeline>,
    ) -> Result<Self, Reason> {
        let is_mov = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mov"));
        // SAFETY: AVFoundation's constants exist on every macOS we support, and the settings hold
        // the types that it documents for each key.
        unsafe {
            let file_type = if is_mov {
                AVFileTypeQuickTimeMovie
            } else {
                AVFileTypeMPEG4
            };
            let writer = create_writer(path, file_type.unwrap())?;
            let video_settings = video_settings(width, height, codec);
            let video = guarded(|| {
                AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    AVMediaTypeVideo.unwrap(),
                    Some(&video_settings),
                )
            })?;
            video.setExpectsMediaDataInRealTime(true);
            let pixels = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&video, None);
            guarded(|| writer.addInput(&video))?;

            let count = usize::from(sources.system) + usize::from(sources.microphone);
            let sound = match count {
                0 => None,
                _ => Some(Track::add_to(&writer, count)?),
            };
            let files = if count > 1 {
                [
                    Some(SoundFile::create(path.with_extension("system.m4a"))?),
                    Some(SoundFile::create(path.with_extension("mic.m4a"))?),
                ]
            } else {
                [None, None]
            };
            start_writer(&writer)?;
            Ok(Self {
                writer,
                video,
                pixels,
                sound,
                files,
                converters: Default::default(),
                timeline,
                last: None,
                frames: 0,
                skipped: 0,
                error: None,
            })
        }
    }

    /// Why the file can no longer be written, if so.
    pub fn failure(&mut self) -> Option<Reason> {
        // SAFETY: a plain property read.
        if self.error.is_none() && unsafe { self.writer.status() } == AVAssetWriterStatus::Failed {
            self.error = Some(reason(&self.writer));
        }
        self.error.clone()
    }

    fn is_writing(&self) -> bool {
        // SAFETY: a plain property read.
        self.error.is_none() && unsafe { self.writer.status() } == AVAssetWriterStatus::Writing
    }

    /// Writes a frame that was on screen at `shown`. The first one starts the video.
    pub fn add_frame(&mut self, frame: &Sample, shown: i64) {
        let Some(pixels) = NonNull::new(frame.image_buffer_ptr_borrowed().cast::<CVPixelBuffer>())
        else {
            return;
        };
        // SAFETY: a plain property read.
        if !self.is_writing() || !unsafe { self.video.isReadyForMoreMediaData() } {
            self.skipped += 1;
            return;
        }
        self.timeline.start(shown);
        let Some(at) = self.timeline.at(shown) else {
            return;
        };
        if self.last.as_ref().is_none_or(|(_, last)| at > *last) {
            // SAFETY: `frame` keeps the pixels alive during this call.
            let pixels = unsafe { CFRetained::retain(pixels) };
            // SAFETY: the key takes a string. macOS delivers sRGB pixels but labels them Rec. 709.
            unsafe {
                pixels.set_attachment(
                    kCVImageBufferTransferFunctionKey,
                    kCVImageBufferTransferFunction_sRGB,
                    CVAttachmentMode::ShouldPropagate,
                );
            }
            self.write(pixels, at);
            self.frames += 1;
        }
    }

    fn write(&mut self, pixels: CFRetained<CVPixelBuffer>, at: i64) {
        // SAFETY: the input is ready, and `guarded` handles a failure since that check.
        let written = guarded(|| unsafe {
            self.pixels
                .appendPixelBuffer_withPresentationTime(&pixels, time(at, SECOND))
        });
        match written {
            Ok(true) => self.last = Some((pixels, at)),
            Ok(false) => {
                let error = self.failure().unwrap_or_else(unknown);
                self.error = Some(error);
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Writes the last frame again once the screen has been still for a second, because macOS
    /// sends nothing then.
    pub fn repeat_if_still(&mut self) {
        // Slightly in the past, so that a real frame on its way still comes after it.
        let at = self.timeline.length() - SECOND / 10;
        let Some((pixels, last)) = &self.last else {
            return;
        };
        // SAFETY: a plain property read.
        let ready = self.is_writing() && unsafe { self.video.isReadyForMoreMediaData() };
        if ready && at - last >= SECOND && !self.timeline.is_paused() {
            self.write(pixels.clone(), at);
        }
    }

    /// Writes sound of `source` that started at `start`.
    pub fn add_sound(&mut self, source: SoundSource, sample: &Sample, start: i64) {
        if !self.is_writing() {
            return;
        }
        let Some(samples) = self.converters[source as usize].convert(sample) else {
            return;
        };
        let (Some(sound), Some(at)) = (&mut self.sound, self.timeline.at(start)) else {
            return;
        };
        // A single source is the first one of the track, whichever it is.
        let place = (source as usize).min(sound.sources() - 1);
        sound.add(place, at, &samples);
        if let Err(error) = sound.write() {
            self.error = Some(error);
        }
        // Losing a separate file is not worth losing the video.
        let file = &mut self.files[source as usize];
        if let Some(Err(_)) = file.as_mut().map(|file| file.add(at, &samples))
            && let Some(file) = file.take()
        {
            file.remove();
        }
    }

    /// Video time right after the last frame.
    fn end_of_frames(&self) -> i64 {
        self.last
            .as_ref()
            .map_or(0, |(_, at)| at + SECOND / VIDEO_FPS)
    }

    /// Completes the file. The video ends at `end`, showing the last frame until then.
    ///
    /// Returns the separate sound files.
    pub fn finish(&mut self, end: i64) -> Result<Vec<PathBuf>, Reason> {
        autoreleasepool(|_| self.finish_in_pool(end))
    }

    fn finish_in_pool(&mut self, end: i64) -> Result<Vec<PathBuf>, Reason> {
        if let Some(error) = self.failure() {
            return Err(error);
        }
        let end = end.max(self.end_of_frames());
        let deadline = Instant::now() + Duration::from_secs(1);
        // SAFETY: plain property reads and calls, guarded against a failed writer.
        unsafe {
            while !self.video.isReadyForMoreMediaData() && Instant::now() < deadline {
                sleep(Duration::from_millis(5));
            }
            let tail = end - SECOND / VIDEO_FPS;
            if let Some((pixels, last)) = &self.last
                && tail > *last
                && self.video.isReadyForMoreMediaData()
            {
                self.write(pixels.clone(), tail);
            }
            // Finished first: the writer can hold back sound while it waits for more video.
            guarded(|| self.video.markAsFinished())?;
            if let Some(sound) = &mut self.sound {
                sound.finish(end)?;
            }
        }
        finish_writer(&self.writer, end)?;
        let files = self.files.iter_mut().filter_map(Option::take);
        Ok(files.filter_map(|file| file.finish(end).ok()).collect())
    }

    /// Deletes everything written so far.
    pub fn remove(&mut self, path: &Path) {
        for file in self.files.iter_mut().filter_map(Option::take) {
            file.remove();
        }
        // SAFETY: a plain call. It is not allowed after a failure, which `guarded` handles.
        let _ = guarded(|| unsafe { self.writer.cancelWriting() });
        let _ = std::fs::remove_file(path);
    }
}

/// A writer for `path` that has no tracks yet.
pub(crate) fn create_writer(
    path: &Path,
    file_type: &AVFileType,
) -> Result<Retained<AVAssetWriter>, Reason> {
    let url = NSURL::from_file_path(path).ok_or("the file path is not valid")?;
    // SAFETY: a valid file type.
    unsafe {
        let writer = AVAssetWriter::assetWriterWithURL_fileType_error(&url, file_type)
            .map_err(|e| e.localizedDescription().to_string())?;
        // Saves the file in pieces, so that it can be played even if the app is killed.
        writer.setMovieFragmentInterval(time(PIECE, 1));
        Ok(writer)
    }
}

/// Starts writing at video time zero, once all tracks are added.
pub(crate) fn start_writer(writer: &AVAssetWriter) -> Result<(), Reason> {
    // SAFETY: plain calls, guarded against a failed writer.
    unsafe {
        if !guarded(|| writer.startWriting())? {
            return Err(reason(writer));
        }
        guarded(|| writer.startSessionAtSourceTime(time(0, SECOND)))
    }
}

/// Completes the file and waits for it. All tracks must be finished.
pub(crate) fn finish_writer(writer: &AVAssetWriter, end: i64) -> Result<(), Reason> {
    let (sender, done) = channel();
    let block = RcBlock::new(move || {
        let _ = sender.send(());
    });
    // SAFETY: plain calls, guarded against a failed writer.
    unsafe {
        guarded(|| writer.endSessionAtSourceTime(time(end, SECOND)))?;
        guarded(|| writer.finishWritingWithCompletionHandler(&block))?;
        if done.recv_timeout(Duration::from_secs(30)).is_err() {
            return Err("macOS did not finish the file".into());
        }
        if writer.status() == AVAssetWriterStatus::Completed {
            Ok(())
        } else {
            Err(reason(writer))
        }
    }
}

pub(crate) fn video_length(path: &Path) -> Option<Duration> {
    let url = NSURL::from_file_path(path)?;
    // SAFETY: plain property reads. They wait for the file, which is on this Mac.
    #[expect(deprecated, reason = "the replacement cannot be waited for")]
    let (has_video, length) = unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let video = asset.tracksWithMediaType(AVMediaTypeVideo?);
        (video.count() > 0, asset.duration())
    };
    let (value, timescale) = (length.value, length.timescale);
    let is_known = has_video && value > 0 && timescale > 0;
    is_known.then(|| Duration::from_secs_f64(value as f64 / f64::from(timescale)))
}

/// Why `writer` failed.
fn reason(writer: &AVAssetWriter) -> Reason {
    // SAFETY: a plain property read.
    let error = unsafe { writer.error() };
    error.map_or_else(unknown, |error| error.localizedDescription().to_string())
}

fn unknown() -> Reason {
    "macOS could not write the file".into()
}

/// 8 Mbit/s, or more for larger videos, to keep small text sharp.
fn bitrate(width: u32, height: u32) -> i64 {
    let pixels = i64::from(width) * i64::from(height) * VIDEO_FPS;
    (pixels * 15 / 100).max(8_000_000)
}

/// # Safety
/// AVFoundation's constants must exist, which they do on every macOS we support.
unsafe fn video_settings(
    width: u32,
    height: u32,
    codec: Codec,
) -> Retained<NSDictionary<NSString, AnyObject>> {
    let number = NSNumber::new_i64;
    // SAFETY: see above.
    unsafe {
        let compression = settings(&[
            (
                AVVideoAverageBitRateKey.unwrap(),
                &number(bitrate(width, height)),
            ),
            (
                AVVideoExpectedSourceFrameRateKey.unwrap(),
                &number(VIDEO_FPS),
            ),
            (AVVideoMaxKeyFrameIntervalDurationKey.unwrap(), &number(2)),
            // Costs larger files, but saves about 60 MB at 4K.
            (
                AVVideoAllowFrameReorderingKey.unwrap(),
                &NSNumber::new_bool(false),
            ),
        ]);
        let color = settings(&[
            (
                AVVideoColorPrimariesKey.unwrap(),
                AVVideoColorPrimaries_ITU_R_709_2.unwrap(),
            ),
            (
                AVVideoTransferFunctionKey.unwrap(),
                AVVideoTransferFunction_IEC_sRGB.unwrap(),
            ),
            (
                AVVideoYCbCrMatrixKey.unwrap(),
                AVVideoYCbCrMatrix_ITU_R_709_2.unwrap(),
            ),
        ]);
        let codec = match codec {
            Codec::H264 => AVVideoCodecTypeH264,
            Codec::Hevc => AVVideoCodecTypeHEVC,
        };
        settings(&[
            (AVVideoCodecKey.unwrap(), codec.unwrap()),
            (AVVideoWidthKey.unwrap(), &number(width.into())),
            (AVVideoHeightKey.unwrap(), &number(height.into())),
            (AVVideoCompressionPropertiesKey.unwrap(), &compression),
            (AVVideoColorPropertiesKey.unwrap(), &color),
        ])
    }
}
