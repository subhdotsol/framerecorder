//! Writes a finished video file.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::thread::sleep;
use std::time::Duration;

use media::{Codec, Reason, SECOND, guarded, settings, time};
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_av_foundation::*;
use objc2_avf_audio::{AVEncoderBitRateKey, AVFormatIDKey, AVNumberOfChannelsKey, AVSampleRateKey};
use objc2_core_audio_types::{kAudioFormatLinearPCM, kAudioFormatMPEG4AAC};
use objc2_core_foundation::{CFDictionary, CFRetained};
use objc2_core_media::{
    CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTimeRange, kCMTimeInvalid,
};
use objc2_core_video::*;
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use crate::cuts::{Cuts, Part};
use crate::gif::{Gif, Pixels};
use crate::render::{self, Drawing, Pictures, Renderer};
use crate::scene::Scene;

/// Between two checks whether the file takes more.
const PAUSE: Duration = Duration::from_micros(500);

/// The facecam of a recording, next to its video.
pub const FACECAM: &str = "camera.mov";

/// What kind of file is written.
#[derive(Clone, Copy, Debug)]
pub enum Format {
    Mp4(Codec),
    /// Has no sound.
    Gif {
        repeats: bool,
    },
}

pub struct ExportSettings {
    /// The longer side in pixels. Nothing keeps the size of the recording.
    pub long: Option<u32>,
    pub fps: u32,
    pub format: Format,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            long: Some(1920),
            fps: 60,
            // Plays everywhere.
            format: Format::Mp4(Codec::H264),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Finished,
    Cancelled,
}

/// A file that is read from start to end.
struct Source {
    asset: Retained<AVAsset>,
}

impl Source {
    fn open(path: &Path) -> Result<Self, Reason> {
        let url = NSURL::from_file_path(path).ok_or("the file path is not valid")?;
        // SAFETY: a plain call.
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
        Ok(Self {
            asset: Retained::into_super(asset),
        })
    }

    fn track(&self, kind: &AVMediaType) -> Option<Retained<AVAssetTrack>> {
        // SAFETY: a plain property read. It waits for the file, which is on this Mac.
        #[expect(deprecated, reason = "the replacement cannot be waited for")]
        unsafe { self.asset.tracksWithMediaType(kind) }.firstObject()
    }

    fn read(
        &self,
        track: &AVAssetTrack,
        format: Option<&NSDictionary<NSString, AnyObject>>,
        part: Option<Part>,
    ) -> Result<(Retained<AVAssetReader>, Retained<AVAssetReaderTrackOutput>), Reason> {
        // SAFETY: the settings hold the types that Core Video documents for each key.
        unsafe {
            let reader = AVAssetReader::initWithAsset_error(AVAssetReader::alloc(), &self.asset)
                .map_err(|error| error.localizedDescription().to_string())?;
            if let Some(Part { start, end }) = part {
                let at = |seconds: f64| time((seconds * SECOND as f64) as i64, SECOND);
                reader.setTimeRange(CMTimeRange {
                    start: at(start),
                    duration: at(end - start),
                });
            }
            let output = guarded(|| {
                AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
                    track, format,
                )
            })?;
            output.setAlwaysCopiesSampleData(false);
            guarded(|| reader.addOutput(&output))?;
            if !guarded(|| reader.startReading())? {
                let error = reader.error();
                return Err(error.map_or_else(media::unknown, |error| {
                    error.localizedDescription().to_string()
                }));
            }
            Ok((reader, output))
        }
    }
}

/// Width and height of a video in pixels.
pub(crate) fn picture_size_of(path: &Path) -> Result<(u32, u32), Reason> {
    let source = Source::open(path)?;
    // SAFETY: a constant and a plain property read.
    let size = unsafe {
        source
            .track(AVMediaTypeVideo.unwrap())
            .map(|t| t.naturalSize())
    };
    let size = size.ok_or_else(|| format!("{} has no video", path.display()))?;
    Ok((size.width as u32, size.height as u32))
}

/// A Core Foundation string as the same Foundation string.
fn name(text: &objc2_core_foundation::CFString) -> &NSString {
    text.as_ref()
}

/// Frames that Metal can draw without copying them.
fn frame_format() -> Retained<NSDictionary<NSString, AnyObject>> {
    let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
    let is_metal = NSNumber::new_bool(true);
    // SAFETY: constants.
    unsafe {
        settings(&[
            (name(kCVPixelBufferPixelFormatTypeKey), &format),
            (name(kCVPixelBufferMetalCompatibilityKey), &is_metal),
        ])
    }
}

