//! Writing video files with AVFoundation, shared by recording and export.

use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::mpsc::channel;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_av_foundation::*;
use objc2_core_foundation::{CFRetained, CGSize};
use objc2_core_graphics::CGImage;
use objc2_core_media::CMTime;
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL, ns_string};

/// Nanoseconds.
pub const SECOND: i64 = 1_000_000_000;
/// The rate the video is meant for. Sets the bitrate and the length of the last frame.
pub const VIDEO_FPS: i64 = 60;
/// Seconds. At most this much is lost if the app is killed.
const PIECE: i64 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Codec {
    /// Plays almost anywhere, but Apple's encoder needs more memory for it.
    H264,
    #[default]
    Hevc,
}

pub fn time(value: i64, timescale: i64) -> CMTime {
    // SAFETY: plain values.
    unsafe { CMTime::new(value, timescale as i32) }
}

/// Why the file could not be written.
pub type Reason = String;

/// AVAssetWriter throws when it is used after a failure, and it can fail at any moment.
pub fn guarded<T>(call: impl FnOnce() -> T) -> Result<T, Reason> {
    objc2::exception::catch(AssertUnwindSafe(call))
        .map_err(|exception| exception.map_or_else(unknown, |e| e.to_string()))
}

pub fn settings(
    entries: &[(&NSString, &AnyObject)],
) -> Retained<NSDictionary<NSString, AnyObject>> {
    let (keys, values): (Vec<_>, Vec<_>) = entries.iter().copied().unzip();
    NSDictionary::from_slices(&keys, &values)
}

/// A writer for `path` that has no tracks yet.
pub fn create_writer(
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
pub fn start_writer(writer: &AVAssetWriter) -> Result<(), Reason> {
    // SAFETY: plain calls, guarded against a failed writer.
    unsafe {
        if !guarded(|| writer.startWriting())? {
            return Err(reason(writer));
        }
        guarded(|| writer.startSessionAtSourceTime(time(0, SECOND)))
    }
}

/// Completes the file and waits for it. All tracks must be finished.
pub fn finish_writer(writer: &AVAssetWriter, end: i64) -> Result<(), Reason> {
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

/// An early picture of a video, at most `side` pixels wide and high.
pub fn thumbnail(path: &Path, side: f64) -> Option<CFRetained<CGImage>> {
    let url = NSURL::from_file_path(path)?;
    // SAFETY: plain calls. They wait for the file, which is on this Mac.
    #[expect(deprecated, reason = "the replacement cannot be waited for")]
    unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
        generator.setMaximumSize(CGSize::new(side, side));
        generator.setAppliesPreferredTrackTransform(true);
        let at = time(1, 1);
        let picture = generator.copyCGImageAtTime_actualTime_error(at, std::ptr::null_mut());
        // Shorter than a second.
        let first =
            || generator.copyCGImageAtTime_actualTime_error(time(0, 1), std::ptr::null_mut());
        picture.or_else(|_| first()).ok().map(Into::into)
    }
}

/// Small pictures of a video at these seconds, one after the other. Stops when `show` says so.
pub fn thumbnails(
    path: &Path,
    side: f64,
    moments: &[f64],
    mut show: impl FnMut(usize, CFRetained<CGImage>) -> bool,
) {
    let Some(url) = NSURL::from_file_path(path) else {
        return;
    };
    // SAFETY: plain calls. They wait for the file, which is on this Mac.
    #[expect(deprecated, reason = "the replacement cannot be waited for")]
    unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
        generator.setMaximumSize(CGSize::new(side, side));
        generator.setAppliesPreferredTrackTransform(true);
        for (number, moment) in moments.iter().enumerate() {
            let is_wanted = autoreleasepool(|_| {
                let at = time((moment * 600.0) as i64, 600);
                let picture =
                    generator.copyCGImageAtTime_actualTime_error(at, std::ptr::null_mut());
                picture.map_or(true, |picture| show(number, picture.into()))
            });
            if !is_wanted {
                return;
            }
        }
    }
}

/// How long a video is. Nothing if it cannot be played.
pub fn video_length(path: &Path) -> Option<Duration> {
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
pub fn reason(writer: &AVAssetWriter) -> Reason {
    // SAFETY: a plain property read.
    let error = unsafe { writer.error() };
    error.map_or_else(unknown, |error| error.localizedDescription().to_string())
}

pub fn unknown() -> Reason {
    "macOS could not write the file".into()
}

/// 8 Mbit/s, or more for larger videos, to keep small text sharp.
fn bitrate(width: u32, height: u32) -> i64 {
    let pixels = i64::from(width) * i64::from(height) * VIDEO_FPS;
    (pixels * 15 / 100).max(8_000_000)
}

/// How a video is encoded. `is_fast` makes HEVC about 1.5 times as fast for slightly larger files,
/// and changes nothing for H.264.
///
/// # Safety
/// AVFoundation's constants must exist, which they do on every macOS we support.
pub unsafe fn video_settings(
    width: u32,
    height: u32,
    codec: Codec,
    is_fast: bool,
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
            // Video Toolbox's name for it. AVFoundation has none, but passes it on.
            (
                ns_string!("PrioritizeEncodingSpeedOverQuality"),
                &NSNumber::new_bool(is_fast),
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
