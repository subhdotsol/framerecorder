//! Writes the video file with AVAssetWriter. Frames are passed on without copying their pixels.

use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::thread::sleep;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_av_foundation::*;
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime,
};
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, kCVImageBufferTransferFunction_sRGB,
    kCVImageBufferTransferFunctionKey,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use screencapturekit::prelude::CMSampleBuffer as Sample;

use crate::Codec;
use crate::timeline::Timeline;

const SECOND: i64 = 1_000_000_000;
/// The rate the video is meant for. Sets the bitrate and the length of the last frame.
const VIDEO_FPS: i64 = 60;
const AUDIO_RATE: i64 = 48_000;
const AUDIO_CHANNELS: usize = 2;
/// Audio frames. Smaller gaps and overlaps between sound packets are clock noise.
const AUDIO_TOLERANCE: i64 = AUDIO_RATE / 100;
const AUDIO_BACKLOG: i64 = 2 * AUDIO_RATE;

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {
    static AVFormatIDKey: &'static NSString;
    static AVSampleRateKey: &'static NSString;
    static AVNumberOfChannelsKey: &'static NSString;
    static AVEncoderBitRateKey: &'static NSString;
}

fn time(value: i64, timescale: i64) -> CMTime {
    // SAFETY: plain values.
    unsafe { CMTime::new(value, timescale as i32) }
}

/// Why the file could not be written.
type Reason = String;

/// AVAssetWriter throws when it is used after a failure, and it can fail at any moment.
fn guarded<T>(call: impl FnOnce() -> T) -> Result<T, Reason> {
    objc2::exception::catch(AssertUnwindSafe(call))
        .map_err(|exception| exception.map_or_else(unknown, |e| e.to_string()))
}

