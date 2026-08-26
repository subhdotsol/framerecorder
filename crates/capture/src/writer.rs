//! Writes the video file with AVAssetWriter. Frames are passed on without copying their pixels.

use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2::rc::{Retained, autoreleasepool};
use objc2_av_foundation::*;
use objc2_core_foundation::CFRetained;
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, kCVImageBufferTransferFunction_sRGB,
    kCVImageBufferTransferFunctionKey,
};
use screencapturekit::prelude::CMSampleBuffer as Sample;

use media::{
    Codec, Reason, SECOND, VIDEO_FPS, create_writer, finish_writer, guarded, reason, start_writer,
    time, unknown, video_settings,
};

use crate::sound::{Converter, SoundFile, Track};
use crate::timeline::Timeline;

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
            let video_settings = video_settings(width, height, codec, false);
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