/// The frames of a video, one after the other.
struct Frames {
    _reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
    current: Option<CFRetained<CVPixelBuffer>>,
    next: Option<(f64, CFRetained<CVPixelBuffer>)>,
}

impl Frames {
    /// Only `part` of the file, which saves decoding what was cut out.
    fn open(path: &Path, part: Part) -> Result<Self, Reason> {
        let source = Source::open(path)?;
        // SAFETY: a constant.
        let track = source.track(unsafe { AVMediaTypeVideo }.unwrap());
        let track = track.ok_or_else(|| format!("{} has no video", path.display()))?;
        let (reader, output) = source.read(&track, Some(&frame_format()), Some(part))?;
        let mut frames = Self {
            _reader: reader,
            output,
            current: None,
            next: None,
        };
        frames.next = frames.read();
        Ok(frames)
    }

    fn read(&self) -> Option<(f64, CFRetained<CVPixelBuffer>)> {
        loop {
            // SAFETY: plain calls on an output that is being read.
            unsafe {
                let sample = self.output.copyNextSampleBuffer()?;
                if let Some(picture) = sample.image_buffer() {
                    let shown = sample.presentation_time_stamp().seconds();
                    return Some((shown, picture));
                }
            }
        }
    }

    /// The frame that is visible at `time`, which must not be earlier than the last one asked for.
    fn at(&mut self, time: f64) -> Option<&CVPixelBuffer> {
        // Half a millisecond, because times are rounded in the file.
        while self.current.is_none() || self.next.as_ref().is_some_and(|(t, _)| *t <= time + 5e-4) {
            let Some((_, picture)) = self.next.take() else {
                break;
            };
            self.current = Some(picture);
            self.next = self.read();
        }
        self.current.as_deref()
    }
}

/// The sound of the recording. All of it is copied as it is. If something is cut out, the rest has
/// to be compressed again.
struct Sound {
    source: Source,
    track: Retained<AVAssetTrack>,
    format: Option<Retained<NSDictionary<NSString, AnyObject>>>,
    reading: Option<Reading>,
    /// The parts that are still to come, with their place in the finished video.
    parts: VecDeque<(Part, f64)>,
    input: Retained<AVAssetWriterInput>,
    is_finished: bool,
}

struct Reading {
    _reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
    next: Option<Retained<CMSampleBuffer>>,
    /// How much later than in the recording this part is. Mostly negative.
    shift: f64,
}

impl Sound {
    fn open(&self, part: Option<Part>, place: f64) -> Result<Reading, Reason> {
        let (reader, output) = self
            .source
            .read(&self.track, self.format.as_deref(), part)?;
        // SAFETY: a plain call on an output that is being read.
        let next = unsafe { output.copyNextSampleBuffer() };
        Ok(Reading {
            _reader: reader,
            output,
            next,
            shift: part.map_or(0.0, |part| place - part.start),
        })
    }

    /// Writes as much as the file takes right now.
    fn write(&mut self) -> Result<(), Reason> {
        // SAFETY: plain calls, guarded against a failed writer.
        unsafe {
            while !self.is_finished && self.input.isReadyForMoreMediaData() {
                let reading = self.reading.as_mut();
                let sample = reading.and_then(|r| Some((r.next.take()?, r.shift)));
                if let Some((sample, shift)) = sample {
                    let sample = if shift == 0.0 {
                        sample
                    } else {
                        moved(&sample, shift)?
                    };
                    if !guarded(|| self.input.appendSampleBuffer(&sample))? {
                        return Err("the sound could not be written".into());
                    }
                    if let Some(reading) = &mut self.reading {
                        reading.next = reading.output.copyNextSampleBuffer();
                    }
                } else if let Some((part, place)) = self.parts.pop_front() {
                    self.reading = Some(self.open(Some(part), place)?);
                } else {
                    guarded(|| self.input.markAsFinished())?;
                    self.is_finished = true;
                }
            }
        }
        Ok(())
    }
}

/// The same sound at another time.
fn moved(sample: &CMSampleBuffer, by: f64) -> Result<Retained<CMSampleBuffer>, Reason> {
    let mut copy = std::ptr::null_mut();
    // SAFETY: the times are valid, and the result is ours to release.
    unsafe {
        let start = sample.presentation_time_stamp();
        let start = start.add(time((by * SECOND as f64).round() as i64, SECOND));
        let timing = CMSampleTimingInfo {
            // For a single sample of sound.
            duration: time(1, 48_000),
            presentationTimeStamp: start,
            decodeTimeStamp: kCMTimeInvalid,
        };
        CMSampleBuffer::create_copy_with_new_timing(
            None,
            sample,
            1,
            &timing,
            std::ptr::NonNull::from(&mut copy),
        );
        let copy = std::ptr::NonNull::new(copy).ok_or("the sound could not be moved")?;
        Ok(CFRetained::from_raw(copy).into())
    }
}