fn settings(entries: &[(&NSString, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let (keys, values): (Vec<_>, Vec<_>) = entries.iter().copied().unzip();
    NSDictionary::from_slices(&keys, &values)
}

pub(crate) struct Writer {
    writer: Retained<AVAssetWriter>,
    video: Retained<AVAssetWriterInput>,
    pixels: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    audio: Option<Audio>,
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
        with_audio: bool,
        timeline: Arc<Timeline>,
    ) -> Result<Self, Reason> {
        // Without the pool, a leftover reference keeps the encoder and its 200 MB alive.
        autoreleasepool(|_| Self::create_in_pool(path, size, codec, with_audio, timeline))
    }

    fn create_in_pool(
        path: &Path,
        (width, height): (u32, u32),
        codec: Codec,
        with_audio: bool,
        timeline: Arc<Timeline>,
    ) -> Result<Self, Reason> {
        let is_mov = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mov"));
        let url = NSURL::from_file_path(path)
            .ok_or_else(|| Reason::from("the file path is not valid"))?;
        // SAFETY: AVFoundation's constants exist on every macOS we support.
        let (file_type, video_type, audio_type) = unsafe {
            let file_type = if is_mov {
                AVFileTypeQuickTimeMovie
            } else {
                AVFileTypeMPEG4
            };
            (
                file_type.unwrap(),
                AVMediaTypeVideo.unwrap(),
                AVMediaTypeAudio.unwrap(),
            )
        };
        // SAFETY: the settings hold the types that AVFoundation documents for each key.
        unsafe {
            let writer = AVAssetWriter::assetWriterWithURL_fileType_error(&url, file_type)
                .map_err(|e| e.localizedDescription().to_string())?;
            let video_settings = video_settings(width, height, codec);
            let video = guarded(|| {
                AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    video_type,
                    Some(&video_settings),
                )
            })?;
            video.setExpectsMediaDataInRealTime(true);
            let pixels = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&video, None);
            guarded(|| writer.addInput(&video))?;

            let audio = if with_audio {
                let settings = audio_settings();
                let input = guarded(|| {
                    AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                        audio_type,
                        Some(&settings),
                    )
                })?;
                input.setExpectsMediaDataInRealTime(true);
                guarded(|| writer.addInput(&input))?;
                Some(Audio::new(input))
            } else {
                None
            };

            let mut this = Self {
                writer,
                video,
                pixels,
                audio,
                timeline,
                last: None,
                frames: 0,
                skipped: 0,
                error: None,
            };
            if !guarded(|| this.writer.startWriting())? {
                return Err(this.failure().unwrap_or_else(unknown));
            }
            guarded(|| this.writer.startSessionAtSourceTime(time(0, SECOND)))?;
            Ok(this)
        }
    }

    /// Why the file can no longer be written, if so.
    pub fn failure(&mut self) -> Option<Reason> {
        // SAFETY: plain property reads.
        unsafe {
            if self.error.is_none() && self.writer.status() == AVAssetWriterStatus::Failed {
                let error = self.writer.error();
                let reason = error.map(|e| e.localizedDescription().to_string());
                self.error = Some(reason.unwrap_or_else(unknown));
            }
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

    /// Writes sound that started at `start`.
    pub fn add_audio(&mut self, sample: Sample, start: i64) {
        if !self.is_writing() {
            return;
        }
        if let (Some(audio), Some(at)) = (&mut self.audio, self.timeline.at(start)) {
            audio.add(sample, at);
            if let Err(error) = audio.write_waiting() {
                self.error = Some(error);
            }
        }
    }

    /// Video time right after the last frame.
    fn end_of_frames(&self) -> i64 {
        self.last
            .as_ref()
            .map_or(0, |(_, at)| at + SECOND / VIDEO_FPS)
    }

    /// Completes the file. The video ends at `end`, showing the last frame until then.
    pub fn finish(&mut self, end: i64) -> Result<(), Reason> {
        autoreleasepool(|_| self.finish_in_pool(end))
    }

    fn finish_in_pool(&mut self, end: i64) -> Result<(), Reason> {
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
            if let Some(audio) = &mut self.audio {
                audio.finish(end * AUDIO_RATE / SECOND)?;
            }
            guarded(|| self.writer.endSessionAtSourceTime(time(end, SECOND)))?;
            if let Some(audio) = &self.audio {
                guarded(|| audio.input.markAsFinished())?;
            }
            let (sender, done) = channel();
            let block = RcBlock::new(move || {
                let _ = sender.send(());
            });
            guarded(|| self.writer.finishWritingWithCompletionHandler(&block))?;
            if done.recv_timeout(Duration::from_secs(30)).is_err() {
                return Err("macOS did not finish the file".into());
            }
            if self.writer.status() == AVAssetWriterStatus::Completed {
                Ok(())
            } else {
                Err(self.failure().unwrap_or_else(unknown))
            }
        }
    }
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

fn audio_settings() -> Retained<NSDictionary<NSString, AnyObject>> {
    const AAC: i64 = u32::from_be_bytes(*b"aac ") as i64;
    let number = NSNumber::new_i64;
    // SAFETY: these constants always exist.
    unsafe {
        settings(&[
            (AVFormatIDKey, &number(AAC)),
            (AVSampleRateKey, &number(AUDIO_RATE)),
            (AVNumberOfChannelsKey, &number(AUDIO_CHANNELS as i64)),
            (AVEncoderBitRateKey, &number(192_000)),
        ])
    }
}

/// The sound track. Sound that is missing becomes silence, so it never drifts from the picture.
/// Positions are in audio frames, `AUDIO_RATE` per second.
struct Audio {
    input: Retained<AVAssetWriterInput>,
    /// Sound the encoder was too busy for, with its position. At most `AUDIO_BACKLOG` long.
    waiting: VecDeque<(Sample, i64)>,
    format: Option<CFRetained<CMFormatDescription>>,
    written: i64,
}

impl Audio {
    fn new(input: Retained<AVAssetWriterInput>) -> Self {
        Self {
            input,
            waiting: VecDeque::new(),
            format: None,
            written: 0,
        }
    }

    fn is_ready(&self) -> bool {
        // SAFETY: a plain property read.
        unsafe { self.input.isReadyForMoreMediaData() }
    }

    fn add(&mut self, sample: Sample, at: i64) {
        let position = at * AUDIO_RATE / SECOND;
        self.waiting.push_back((sample, position));
        while let Some((_, oldest)) = self.waiting.front()
            && position - oldest > AUDIO_BACKLOG
        {
            self.waiting.pop_front();
        }
    }

    fn write_waiting(&mut self) -> Result<(), Reason> {
        while let Some((_, position)) = self.waiting.front()
            && self.is_ready()
        {
            let gap = position - self.written;
            if gap > AUDIO_TOLERANCE && self.format.is_some() {
                self.write_silence(gap)?;
                continue;
            }
            let Some((sample, position)) = self.waiting.pop_front() else {
                break;
            };
            // Already covered by earlier sound or silence, or from before the first frame.
            if gap < -AUDIO_TOLERANCE {
                continue;
            }
            if self.format.is_none() {
                // SAFETY: `sample` is a valid sample buffer that outlives this borrow.
                let sample = unsafe { &*sample.as_ptr().cast::<CMSampleBuffer>() };
                // SAFETY: a plain property read.
                self.format = unsafe { sample.format_description() };
                // The first sound can start late. From here on, its place is exact.
                self.written = position.max(0);
            }
            self.write_sample(&sample)?;
        }
        Ok(())
    }

    fn write_sample(&mut self, sample: &Sample) -> Result<(), Reason> {
        let timing = CMSampleTimingInfo {
            duration: time(1, AUDIO_RATE),
            presentationTimeStamp: time(self.written, AUDIO_RATE),
            // SAFETY: a constant.
            decodeTimeStamp: unsafe { objc2_core_media::kCMTimeInvalid },
        };
        let mut copy = ptr::null_mut();
        // SAFETY: valid pointers. The copy shares the sound data and is owned by us.
        let copy = unsafe {
            CMSampleBuffer::create_copy_with_new_timing(
                None,
                &*sample.as_ptr().cast::<CMSampleBuffer>(),
                1,
                &timing,
                NonNull::from(&mut copy),
            );
            NonNull::new(copy).map(|copy| CFRetained::from_raw(copy))
        };
        self.append(copy, sample.num_samples())
    }

    fn write_silence(&mut self, frames: i64) -> Result<(), Reason> {
        let frames = frames.min(AUDIO_RATE / 10);
        let bytes = frames as usize * AUDIO_CHANNELS * size_of::<f32>();
        let mut data = ptr::null_mut();
        let mut silence = ptr::null_mut();
        // SAFETY: Core Media allocates `bytes` bytes, which are cleared before use. That is what
        // `frames` 32-bit samples per channel take. Both objects are owned by us.
        let silence = unsafe {
            CMBlockBuffer::create_with_memory_block(
                None,
                ptr::null_mut(),
                bytes,
                None,
                ptr::null(),
                0,
                bytes,
                objc2_core_media::kCMBlockBufferAssureMemoryNowFlag,
                NonNull::from(&mut data),
            );
            let data = NonNull::new(data).map(|data| CFRetained::from_raw(data));
            if let (Some(data), Some(format)) = (&data, &self.format) {
                CMBlockBuffer::fill_data_bytes(0, data, 0, bytes);
                CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                    ptr::null(),
                    data,
                    format,
                    frames as isize,
                    time(self.written, AUDIO_RATE),
                    ptr::null(),
                    &mut silence,
                );
            }
            NonNull::new(silence).map(|silence| CFRetained::from_raw(silence))
        };
        self.append(silence, frames)
    }

    fn append(
        &mut self,
        sample: Option<CFRetained<CMSampleBuffer>>,
        frames: i64,
    ) -> Result<(), Reason> {
        let sample = sample.ok_or_else(|| Reason::from("could not prepare sound"))?;
        // SAFETY: the input is ready, and `guarded` handles a failure since that check.
        if !guarded(|| unsafe { self.input.appendSampleBuffer(&sample) })? {
            return Err("could not write sound".into());
        }
        self.written += frames;
        Ok(())
    }

    /// Writes what is waiting, then silence up to `end`.
    fn finish(&mut self, end: i64) -> Result<(), Reason> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            self.write_waiting()?;
            if self.waiting.is_empty() && (self.written >= end || self.format.is_none()) {
                break;
            }
            if self.waiting.is_empty() && self.is_ready() {
                self.write_silence(end - self.written)?;
            } else {
                sleep(Duration::from_millis(5));
            }
        }
        Ok(())
    }
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMAudioSampleBufferCreateReadyWithPacketDescriptions(
        allocator: *const std::ffi::c_void,
        data: &CMBlockBuffer,
        format: &CMFormatDescription,
        frames: isize,
        start: CMTime,
        packets: *const std::ffi::c_void,
        sample: *mut *mut CMSampleBuffer,
    ) -> i32;
}
