//! Puts clips and sounds together for AVFoundation, which then plays or reads them like one file.

use std::path::Path;
use std::ptr::NonNull;

use media::{Reason, SECOND, guarded, settings, time};
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_av_foundation::*;
use objc2_avf_audio::*;
use objc2_core_audio_types::kAudioFormatLinearPCM;
use objc2_core_media::{CMTime, CMTimeRange};
use objc2_foundation::{NSArray, NSNumber, NSURL};

use crate::cuts::{Cuts, Part};
use crate::reel::{Reel, Source};
use crate::scene::Sound;

fn at(seconds: f64) -> CMTime {
    time((seconds * SECOND as f64).round() as i64, SECOND)
}

fn range(start: f64, length: f64) -> CMTimeRange {
    CMTimeRange {
        start: at(start),
        duration: at(length),
    }
}

/// A track of a file.
struct Found {
    track: Retained<AVAssetTrack>,
    length: f64,
    /// The track itself does not keep its file open.
    asset: Retained<AVURLAsset>,
}

/// Nothing if the file has no track of this kind.
fn track_of(path: &Path, kind: &AVMediaType) -> Option<Found> {
    let url = NSURL::from_file_path(path)?;
    // SAFETY: plain property reads. They wait for the file, which is on this Mac.
    #[expect(deprecated, reason = "the replacements cannot be waited for")]
    unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let track = asset.tracksWithMediaType(kind).firstObject()?;
        let length = track.timeRange().duration.seconds();
        Some(Found {
            track,
            length,
            asset,
        })
    }
}

/// How long a sound file is. Nothing if it has no sound.
pub fn sound_length(path: &Path) -> Option<f64> {
    // SAFETY: a constant.
    track_of(path, unsafe { AVMediaTypeAudio }?).map(|found| found.length)
}

/// How loud a sound file is, from 0 to 1, in `count` steps over its whole length.
pub fn loudness(path: &Path, count: usize) -> Vec<f32> {
    let mut steps = vec![0.0_f32; count];
    // SAFETY: a constant.
    let kind = unsafe { AVMediaTypeAudio }.unwrap();
    let Some(found) = track_of(path, kind) else {
        return steps;
    };
    const RATE: f64 = 8000.0;
    let total = (found.length * RATE).max(1.0);
    let mut number = 0_usize;
    let result = read_samples(&found, RATE, |samples| {
        for sample in samples {
            let step = (number as f64 / total * count as f64) as usize;
            let step = &mut steps[step.min(count - 1)];
            *step = step.max(f32::from(sample.unsigned_abs()) / 32768.0);
            number += 1;
        }
    });
    // A quiet file is drawn as large as a loud one.
    let loudest = steps.iter().copied().fold(0.0, f32::max);
    if result.is_ok() && loudest > 0.0 {
        for step in &mut steps {
            *step /= loudest;
        }
    }
    steps
}

/// Hands the samples of a sound over, with one channel and 16 bits.
fn read_samples(found: &Found, rate: f64, mut take: impl FnMut(&[i16])) -> Result<(), Reason> {
    // SAFETY: constants, with the types that AVFoundation documents for them. The samples are
    // copied into memory of the right size.
    unsafe {
        let format = settings(&[
            (
                AVFormatIDKey.unwrap(),
                &NSNumber::new_u32(kAudioFormatLinearPCM),
            ),
            (AVSampleRateKey.unwrap(), &NSNumber::new_f64(rate)),
            (AVNumberOfChannelsKey.unwrap(), &NSNumber::new_u32(1)),
            (AVLinearPCMBitDepthKey.unwrap(), &NSNumber::new_u32(16)),
            (AVLinearPCMIsFloatKey.unwrap(), &NSNumber::new_bool(false)),
            (
                AVLinearPCMIsBigEndianKey.unwrap(),
                &NSNumber::new_bool(false),
            ),
        ]);
        let reader = AVAssetReader::initWithAsset_error(AVAssetReader::alloc(), &found.asset)
            .map_err(|error| error.localizedDescription().to_string())?;
        let output = guarded(|| {
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
                &found.track,
                Some(&format),
            )
        })?;
        guarded(|| reader.addOutput(&output))?;
        guarded(|| reader.startReading())?;
        let mut samples: Vec<i16> = Vec::new();
        while let Some(sample) = output.copyNextSampleBuffer() {
            let Some(block) = sample.data_buffer() else {
                continue;
            };
            let length = block.data_length();
            samples.resize(length / size_of::<i16>(), 0);
            let to = NonNull::from(samples.as_mut_slice()).cast();
            if block.copy_data_bytes(0, length, to) == 0 {
                take(&samples);
            }
        }
        Ok(())
    }
}

fn new_track(
    mix: &AVMutableComposition,
    kind: &AVMediaType,
) -> Result<Retained<AVMutableCompositionTrack>, Reason> {
    /// Lets AVFoundation choose the number.
    const ANY: i32 = 0;
    // SAFETY: a plain call.
    let track = unsafe { mix.addMutableTrackWithMediaType_preferredTrackID(kind, ANY) };
    track.ok_or_else(|| "macOS cannot put these clips together".into())
}