/// Writes `video` with the look of `scene` to `to`, which must not exist yet.
///
/// `progress` gets a number from 0 to 1, and says whether to go on.
pub fn export(
    video: &Path,
    to: &Path,
    scene: Scene,
    options: &ExportSettings,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Outcome, Reason> {
    let result = autoreleasepool(|_| write(video, to, scene, options, &mut progress));
    if !matches!(result, Ok(Outcome::Finished)) {
        let _ = std::fs::remove_file(to);
    }
    result
}

fn write(
    video: &Path,
    to: &Path,
    scene: Scene,
    options: &ExportSettings,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Outcome, Reason> {
    let mut film = Film::open(video, scene, options.long)?;
    let outcome = match options.format {
        Format::Mp4(codec) => write_mp4(&mut film, to, codec, options.fps, progress),
        Format::Gif { repeats } => write_gif(&mut film, to, repeats, options.fps, progress),
    }?;
    if outcome == Outcome::Finished {
        progress(1.0);
    }
    Ok(outcome)
}

/// The finished video, which is drawn picture by picture.
struct Film<'a> {
    video: &'a Path,
    /// Only if it is shown.
    facecam_file: Option<PathBuf>,
    length: f64,
    cuts: Cuts,
    renderer: Renderer,
    size: (u32, u32),
    /// The part that is read now, and its pictures.
    part: Part,
    screen: Frames,
    facecam: Option<Frames>,
}

impl<'a> Film<'a> {
    fn open(video: &'a Path, scene: Scene, long: Option<u32>) -> Result<Self, Reason> {
        let length = media::video_length(video).ok_or("the recording cannot be played")?;
        let length = length.as_secs_f64();
        let cuts = Cuts::new(&scene.parts, length).joined();
        let part = cuts.parts()[0];
        let mut screen = Frames::open(video, part)?;
        let facecam_file = video.with_extension(FACECAM);
        let has_facecam = facecam_file.exists() && scene.facecam.is_shown;
        let facecam_file = has_facecam.then_some(facecam_file);
        let picture = screen
            .at(part.start)
            .ok_or("the recording has no pictures")?;
        let recorded = (
            CVPixelBufferGetWidth(picture) as u32,
            CVPixelBufferGetHeight(picture) as u32,
        );
        let size = render::output_size(&scene, recorded, long);
        let mut film = Self {
            video,
            facecam_file,
            length,
            cuts,
            renderer: render::open(video, scene, length, size)?,
            size,
            part,
            screen,
            facecam: None,
        };
        film.facecam = film.open_facecam();
        Ok(film)
    }

    /// A facecam that ended early has no frames in a later part.
    fn open_facecam(&self) -> Option<Frames> {
        Frames::open(self.facecam_file.as_ref()?, self.part).ok()
    }

    /// Starts to draw what is seen `time` seconds after the start.
    fn draw(&mut self, time: f64, to: &CVPixelBuffer) -> Result<Drawing, Reason> {
        let now = self.cuts.to_recording(time);
        if now >= self.part.end
            && let Some(next) = self.cuts.parts().iter().find(|part| now < part.end)
            && *next != self.part
        {
            self.part = *next;
            self.screen = Frames::open(self.video, self.part)?;
            self.facecam = self.open_facecam();
        }
        let pictures = Pictures {
            screen: self.screen.at(now).ok_or("the recording has no pictures")?,
            facecam: self.facecam.as_mut().and_then(|frames| frames.at(now)),
        };
        self.renderer.draw(now, &pictures, to)
    }

    /// How many pictures there are at this rate.
    fn count(&self, fps: u32) -> i64 {
        (self.cuts.length() * f64::from(fps)).round().max(1.0) as i64
    }

    /// Draws all pictures into buffers of `pool`, and hands them to `append` with their number.
    fn play(
        &mut self,
        fps: u32,
        pool: &CVPixelBufferPool,
        progress: &mut dyn FnMut(f32) -> bool,
        mut append: impl FnMut(i64, &CVPixelBuffer) -> Result<(), Reason>,
    ) -> Result<Outcome, Reason> {
        let count = self.count(fps);
        // The next frame is read while this one is still being drawn.
        let mut previous: Option<(i64, CFRetained<CVPixelBuffer>, Drawing)> = None;
        let mut finish = |(number, picture, drawing): (i64, CFRetained<CVPixelBuffer>, Drawing)| {
            drawing.finish()?;
            append(number, &picture)
        };
        for number in 0..count {
            if !progress(number as f32 / count as f32) {
                return Ok(Outcome::Cancelled);
            }
            // Without the pool, every frame would stay in memory until the end.
            autoreleasepool(|_| {
                let picture = new_picture(pool)?;
                let drawing = self.draw(number as f64 / f64::from(fps), &picture)?;
                previous
                    .replace((number, picture, drawing))
                    .map_or(Ok(()), &mut finish)
            })?;
        }
        previous.map_or(Ok(()), finish)?;
        Ok(Outcome::Finished)
    }
}

/// The kind of pictures that Metal can draw into.
fn picture_settings((width, height): (u32, u32)) -> Retained<NSDictionary<NSString, AnyObject>> {
    let number = |value| NSNumber::new_u32(value);
    // SAFETY: constants that exist on every macOS we support.
    unsafe {
        settings(&[
            (
                name(kCVPixelBufferPixelFormatTypeKey),
                &number(kCVPixelFormatType_32BGRA),
            ),
            (name(kCVPixelBufferWidthKey), &number(width)),
            (name(kCVPixelBufferHeightKey), &number(height)),
            (
                name(kCVPixelBufferMetalCompatibilityKey),
                &NSNumber::new_bool(true),
            ),
        ])
    }
}

fn write_mp4(
    film: &mut Film,
    to: &Path,
    codec: Codec,
    fps: u32,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Outcome, Reason> {
    // SAFETY: AVFoundation's constants exist on every macOS we support, and the settings hold the
    // types that it documents for each key.
    let (writer, input, pixels, mut sound) = unsafe {
        let writer = media::create_writer(to, AVFileTypeMPEG4.unwrap())?;
        let video_settings = media::video_settings(film.size.0, film.size.1, codec, true);
        let input = guarded(|| {
            AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                AVMediaTypeVideo.unwrap(),
                Some(&video_settings),
            )
        })?;
        let attributes = picture_settings(film.size);
        let pixels = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&input, Some(&attributes));
        guarded(|| writer.addInput(&input))?;
        let is_cut = film.cuts.is_cut(film.length);
        let sound = add_sound(film.video, &writer, is_cut.then_some(&film.cuts))?;
        media::start_writer(&writer)?;
        (writer, input, pixels, sound)
    };
    // SAFETY: the pool exists once writing has started.
    let pool = unsafe { pixels.pixelBufferPool() }.ok_or_else(|| media::reason(&writer))?;

    let outcome = film.play(fps, &pool, progress, |number, picture| {
        // SAFETY: plain calls, guarded against a failed writer.
        unsafe {
            while !input.isReadyForMoreMediaData() {
                if writer.status() != AVAssetWriterStatus::Writing {
                    return Err(media::reason(&writer));
                }
                if let Some(sound) = &mut sound {
                    sound.write()?;
                }
                sleep(PAUSE);
            }
            let at = time(number, fps.into());
            if !guarded(|| pixels.appendPixelBuffer_withPresentationTime(picture, at))? {
                return Err(media::reason(&writer));
            }
        }
        sound.as_mut().map_or(Ok(()), Sound::write)
    })?;
    if outcome == Outcome::Cancelled {
        // SAFETY: a plain call, guarded against a failed writer.
        let _ = guarded(|| unsafe { writer.cancelWriting() });
        return Ok(outcome);
    }
    // SAFETY: plain calls, guarded against a failed writer.
    unsafe {
        guarded(|| input.markAsFinished())?;
        while let Some(sound) = sound.as_mut().filter(|sound| !sound.is_finished) {
            if writer.status() != AVAssetWriterStatus::Writing {
                return Err(media::reason(&writer));
            }
            sound.write()?;
            sleep(PAUSE);
        }
    }
    media::finish_writer(&writer, film.count(fps) * SECOND / i64::from(fps))?;
    Ok(outcome)
}

