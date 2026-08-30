//! Sound tracks. All sound becomes 48 kHz stereo, is placed by its time and mixed if there are
//! several sources. What is missing is silence, so sound never drifts from the picture.

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::ptr::{self, NonNull};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVFileTypeAppleM4A, AVMediaTypeAudio,
};
use objc2_avf_audio::{
    AVAudioBuffer, AVAudioCommonFormat, AVAudioConverter, AVAudioConverterInputStatus,
    AVAudioFormat, AVAudioPCMBuffer,
};
use objc2_core_audio_types::{
    AudioStreamBasicDescription, kAudioFormatFlagIsFloat, kAudioFormatFlagIsNonInterleaved,
    kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMAudioFormatDescriptionCreate, CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMTime,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use screencapturekit::prelude::CMSampleBuffer as Sample;

use crate::writer::{
    Reason, SECOND, create_writer, finish_writer, guarded, settings, start_writer, time,
};

const RATE: i64 = 48_000;
const CHANNELS: usize = 2;
/// Positions are in audio frames, `RATE` per second. Smaller gaps and overlaps between two
/// packets of the same source are clock noise.
const TOLERANCE: i64 = RATE / 100;
/// How long the mix waits for a source that is behind the others.
const WAIT: i64 = RATE / 2;
/// Sound that is kept while the encoder is busy. The oldest is dropped beyond this.
const BACKLOG: i64 = 20 * RATE;
/// The most sound handed to the encoder at once.
const CHUNK: i64 = RATE / 10;

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {
    static AVFormatIDKey: &'static NSString;
    static AVSampleRateKey: &'static NSString;
    static AVNumberOfChannelsKey: &'static NSString;
    static AVEncoderBitRateKey: &'static NSString;
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMAudioFormatDescriptionGetStreamBasicDescription(
        format: &CMFormatDescription,
    ) -> *const AudioStreamBasicDescription;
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

fn aac() -> Retained<NSDictionary<NSString, AnyObject>> {
    const AAC: i64 = u32::from_be_bytes(*b"aac ") as i64;
    let number = NSNumber::new_i64;
    // SAFETY: these constants always exist.
    unsafe {
        settings(&[
            (AVFormatIDKey, &number(AAC)),
            (AVSampleRateKey, &number(RATE)),
            (AVNumberOfChannelsKey, &number(CHANNELS as i64)),
            (AVEncoderBitRateKey, &number(192_000)),
        ])
    }
}

/// Turns the sound of one source into 48 kHz stereo.
#[derive(Default)]
pub(crate) struct Converter(Option<Resampler>);

struct Resampler {
    rate: f64,
    from: Retained<AVAudioFormat>,
    to: Retained<AVAudioFormat>,
    converter: Retained<AVAudioConverter>,
}

impl Converter {
    /// The samples of both channels in turns, or nothing if macOS delivers a format that it never
    /// does today.
    pub fn convert(&mut self, sample: &Sample) -> Option<Vec<f32>> {
        // SAFETY: `sample` is a valid sample buffer that outlives this borrow.
        let buffer = unsafe { &*sample.as_ptr().cast::<CMSampleBuffer>() };
        // SAFETY: plain property reads. The description lives as long as `format`.
        let (format, data) = unsafe { (buffer.format_description()?, buffer.data_buffer()?) };
        let format =
            unsafe { CMAudioFormatDescriptionGetStreamBasicDescription(&format).as_ref()? };
        let is_float = format.mFormatFlags & kAudioFormatFlagIsFloat != 0;
        if format.mFormatID != kAudioFormatLinearPCM || !is_float || format.mBitsPerChannel != 32 {
            return None;
        }
        let channels = format.mChannelsPerFrame as usize;
        let frames = usize::try_from(sample.num_samples()).ok()?;
        let mut samples = vec![0_f32; frames * channels];
        // SAFETY: `samples` has room for this many bytes, and any bytes are valid floats.
        let status = unsafe {
            let bytes = size_of_val(samples.as_slice());
            data.copy_data_bytes(0, bytes, NonNull::from(samples.as_mut_slice()).cast())
        };
        if status != 0 || samples.is_empty() {
            return None;
        }

        let is_split = format.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0;
        let at = |frame: usize, channel: usize| {
            samples[if is_split {
                channel * frames + frame
            } else {
                frame * channels + channel
            }]
        };
        let stereo = (0..frames).flat_map(|frame| match channels {
            1 => [at(frame, 0); 2],
            2 => [at(frame, 0), at(frame, 1)],
            // An audio interface. The microphone can be on any of its inputs.
            _ => [(0..channels).map(|channel| at(frame, channel)).sum(); 2],
        });
        let stereo: Vec<f32> = stereo.collect();
        if format.mSampleRate == RATE as f64 {
            return Some(stereo);
        }
        if self.0.as_ref().is_none_or(|r| r.rate != format.mSampleRate) {
            self.0 = Resampler::new(format.mSampleRate);
        }
        self.0.as_ref()?.run(&stereo)
    }
}

impl Resampler {
    fn new(rate: f64) -> Option<Self> {
        // SAFETY: valid formats.
        unsafe {
            let format = |rate| {
                AVAudioFormat::initWithCommonFormat_sampleRate_channels_interleaved(
                    AVAudioFormat::alloc(),
                    AVAudioCommonFormat::PCMFormatFloat32,
                    rate,
                    CHANNELS as u32,
                    true,
                )
            };
            let (from, to) = (format(rate)?, format(RATE as f64)?);
            let converter =
                AVAudioConverter::initFromFormat_toFormat(AVAudioConverter::alloc(), &from, &to)?;
            Some(Self {
                rate,
                from,
                to,
                converter,
            })
        }
    }

    fn run(&self, stereo: &[f32]) -> Option<Vec<f32>> {
        let frames = stereo.len() / CHANNELS;
        let capacity = (frames as f64 * RATE as f64 / self.rate) as u32 + 256;
        // SAFETY: both buffers hold interleaved floats, so their first channel pointer is the
        // start of all samples. Only their capacity is written, and only their length is read.
        unsafe {
            let buffer = |format, frames| {
                let buffer = AVAudioPCMBuffer::alloc();
                AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(buffer, format, frames)
            };
            let input = buffer(&self.from, frames as u32)?;
            let output = buffer(&self.to, capacity)?;
            input.setFrameLength(frames as u32);
            let start = (*input.floatChannelData()).as_ptr();
            ptr::copy_nonoverlapping(stereo.as_ptr(), start, stereo.len());

            // The converter asks until it gets nothing. It keeps what it needs for the next call.
            let is_given = Cell::new(false);
            let give = RcBlock::new(
                move |_: u32, mut status: NonNull<AVAudioConverterInputStatus>| {
                    if is_given.replace(true) {
                        *status.as_mut() = AVAudioConverterInputStatus::NoDataNow;
                        return ptr::null_mut();
                    }
                    *status.as_mut() = AVAudioConverterInputStatus::HaveData;
                    let buffer: &AVAudioBuffer = &input;
                    ptr::from_ref(buffer).cast_mut()
                },
            );
            self.converter.convertToBuffer_error_withInputFromBlock(
                &output,
                None,
                RcBlock::as_ptr(&give),
            );
            let length = output.frameLength() as usize * CHANNELS;
            let start = (*output.floatChannelData()).as_ptr();
            Some(std::slice::from_raw_parts(start, length).to_vec())
        }
    }
}

/// One sound track of a file. Mixes its sources.
pub(crate) struct Track {
    input: Retained<AVAssetWriterInput>,
    format: CFRetained<CMFormatDescription>,
    /// Where each source ends, once it has started.
    ends: Vec<Option<i64>>,
    /// The mix that is not written yet, and the position where it starts.
    mix: VecDeque<f32>,
    start: i64,
}

impl Track {
    /// Adds a track to `writer`, which must not have started.
    pub fn add_to(writer: &AVAssetWriter, sources: usize) -> Result<Self, Reason> {
        let format = AudioStreamBasicDescription {
            mSampleRate: RATE as f64,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: 8,
            mFramesPerPacket: 1,
            mBytesPerFrame: 8,
            mChannelsPerFrame: CHANNELS as u32,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        let mut description = ptr::null();
        // SAFETY: valid pointers. The description is ours to release.
        let format = unsafe {
            CMAudioFormatDescriptionCreate(
                None,
                NonNull::from(&format),
                0,
                ptr::null(),
                0,
                ptr::null(),
                None,
                NonNull::from(&mut description),
            );
            let description = NonNull::new(description.cast_mut());
            CFRetained::from_raw(description.ok_or("could not prepare sound")?.cast())
        };
        // SAFETY: the settings hold the types that AVFoundation documents for each key.
        let input = unsafe {
            let audio = AVMediaTypeAudio.ok_or("could not prepare sound")?;
            let input = guarded(|| {
                AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    audio,
                    Some(&aac()),
                )
            })?;
            input.setExpectsMediaDataInRealTime(true);
            guarded(|| writer.addInput(&input))?;
            input
        };
        Ok(Self {
            input,
            format,
            ends: vec![None; sources],
            mix: VecDeque::new(),
            start: 0,
        })
    }

    pub fn sources(&self) -> usize {
        self.ends.len()
    }

    fn mix_end(&self) -> i64 {
        self.start + (self.mix.len() / CHANNELS) as i64
    }

    /// Mixes in sound of `source` that started at the video time `at`.
    pub fn add(&mut self, source: usize, at: i64, samples: &[f32]) {
        let mut position = at * RATE / SECOND;
        if let Some(end) = self.ends[source]
            && (position - end).abs() <= TOLERANCE
        {
            position = end;
        }
        let end = position + (samples.len() / CHANNELS) as i64;
        // Sound that came twice, that is from before the first frame, or that came too late.
        let first = self.start.max(self.ends[source].unwrap_or(0));
        self.ends[source] = Some(end.max(first));
        let skipped = (first - position).max(0) as usize * CHANNELS;
        let Some(samples) = samples.get(skipped..).filter(|rest| !rest.is_empty()) else {
            return;
        };
        self.fill(end);
        let offset = (position.max(first) - self.start) as usize * CHANNELS;
        for (mixed, sample) in self.mix.range_mut(offset..).zip(samples) {
            *mixed += sample;
        }
        let too_much = self.mix_end() - self.start - BACKLOG;
        if too_much > 0 {
            self.mix.drain(..too_much as usize * CHANNELS);
            self.start += too_much;
        }
    }

    /// Lengthens the mix to `end` with silence.
    fn fill(&mut self, end: i64) {
        let length = (end - self.start).max(0) as usize * CHANNELS;
        if length > self.mix.len() {
            self.mix.resize(length, 0.0);
        }
    }

    fn is_ready(&self) -> bool {
        // SAFETY: a plain property read.
        unsafe { self.input.isReadyForMoreMediaData() }
    }

    /// Writes what all sources have reached. Waits only a moment for one that is behind.
    pub fn write(&mut self) -> Result<(), Reason> {
        let latest = self.mix_end();
        let ends = self.ends.iter().map(|end| end.unwrap_or(0));
        let end = ends.min().unwrap_or(latest).max(latest - WAIT);
        self.write_until(end)
    }

    fn write_until(&mut self, end: i64) -> Result<(), Reason> {
        while self.start < end && self.is_ready() {
            let frames = (end - self.start).min(CHUNK);
            let samples = self.mix.drain(..frames as usize * CHANNELS);
            // Two loud sources together can exceed the range.
            let samples: Vec<f32> = samples.map(|sample| sample.clamp(-1.0, 1.0)).collect();
            let sample = self.sample(&samples, frames);
            let sample = sample.ok_or("could not prepare sound")?;
            // SAFETY: the input is ready, and `guarded` handles a failure since that check.
            if !guarded(|| unsafe { self.input.appendSampleBuffer(&sample) })? {
                return Err("could not write sound".into());
            }
            self.start += frames;
        }
        Ok(())
    }

    fn sample(&self, samples: &[f32], frames: i64) -> Option<CFRetained<CMSampleBuffer>> {
        let bytes = size_of_val(samples);
        let (mut data, mut sample) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: Core Media allocates `bytes` bytes, which are filled before use. Both objects
        // are ours to release.
        unsafe {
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
            let data = CFRetained::from_raw(NonNull::new(data)?);
            CMBlockBuffer::replace_data_bytes(NonNull::from(samples).cast(), &data, 0, bytes);
            CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                ptr::null(),
                &data,
                &self.format,
                frames as isize,
                time(self.start, RATE),
                ptr::null(),
                &mut sample,
            );
            Some(CFRetained::from_raw(NonNull::new(sample)?))
        }
    }

    /// Writes everything up to the video time `end` and closes the track.
    pub fn finish(&mut self, end: i64) -> Result<(), Reason> {
        let end = end * RATE / SECOND;
        self.fill(end);
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.start < end && Instant::now() < deadline {
            self.write_until(end)?;
            std::thread::sleep(Duration::from_millis(2));
        }
        // SAFETY: a plain call.
        guarded(|| unsafe { self.input.markAsFinished() })
    }
}

/// A sound file with one source, so that it can be edited apart from the video.
pub(crate) struct SoundFile {
    path: PathBuf,
    writer: Retained<AVAssetWriter>,
    track: Track,
}

impl SoundFile {
    pub fn create(path: PathBuf) -> Result<Self, Reason> {
        // SAFETY: the constant exists on every macOS we support.
        let file_type = unsafe { AVFileTypeAppleM4A }.ok_or("could not prepare sound")?;
        let writer = create_writer(&path, file_type)?;
        let track = Track::add_to(&writer, 1)?;
        start_writer(&writer)?;
        Ok(Self {
            path,
            writer,
            track,
        })
    }

    pub fn add(&mut self, at: i64, samples: &[f32]) -> Result<(), Reason> {
        self.track.add(0, at, samples);
        self.track.write()
    }

    pub fn finish(mut self, end: i64) -> Result<PathBuf, Reason> {
        self.track.finish(end)?;
        finish_writer(&self.writer, end)?;
        Ok(self.path)
    }

    /// Gives up on this file.
    pub fn remove(self) {
        // SAFETY: a plain call. It is not allowed after a failure, which `guarded` handles.
        let _ = guarded(|| unsafe { self.writer.cancelWriting() });
        let _ = std::fs::remove_file(self.path);
    }
}