/// Puts the clips of one kind into a track: the picture, the sound or the facecam. Where a video
/// has nothing of that kind, there is a gap.
fn add_clips(
    mix: &AVMutableComposition,
    kind: &AVMediaType,
    reel: &Reel,
    cuts: &Cuts,
    file: impl Fn(&Source, Part) -> Option<&Path>,
) -> Result<Retained<AVMutableCompositionTrack>, Reason> {
    let track = new_track(mix, kind)?;
    let mut place = 0.0;
    for part in cuts.parts() {
        let source = reel.at(part.start);
        let found = file(source, *part).and_then(|path| track_of(path, kind));
        if let Some(found) = found {
            // The sound and the facecam can end a little earlier than the screen.
            let start = part.start - source.start;
            let length = (part.end - part.start).min(found.length - start);
            if length > 0.0 {
                // SAFETY: plain calls.
                unsafe {
                    track
                        .insertTimeRange_ofTrack_atTime_error(
                            range(start, length),
                            &found.track,
                            at(place),
                        )
                        .map_err(|error| error.localizedDescription().to_string())?;
                    if part.speed != 1.0 {
                        let long = at(length / part.speed);
                        track.scaleTimeRange_toDuration(range(place, length), long);
                    }
                }
            }
        }
        place += part.length();
    }
    Ok(track)
}

/// The pictures of all clips.
pub(crate) fn pictures(
    mix: &AVMutableComposition,
    reel: &Reel,
    cuts: &Cuts,
    of_facecam: bool,
) -> Result<(), Reason> {
    // SAFETY: a constant.
    let kind = unsafe { AVMediaTypeVideo }.unwrap();
    add_clips(mix, kind, reel, cuts, |source, _| {
        if of_facecam {
            source.facecam.as_ref().map(|facecam| &*facecam.path)
        } else {
            Some(&source.path)
        }
    })?;
    Ok(())
}

/// Where the sound of a clip comes from. The video has all of it in one, which is enough unless the
/// user wants another balance.
#[derive(Clone, Copy)]
enum Voice {
    Mixed,
    Microphone,
    System,
}

impl Voice {
    fn file(self, source: &Source, part: Part) -> Option<&Path> {
        let sounds = source.sounds.as_ref().filter(|_| part.has_own_mix());
        match (self, sounds) {
            (Self::Mixed, None) => Some(&source.path),
            (Self::Microphone, Some(sounds)) => Some(&sounds.microphone),
            (Self::System, Some(sounds)) => Some(&sounds.system),
            _ => None,
        }
    }

    fn volume(self, part: Part) -> f64 {
        let own = match self {
            // Both are the same, or there is only one.
            Self::Mixed | Self::Microphone => part.microphone,
            Self::System => part.system,
        };
        part.volume * own
    }
}

/// Whether any clip has another balance of its two sounds than the video.
pub(crate) fn has_own_mix(reel: &Reel, cuts: &Cuts) -> bool {
    let mut parts = cuts.parts().iter();
    parts.any(|part| part.has_own_mix() && reel.at(part.start).sounds.is_some())
}

/// The sound of all clips and the added sounds, with their volumes.
pub(crate) fn sounds(
    mix: &AVMutableComposition,
    reel: &Reel,
    cuts: &Cuts,
    sounds: &[Sound],
) -> Result<Retained<AVMutableAudioMix>, Reason> {
    // SAFETY: a constant.
    let kind = unsafe { AVMediaTypeAudio }.unwrap();
    let mut volumes = Vec::new();
    let voices: &[Voice] = if has_own_mix(reel, cuts) {
        &[Voice::Mixed, Voice::Microphone, Voice::System]
    } else {
        &[Voice::Mixed]
    };
    for voice in voices {
        let track = add_clips(mix, kind, reel, cuts, |source, part| {
            voice.file(source, part)
        })?;
        // SAFETY: plain calls.
        unsafe {
            let volume =
                AVMutableAudioMixInputParameters::audioMixInputParametersWithTrack(Some(&track));
            for (i, part) in cuts.parts().iter().enumerate() {
                volume.setVolume_atTime(voice.volume(*part) as f32, at(cuts.start(i)));
            }
            volumes.push(Retained::into_super(volume));
        }
    }
    // SAFETY: plain calls.
    unsafe {
        for sound in sounds {
            let end = (sound.start + sound.length).min(cuts.length());
            let Some(found) = track_of(&sound.path, kind) else {
                let name = sound.path.file_name().unwrap_or_default().to_string_lossy();
                return Err(format!("the sound {name} is missing or cannot be played"));
            };
            let length = (end - sound.start).min(found.length - sound.offset);
            if length <= 0.0 {
                continue;
            }
            let track = new_track(mix, kind)?;
            track
                .insertTimeRange_ofTrack_atTime_error(
                    range(sound.offset, length),
                    &found.track,
                    at(sound.start),
                )
                .map_err(|error| error.localizedDescription().to_string())?;
            let volume =
                AVMutableAudioMixInputParameters::audioMixInputParametersWithTrack(Some(&track));
            volume.setVolume_atTime(sound.volume as f32, at(0.0));
            volumes.push(Retained::into_super(volume));
        }
        let mix = AVMutableAudioMix::audioMix();
        mix.setInputParameters(&NSArray::from_retained_slice(&volumes));
        Ok(mix)
    }
}