fn write_gif(
    film: &mut Film,
    to: &Path,
    repeats: bool,
    fps: u32,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Outcome, Reason> {
    let mut gif = Gif::create(to, film.size, fps, repeats).map_err(|error| error.to_string())?;
    let attributes = picture_settings(film.size);
    let mut pool = std::ptr::null_mut();
    // SAFETY: a dictionary of Foundation is one of Core Foundation, and the pool is ours to
    // release.
    let pool = unsafe {
        let attributes: *const CFDictionary = Retained::as_ptr(&attributes).cast();
        CVPixelBufferPool::create(None, None, Some(&*attributes), NonNull::from(&mut pool));
        let pool = NonNull::new(pool).ok_or("there is not enough memory")?;
        CFRetained::from_raw(pool)
    };
    let outcome = film.play(fps, &pool, progress, |_, picture| {
        let is_read_only = CVPixelBufferLockFlags::ReadOnly;
        // SAFETY: the memory is only read while it is locked.
        unsafe {
            if CVPixelBufferLockBaseAddress(picture, is_read_only) != kCVReturnSuccess {
                return Err("a picture cannot be read".into());
            }
            let row = CVPixelBufferGetBytesPerRow(picture);
            let bytes = CVPixelBufferGetBaseAddress(picture)
                .cast::<u8>()
                .cast_const();
            let bytes = std::slice::from_raw_parts(bytes, row * CVPixelBufferGetHeight(picture));
            let result = gif.add(Pixels { bytes, row });
            CVPixelBufferUnlockBaseAddress(picture, is_read_only);
            result.map_err(|error| error.to_string())
        }
    })?;
    if outcome == Outcome::Finished {
        gif.finish().map_err(|error| error.to_string())?;
    }
    Ok(outcome)
}

fn new_picture(pool: &CVPixelBufferPool) -> Result<CFRetained<CVPixelBuffer>, Reason> {
    let mut picture = std::ptr::null_mut();
    // SAFETY: the result is ours to release.
    unsafe {
        CVPixelBufferPool::create_pixel_buffer(None, pool, std::ptr::NonNull::from(&mut picture));
        let picture = std::ptr::NonNull::new(picture).ok_or("there is not enough memory")?;
        Ok(CFRetained::from_raw(picture))
    }
}

/// Adds the sound of `video` to `writer`, if there is any. It is copied as it is, unless `cuts`
/// leave something out.
fn add_sound(
    video: &Path,
    writer: &AVAssetWriter,
    cuts: Option<&Cuts>,
) -> Result<Option<Sound>, Reason> {
    let source = Source::open(video)?;
    // SAFETY: constants, with the types that AVFoundation documents for them, and plain calls that
    // are guarded against a failed writer.
    unsafe {
        let Some(track) = source.track(AVMediaTypeAudio.unwrap()) else {
            return Ok(None);
        };
        let number = NSNumber::new_u32;
        let (pcm, aac) = (number(kAudioFormatLinearPCM), number(kAudioFormatMPEG4AAC));
        let (rate, channels, bits) = (NSNumber::new_f64(48_000.0), number(2), number(192_000));
        let samples = settings(&[
            (AVFormatIDKey.unwrap(), &pcm),
            (AVSampleRateKey.unwrap(), &rate),
            (AVNumberOfChannelsKey.unwrap(), &channels),
        ]);
        let compressed = settings(&[
            (AVFormatIDKey.unwrap(), &aac),
            (AVSampleRateKey.unwrap(), &rate),
            (AVNumberOfChannelsKey.unwrap(), &channels),
            (AVEncoderBitRateKey.unwrap(), &bits),
        ]);
        let mut parts = VecDeque::new();
        let mut place = 0.0;
        for part in cuts.map_or(&[][..], Cuts::parts) {
            parts.push_back((*part, place));
            place += part.length();
        }
        let is_cut = cuts.is_some();
        // The format of the first sample is that of the whole file.
        let (_reader, output) = source.read(&track, is_cut.then_some(&*samples), None)?;
        let first = output.copyNextSampleBuffer();
        let format: Option<CFRetained<CMFormatDescription>> = first
            .as_ref()
            .and_then(|sample| sample.format_description());
        let Some(format) = format else {
            return Ok(None);
        };
        let input = guarded(|| {
            AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings_sourceFormatHint(
                AVMediaTypeAudio.unwrap(),
                is_cut.then_some(&*compressed),
                Some(&format),
            )
        })?;
        guarded(|| writer.addInput(&input))?;
        let mut sound = Sound {
            source,
            track,
            format: is_cut.then_some(samples),
            reading: None,
            parts,
            input,
            is_finished: false,
        };
        if !is_cut {
            sound.reading = Some(sound.open(None, 0.0)?);
        }
        Ok(Some(sound))
    }
}
