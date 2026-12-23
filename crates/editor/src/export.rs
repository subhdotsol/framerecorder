//! Writes a finished video file.

use std::path::Path;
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
use objc2_core_media::{CMFormatDescription, CMSampleBuffer, CMTimeRange};
use objc2_core_video::*;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSURL};

use crate::cuts::{Cuts, Part};
use crate::gif::{Gif, Pixels};
use crate::mix;
use crate::reel::Reel;
use crate::render::{self, Drawing, Pictures, Renderer};
use crate::scene::{self, Scene};

/// Between two checks whether the file takes more.
const PAUSE: Duration = Duration::from_micros(500);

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
        range: Option<(f64, f64)>,
    ) -> Result<(Retained<AVAssetReader>, Retained<AVAssetReaderTrackOutput>), Reason> {
        // SAFETY: the settings hold the types that Core Video documents for each key.
        unsafe {
            let reader = AVAssetReader::initWithAsset_error(AVAssetReader::alloc(), &self.asset)
                .map_err(|error| error.localizedDescription().to_string())?;
            if let Some((start, end)) = range {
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

/// How the pictures of a video are stored. Phones do not turn them, but say how to show them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stored {
    /// Width and height in pixels, before turning.
    pub size: (u32, u32),
    /// Quarter turns to the right that they need.
    pub turns: u8,
}

impl Stored {
    pub fn of(path: &Path) -> Result<Self, Reason> {
        let source = Source::open(path)?;
        // SAFETY: a constant and plain property reads.
        let found = unsafe {
            let track = source.track(AVMediaTypeVideo.unwrap());
            track.map(|track| (track.naturalSize(), track.preferredTransform()))
        };
        let (size, turn) = found.ok_or_else(|| format!("{} has no video", path.display()))?;
        let quarters = turn.b.atan2(turn.a) / std::f64::consts::FRAC_PI_2;
        Ok(Self {
            size: (size.width as u32, size.height as u32),
            turns: (quarters.round() as i32).rem_euclid(4) as u8,
        })
    }

    /// Width and height as they are shown.
    pub fn upright(&self) -> (u32, u32) {
        let (width, height) = self.size;
        if self.turns.is_multiple_of(2) {
            (width, height)
        } else {
            (height, width)
        }
    }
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
pub(crate) struct Frames {
    _reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
    current: Option<CFRetained<CVPixelBuffer>>,
    /// When it is shown, in seconds.
    pub next: Option<(f64, CFRetained<CVPixelBuffer>)>,
}

impl Frames {
    /// Only a range of the file, which saves decoding what was cut out.
    pub fn open(path: &Path, range: (f64, f64)) -> Result<Self, Reason> {
        let source = Source::open(path)?;
        // SAFETY: a constant.
        let track = source.track(unsafe { AVMediaTypeVideo }.unwrap());
        let track = track.ok_or_else(|| format!("{} has no video", path.display()))?;
        let (reader, output) = source.read(&track, Some(&frame_format()), Some(range))?;
        let mut frames = Self {
            _reader: reader,
            output,
            current: None,
            next: None,
        };
        frames.next = frames.read();
        Ok(frames)
    }

    pub fn read(&self) -> Option<(f64, CFRetained<CVPixelBuffer>)> {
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
    pub fn at(&mut self, time: f64) -> Option<&CVPixelBuffer> {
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

/// The sound of the video. That of a whole recording is copied as it is. If there are other clips,
/// speeds or sounds, all of it is mixed and compressed again.
struct Sound {
    _reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderOutput>,
    next: Option<Retained<CMSampleBuffer>>,
    input: Retained<AVAssetWriterInput>,
    is_finished: bool,
}

impl Sound {
    /// Writes as much as the file takes right now.
    fn write(&mut self) -> Result<(), Reason> {
        // SAFETY: plain calls, guarded against a failed writer.
        unsafe {
            while !self.is_finished && self.input.isReadyForMoreMediaData() {
                if let Some(sample) = self.next.take() {
                    if !guarded(|| self.input.appendSampleBuffer(&sample))? {
                        return Err("the sound could not be written".into());
                    }
                    self.next = self.output.copyNextSampleBuffer();
                } else {
                    guarded(|| self.input.markAsFinished())?;
                    self.is_finished = true;
                }
            }
        }
        Ok(())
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
    for mark in &scene.marks {
        if let scene::Shape::Picture { path, .. } = &mark.shape
            && crate::samples::picture(path, 1).is_none()
        {
            let name = path.display();
            return Err(format!("the picture {name} is missing or cannot be opened"));
        }
    }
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
struct Film {
    reel: Reel,
    cuts: Cuts,
    sounds: Vec<scene::Sound>,
    renderer: Renderer,
    size: (u32, u32),
    has_facecam: bool,
    /// The clip that is read now, and its pictures.
    part: usize,
    screen: Frames,
    facecam: Option<Frames>,
}

impl Film {
    fn open(video: &Path, scene: Scene, long: Option<u32>) -> Result<Self, Reason> {
        let reel = Reel::open(video, &scene.extras, scene.facecam.file.as_deref())?;
        let cuts = Cuts::new(&scene.parts, &reel.lengths()).joined();
        let has_facecam = scene.facecam.is_shown;
        let (screen, facecam) = open_part(&reel, cuts.parts()[0], has_facecam)?;
        let size = render::output_size(&scene, reel.first().size(), long);
        Ok(Self {
            sounds: scene.sounds.clone(),
            renderer: render::open(&reel, scene, size)?,
            reel,
            cuts,
            size,
            has_facecam,
            part: 0,
            screen,
            facecam,
        })
    }

    /// Starts to draw what is seen `time` seconds after the start.
    fn draw(&mut self, time: f64, to: &CVPixelBuffer) -> Result<Drawing, Reason> {
        let (part, now) = self.cuts.at(time);
        let source = self.reel.at(self.cuts.parts()[part].start);
        if part != self.part {
            self.part = part;
            let part = self.cuts.parts()[part];
            (self.screen, self.facecam) = open_part(&self.reel, part, self.has_facecam)?;
        }
        let in_file = now - source.start;
        let pictures = Pictures {
            screen: self
                .screen
                .at(in_file)
                .ok_or("the recording has no pictures")?,
            size: source.size(),
            turns: source.stored.turns,
            is_cropped: source.start == 0.0,
            moment: now,
            facecam: self
                .facecam
                .as_mut()
                .and_then(|frames| frames.at(in_file))
                .zip(source.facecam.as_ref().map(|facecam| facecam.stored.turns)),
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

/// The pictures of a clip, and of its facecam. One that ended early has none in a later clip.
fn open_part(
    reel: &Reel,
    part: Part,
    has_facecam: bool,
) -> Result<(Frames, Option<Frames>), Reason> {
    let source = reel.at(part.start);
    let range = (part.start - source.start, part.end - source.start);
    let facecam = source.facecam.as_ref().filter(|_| has_facecam);
    let facecam = facecam.and_then(|facecam| Frames::open(&facecam.path, range).ok());
    Ok((Frames::open(&source.path, range)?, facecam))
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
        let sound = add_sound(film, &writer)?;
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

/// Adds the sound of the video to `writer`, if there is any.
fn add_sound(film: &Film, writer: &AVAssetWriter) -> Result<Option<Sound>, Reason> {
    let is_plain = film.cuts.is_plain() && film.sounds.is_empty();
    // SAFETY: constants, with the types that AVFoundation documents for them, and plain calls that
    // are guarded against a failed writer.
    unsafe {
        let (reader, output) = if is_plain {
            let source = Source::open(&film.reel.first().path)?;
            let Some(track) = source.track(AVMediaTypeAudio.unwrap()) else {
                return Ok(None);
            };
            let (reader, output) = source.read(&track, None, None)?;
            (reader, Retained::into_super(output))
        } else {
            let mix = AVMutableComposition::composition();
            let volumes = mix::sounds(&mix, &film.reel, &film.cuts, &film.sounds)?;
            read_mix(&mix, &volumes)?
        };
        let first = output.copyNextSampleBuffer();
        let format: Option<CFRetained<CMFormatDescription>> = first
            .as_ref()
            .and_then(|sample| sample.format_description());
        let Some(format) = format else {
            return Ok(None);
        };
        let number = NSNumber::new_u32;
        let compressed = settings(&[
            (AVFormatIDKey.unwrap(), &number(kAudioFormatMPEG4AAC)),
            (AVSampleRateKey.unwrap(), &NSNumber::new_f64(48_000.0)),
            (AVNumberOfChannelsKey.unwrap(), &number(2)),
            (AVEncoderBitRateKey.unwrap(), &number(192_000)),
        ]);
        let input = guarded(|| {
            AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings_sourceFormatHint(
                AVMediaTypeAudio.unwrap(),
                (!is_plain).then_some(&*compressed),
                Some(&format),
            )
        })?;
        guarded(|| writer.addInput(&input))?;
        Ok(Some(Sound {
            _reader: reader,
            output,
            next: first,
            input,
            is_finished: false,
        }))
    }
}

/// Reads all sound of `mix` as one, uncompressed.
fn read_mix(
    mix: &AVMutableComposition,
    volumes: &AVMutableAudioMix,
) -> Result<(Retained<AVAssetReader>, Retained<AVAssetReaderOutput>), Reason> {
    // SAFETY: constants, with the types that AVFoundation documents for them.
    unsafe {
        let number = NSNumber::new_u32;
        let samples = settings(&[
            (AVFormatIDKey.unwrap(), &number(kAudioFormatLinearPCM)),
            (AVSampleRateKey.unwrap(), &NSNumber::new_f64(48_000.0)),
            (AVNumberOfChannelsKey.unwrap(), &number(2)),
        ]);
        let reader = AVAssetReader::initWithAsset_error(AVAssetReader::alloc(), mix)
            .map_err(|error| error.localizedDescription().to_string())?;
        let tracks = mix.tracksWithMediaType(AVMediaTypeAudio.unwrap());
        let tracks: Vec<Retained<AVAssetTrack>> = tracks
            .iter()
            .map(|track| Retained::into_super(Retained::into_super(track)))
            .collect();
        let output = guarded(|| {
            AVAssetReaderAudioMixOutput::assetReaderAudioMixOutputWithAudioTracks_audioSettings(
                &NSArray::from_retained_slice(&tracks),
                Some(&samples),
            )
        })?;
        output.setAudioMix(Some(volumes));
        output.setAlwaysCopiesSampleData(false);
        guarded(|| reader.addOutput(&output))?;
        if !guarded(|| reader.startReading())? {
            let error = reader.error();
            return Err(error.map_or_else(media::unknown, |error| {
                error.localizedDescription().to_string()
            }));
        }
        Ok((reader, Retained::into_super(output)))
    }
}
