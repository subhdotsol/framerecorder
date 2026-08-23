//! Which parts of a recording are kept. Everything else, like zooms and captions, stays in the
//! time of the recording, so that it belongs to its moment whatever is cut out before it.

use std::path::Path;

use media::{Reason, SECOND, time};
use objc2::rc::Retained;
use objc2_av_foundation::*;
use objc2_core_media::{CMTime, CMTimeRange};
use objc2_foundation::NSURL;
use serde::{Deserialize, Serialize};

/// Seconds. Shorter parts would only flash by.
pub const SHORTEST: f64 = 0.1;

/// A part of the recording, in its seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub start: f64,
    pub end: f64,
}

impl Part {
    pub fn length(self) -> f64 {
        self.end - self.start
    }
}

/// The parts that are kept, in order. They do not overlap, and there is at least one.
#[derive(Clone, Debug, PartialEq)]
pub struct Cuts(Vec<Part>);

impl Cuts {
    /// `parts` as they were saved. None means everything.
    pub fn new(parts: &[Part], length: f64) -> Self {
        let mut kept: Vec<Part> = Vec::new();
        for part in parts {
            let start = part.start.max(kept.last().map_or(0.0, |last| last.end));
            let end = part.end.min(length);
            if end - start >= SHORTEST / 2.0 {
                kept.push(Part { start, end });
            }
        }
        if kept.is_empty() {
            kept.push(Part {
                start: 0.0,
                end: length,
            });
        }
        Self(kept)
    }

    /// The same video with as few parts as possible. A split alone does not change it.
    pub fn joined(&self) -> Self {
        let mut parts: Vec<Part> = Vec::new();
        for part in &self.0 {
            match parts.last_mut() {
                Some(last) if part.start <= last.end => last.end = part.end,
                _ => parts.push(*part),
            }
        }
        Self(parts)
    }

    pub fn parts(&self) -> &[Part] {
        &self.0
    }

    /// The length of the finished video.
    pub fn length(&self) -> f64 {
        self.0.iter().map(|part| part.length()).sum()
    }

    /// Whether anything is left out.
    pub fn is_cut(&self, length: f64) -> bool {
        self.length() < length - 1e-3
    }

    /// The moment of the recording that is shown at `at` in the finished video.
    pub fn to_recording(&self, at: f64) -> f64 {
        let mut before = 0.0;
        for part in &self.0 {
            if at < before + part.length() {
                return part.start + (at - before).max(0.0);
            }
            before += part.length();
        }
        self.0.last().map_or(0.0, |last| last.end)
    }

    /// Where a moment of the recording is in the finished video. For one that was cut out, that is
    /// where the next part starts.
    pub fn to_video(&self, moment: f64) -> f64 {
        let mut before = 0.0;
        for part in &self.0 {
            if moment < part.end {
                return before + (moment - part.start).max(0.0);
            }
            before += part.length();
        }
        before
    }

    /// Splits the part that is shown at `at`, unless one half would be too short.
    pub fn split(&mut self, at: f64) -> bool {
        let moment = self.to_recording(at);
        let part = self
            .0
            .iter()
            .position(|part| moment - part.start >= SHORTEST && part.end - moment >= SHORTEST);
        let Some(i) = part else {
            return false;
        };
        let end = std::mem::replace(&mut self.0[i].end, moment);
        self.0.insert(i + 1, Part { start: moment, end });
        true
    }

    /// Leaves out a part. The last one stays.
    pub fn remove(&mut self, number: usize) -> bool {
        let can_remove = self.0.len() > 1 && number < self.0.len();
        if can_remove {
            self.0.remove(number);
        }
        can_remove
    }

    /// Moves the start or the end of a part, up to its neighbors and to what was recorded.
    pub fn trim(&mut self, number: usize, is_start: bool, moment: f64, length: f64) {
        let from = number.checked_sub(1).map_or(0.0, |i| self.0[i].end);
        let to = self.0.get(number + 1).map_or(length, |next| next.start);
        let Some(part) = self.0.get_mut(number) else {
            return;
        };
        if is_start {
            part.start = moment.min(part.end - SHORTEST).max(from);
        } else {
            part.end = moment.max(part.start + SHORTEST).min(to);
        }
    }
}

/// The file at `path` with only the parts that are kept.
pub(crate) fn cut(path: &Path, cuts: &Cuts) -> Result<Retained<AVMutableComposition>, Reason> {
    let url = NSURL::from_file_path(path).ok_or("the file path is not valid")?;
    let at = |seconds: f64| -> CMTime { time((seconds * SECOND as f64).round() as i64, SECOND) };
    // SAFETY: plain calls. They wait for the file, which is on this Mac.
    #[expect(deprecated, reason = "the replacements cannot be waited for")]
    unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        // A facecam can be slightly shorter than the screen.
        let whole = asset.duration().seconds();
        let result = AVMutableComposition::composition();
        let mut place = 0.0;
        for part in cuts.parts() {
            let end = part.end.min(whole);
            if end > part.start {
                let range = CMTimeRange {
                    start: at(part.start),
                    duration: at(end - part.start),
                };
                result
                    .insertTimeRange_ofAsset_atTime_error(range, &asset, at(place))
                    .map_err(|error| error.localizedDescription().to_string())?;
            }
            place += part.length();
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cuts(parts: &[(f64, f64)]) -> Cuts {
        let parts = parts.iter().map(|(start, end)| Part {
            start: *start,
            end: *end,
        });
        Cuts::new(&parts.collect::<Vec<_>>(), 20.0)
    }

    fn ranges(cuts: &Cuts) -> Vec<(f64, f64)> {
        cuts.parts()
            .iter()
            .map(|part| (part.start, part.end))
            .collect()
    }

    #[test]
    fn time_goes_both_ways() {
        let cuts = cuts(&[(2.0, 5.0), (10.0, 14.0)]);
        assert_eq!(cuts.length(), 7.0);
        assert_eq!(cuts.to_recording(0.0), 2.0);
        assert_eq!(cuts.to_recording(3.5), 10.5);
        assert_eq!(cuts.to_recording(99.0), 14.0);
        assert_eq!(cuts.to_video(3.0), 1.0);
        assert_eq!(cuts.to_video(7.0), 3.0, "cut out");
        assert_eq!(cuts.to_video(12.0), 5.0);
        assert_eq!(cuts.to_video(19.0), 7.0);
    }

    #[test]
    fn parts_can_be_split_removed_and_trimmed() {
        let mut cuts = cuts(&[]);
        assert_eq!(ranges(&cuts), [(0.0, 20.0)]);
        assert!(!cuts.is_cut(20.0) && !cuts.remove(0));
        assert!(cuts.split(5.0) && cuts.split(12.0));
        assert_eq!(ranges(&cuts), [(0.0, 5.0), (5.0, 12.0), (12.0, 20.0)]);
        assert_eq!(ranges(&cuts.joined()), [(0.0, 20.0)]);
        assert!(!cuts.split(5.05), "too short");
        assert!(cuts.remove(1));
        assert_eq!(ranges(&cuts), [(0.0, 5.0), (12.0, 20.0)]);
        assert_eq!(cuts.joined(), cuts);
        // A trimmed part can come back, up to its neighbor.
        cuts.trim(0, false, 99.0, 20.0);
        assert_eq!(ranges(&cuts)[0], (0.0, 12.0));
        cuts.trim(1, true, 19.99, 20.0);
        assert_eq!(ranges(&cuts)[1], (19.9, 20.0));
        cuts.trim(0, true, -3.0, 20.0);
        assert_eq!(ranges(&cuts)[0].0, 0.0);
    }

    #[test]
    fn damaged_parts_are_repaired() {
        assert_eq!(ranges(&cuts(&[(3.0, 1.0), (4.0, 99.0)])), [(4.0, 20.0)]);
        assert_eq!(
            ranges(&cuts(&[(0.0, 5.0), (3.0, 8.0)])),
            [(0.0, 5.0), (5.0, 8.0)]
        );
    }
}
