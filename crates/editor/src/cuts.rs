//! Which clips the finished video is made of. Everything else, like zooms and captions, stays in
//! the time of the reel, so that it belongs to its moment wherever a clip goes.

use serde::{Deserialize, Serialize};

/// Seconds of the finished video. Shorter clips would only flash by.
pub const SHORTEST: f64 = 0.1;
pub const SPEEDS: std::ops::RangeInclusive<f64> = 0.25..=16.0;

fn normal() -> f64 {
    1.0
}

/// A clip: a range of the reel in its seconds, and how it is played.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub start: f64,
    pub end: f64,
    /// 2 is twice as fast.
    #[serde(default = "normal")]
    pub speed: f64,
    /// 0 is silent, 1 is as loud as recorded.
    #[serde(default = "normal")]
    pub volume: f64,
    /// The same for each of the two sounds, if they were recorded separately.
    #[serde(default = "normal")]
    pub microphone: f64,
    #[serde(default = "normal")]
    pub system: f64,
}

impl Part {
    pub fn new(start: f64, end: f64) -> Self {
        Self {
            start,
            end,
            speed: 1.0,
            volume: 1.0,
            microphone: 1.0,
            system: 1.0,
        }
    }

    /// Whether the sound as it was mixed while recording is not enough.
    pub fn has_own_mix(self) -> bool {
        self.microphone != self.system
    }

    /// Seconds of the finished video.
    pub fn length(self) -> f64 {
        (self.end - self.start) / self.speed
    }

    /// Whether `next` goes on right where this one ends, so that nobody sees or hears a cut.
    fn is_continued_by(self, next: Self) -> bool {
        let continued = Self {
            start: self.end,
            end: next.end,
            ..self
        };
        next == continued
    }
}

/// The clips in the order in which they are played. There is at least one. The same moment may be
/// in several of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Cuts {
    parts: Vec<Part>,
    /// The lengths of the videos on the reel.
    sources: Vec<f64>,
}

impl Cuts {
    /// `parts` as they were saved. None means the whole first video of the reel.
    pub fn new(parts: &[Part], sources: &[f64]) -> Self {
        let mut cuts = Self {
            parts: Vec::new(),
            sources: sources.into(),
        };
        for part in parts {
            let (from, to) = cuts.source_of(part.start);
            let part = Part {
                start: part.start.max(from),
                end: part.end.min(to),
                speed: part.speed.clamp(*SPEEDS.start(), *SPEEDS.end()),
                volume: part.volume.clamp(0.0, 2.0),
                microphone: part.microphone.clamp(0.0, 2.0),
                system: part.system.clamp(0.0, 2.0),
            };
            if part.length() >= SHORTEST / 2.0 {
                cuts.parts.push(part);
            }
        }
        if cuts.parts.is_empty() {
            cuts.parts.push(Part::new(0.0, sources[0]));
        }
        cuts
    }

    /// Where the video that holds this moment of the reel starts and ends.
    pub fn source_of(&self, moment: f64) -> (f64, f64) {
        let mut from = 0.0;
        for length in &self.sources {
            if moment < from + length {
                return (from, from + length);
            }
            from += length;
        }
        let last = self.sources.last().copied().unwrap_or_default();
        (from - last, from)
    }

    /// The length of the reel.
    pub fn reel(&self) -> f64 {
        self.sources.iter().sum()
    }

    /// The same video with as few clips as possible. A split alone does not change it.
    pub fn joined(&self) -> Self {
        let mut parts: Vec<Part> = Vec::new();
        for part in &self.parts {
            match parts.last_mut() {
                // Two videos of the reel are never one clip.
                Some(last)
                    if last.is_continued_by(*part)
                        && self.source_of(last.start) == self.source_of(part.start) =>
                {
                    last.end = part.end;
                }
                _ => parts.push(*part),
            }
        }
        Self {
            parts,
            sources: self.sources.clone(),
        }
    }

    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The length of the finished video.
    pub fn length(&self) -> f64 {
        self.parts.iter().map(|part| part.length()).sum()
    }

    /// Whether this is just the first video, as it was recorded.
    pub fn is_plain(&self) -> bool {
        let end = self.sources[0];
        self.joined().parts == [Part::new(0.0, end)]
    }

    /// Where a clip starts in the finished video.
    pub fn start(&self, number: usize) -> f64 {
        self.parts[..number].iter().map(|part| part.length()).sum()
    }

    /// The clip that is played at `at` in the finished video, and the moment of the reel.
    pub fn at(&self, at: f64) -> (usize, f64) {
        let mut before = 0.0;
        for (i, part) in self.parts.iter().enumerate() {
            if at < before + part.length() {
                let moment = part.start + (at - before).max(0.0) * part.speed;
                return (i, moment);
            }
            before += part.length();
        }
        let last = self.parts.len() - 1;
        (last, self.parts[last].end)
    }

    pub fn to_recording(&self, at: f64) -> f64 {
        self.at(at).1
    }

    /// Where a moment of the reel is seen first in the finished video. For one that was cut out,
    /// that is where the next clip starts.
    pub fn to_video(&self, moment: f64) -> f64 {
        let holds = |part: &Part| part.start <= moment && moment < part.end;
        if let Some(i) = self.parts.iter().position(holds) {
            let part = self.parts[i];
            return self.start(i) + (moment - part.start) / part.speed;
        }
        let later = self.parts.iter().enumerate();
        let later = later.filter(|(_, part)| part.start >= moment);
        let next = later.min_by(|(_, a), (_, b)| a.start.total_cmp(&b.start));
        next.map_or(self.length(), |(i, _)| self.start(i))
    }

    /// Where a range of the reel is seen in the finished video.
    pub fn pieces(&self, start: f64, end: f64) -> Vec<(f64, f64)> {
        let mut pieces: Vec<(f64, f64)> = Vec::new();
        let mut before = 0.0;
        for part in &self.parts {
            let (from, to) = (start.max(part.start), end.min(part.end));
            if to > from {
                let place = |moment: f64| before + (moment - part.start) / part.speed;
                match pieces.last_mut() {
                    // It goes on in the next clip.
                    Some(last) if (last.1 - place(from)).abs() < 1e-6 => last.1 = place(to),
                    _ => pieces.push((place(from), place(to))),
                }
            }
            before += part.length();
        }
        pieces
    }

    /// Splits the clip that is shown at `at`, unless one half would be too short.
    pub fn split(&mut self, at: f64) -> bool {
        let (i, moment) = self.at(at);
        let part = self.parts[i];
        let (first, second) = (
            Part {
                end: moment,
                ..part
            },
            Part {
                start: moment,
                ..part
            },
        );
        let can_split = first.length() >= SHORTEST && second.length() >= SHORTEST;
        if can_split {
            self.parts.splice(i..=i, [first, second]);
        }
        can_split
    }

    /// Leaves out a clip. The last one stays.
    pub fn remove(&mut self, number: usize) -> bool {
        let can_remove = self.parts.len() > 1 && number < self.parts.len();
        if can_remove {
            self.parts.remove(number);
        }
        can_remove
    }

    /// Plays a clip twice.
    pub fn duplicate(&mut self, number: usize) {
        self.parts.insert(number + 1, self.parts[number]);
    }

    /// Puts a clip before the one that is at `place` now, or at the end. Returns its new number.
    pub fn shift(&mut self, number: usize, place: usize) -> usize {
        let part = self.parts.remove(number);
        let place = if place > number { place - 1 } else { place };
        self.parts.insert(place, part);
        place
    }

    /// Adds a whole video of the reel at `at`, and splits a clip for it if necessary.
    pub fn insert(&mut self, source: usize, at: f64) -> usize {
        let start = self.sources[..source].iter().sum();
        let part = Part::new(start, start + self.sources[source]);
        let (i, _) = self.at(at);
        let (from, to) = (self.start(i), self.start(i) + self.parts[i].length());
        let place = if self.split(at) || at - from > to - at {
            i + 1
        } else {
            i
        };
        self.parts.insert(place, part);
        place
    }

    /// Moves the start or the end of a clip, as far as its video goes. A neighbor that shows the
    /// time right before or after it is not repeated.
    pub fn trim(&mut self, number: usize, is_start: bool, moment: f64) {
        let Some(part) = self.parts.get(number).copied() else {
            return;
        };
        let (mut from, mut to) = self.source_of(part.start);
        let before = number.checked_sub(1).map(|i| self.parts[i].end);
        if let Some(before) = before.filter(|end| *end <= part.start) {
            from = from.max(before);
        }
        let after = self.parts.get(number + 1).map(|next| next.start);
        if let Some(after) = after.filter(|start| *start >= part.end) {
            to = to.min(after);
        }
        let shortest = SHORTEST * part.speed;
        let part = &mut self.parts[number];
        if is_start {
            part.start = moment.min(part.end - shortest).max(from);
        } else {
            part.end = moment.max(part.start + shortest).min(to);
        }
    }

    /// Makes a clip this long by playing it faster or slower.
    pub fn stretch(&mut self, number: usize, length: f64) {
        if let Some(part) = self.parts.get_mut(number) {
            let speed = (part.end - part.start) / length.max(SHORTEST);
            // Steps of 0.05, which can be read.
            let speed = (speed * 20.0).round() / 20.0;
            part.speed = speed.clamp(*SPEEDS.start(), *SPEEDS.end());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cuts(parts: &[(f64, f64)]) -> Cuts {
        let parts = parts.iter().map(|(start, end)| Part::new(*start, *end));
        Cuts::new(&parts.collect::<Vec<_>>(), &[20.0])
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
    fn clips_can_be_split_removed_and_trimmed() {
        let mut cuts = cuts(&[]);
        assert_eq!(ranges(&cuts), [(0.0, 20.0)]);
        assert!(cuts.is_plain() && !cuts.remove(0));
        assert!(cuts.split(5.0) && cuts.split(12.0));
        assert_eq!(ranges(&cuts), [(0.0, 5.0), (5.0, 12.0), (12.0, 20.0)]);
        assert!(cuts.is_plain(), "a split alone changes nothing");
        assert!(!cuts.split(5.05), "too short");
        assert!(cuts.remove(1));
        assert_eq!(ranges(&cuts), [(0.0, 5.0), (12.0, 20.0)]);
        assert!(!cuts.is_plain() && cuts.joined() == cuts);
        // A trimmed clip can come back, up to its neighbor.
        cuts.trim(0, false, 99.0);
        assert_eq!(ranges(&cuts)[0], (0.0, 12.0));
        cuts.trim(1, true, 19.99);
        assert_eq!(ranges(&cuts)[1], (19.9, 20.0));
        cuts.trim(0, true, -3.0);
        assert_eq!(ranges(&cuts)[0].0, 0.0);
    }

    #[test]
    fn faster_clips_take_less_time() {
        let mut cuts = cuts(&[(0.0, 4.0), (4.0, 12.0), (12.0, 20.0)]);
        cuts.stretch(1, 2.0);
        assert_eq!(cuts.parts()[1].speed, 4.0);
        assert_eq!(cuts.length(), 14.0);
        assert_eq!(cuts.at(5.0), (1, 8.0));
        assert_eq!(cuts.to_video(8.0), 5.0);
        assert_eq!(cuts.to_video(12.0), 6.0);
        // Seen without a break, though its clips have different speeds.
        assert_eq!(cuts.pieces(2.0, 14.0), [(2.0, 8.0)]);
        assert_eq!(cuts.joined(), cuts);
        cuts.trim(1, false, 4.0);
        assert!(cuts.parts()[1].length() >= SHORTEST - 1e-9);
        cuts.stretch(0, 0.0);
        assert_eq!(cuts.parts()[0].speed, 16.0);
    }

    #[test]
    fn clips_can_be_moved_and_repeated() {
        let mut cuts = cuts(&[(0.0, 5.0), (5.0, 8.0), (8.0, 20.0)]);
        assert_eq!(cuts.shift(2, 0), 0);
        assert_eq!(ranges(&cuts), [(8.0, 20.0), (0.0, 5.0), (5.0, 8.0)]);
        assert_eq!(cuts.to_video(1.0), 13.0);
        assert_eq!(cuts.shift(0, 3), 2);
        assert_eq!(ranges(&cuts), [(0.0, 5.0), (5.0, 8.0), (8.0, 20.0)]);
        cuts.duplicate(1);
        assert_eq!(cuts.pieces(6.0, 7.0), [(6.0, 7.0), (9.0, 10.0)]);
        // One that is out of order can grow over its neighbors, but not out of its video.
        cuts.trim(2, false, 99.0);
        assert_eq!(
            ranges(&cuts)[2],
            (5.0, 8.0),
            "up to where the next one starts"
        );
        cuts.shift(2, 0);
        cuts.trim(0, false, 99.0);
        assert_eq!(ranges(&cuts)[0], (5.0, 20.0));
    }

    #[test]
    fn other_videos_can_be_added() {
        let mut cuts = Cuts::new(&[], &[20.0, 6.0]);
        assert!(cuts.is_plain());
        assert_eq!(cuts.insert(1, 5.0), 1);
        assert_eq!(ranges(&cuts), [(0.0, 5.0), (20.0, 26.0), (5.0, 20.0)]);
        assert_eq!(cuts.at(7.0), (1, 22.0));
        // It cannot be trimmed into the video before it on the reel.
        cuts.trim(1, true, 3.0);
        assert_eq!(ranges(&cuts)[1], (20.0, 26.0));
        assert_eq!(cuts.insert(1, 99.0), 3);
        assert_eq!(cuts.insert(1, 0.0), 0);
        // The two are next to each other on the reel, but not one video.
        let two = Cuts::new(&[Part::new(0.0, 20.0), Part::new(20.0, 26.0)], &[20.0, 6.0]);
        assert_eq!(two.joined().parts().len(), 2);
    }

    #[test]
    fn damaged_clips_are_repaired() {
        assert_eq!(ranges(&cuts(&[(3.0, 1.0), (4.0, 99.0)])), [(4.0, 20.0)]);
        let odd = Part {
            speed: 0.0,
            volume: -1.0,
            ..Part::new(0.0, 2.0)
        };
        let part = Cuts::new(&[odd], &[20.0]).parts()[0];
        assert_eq!((part.speed, part.volume), (0.25, 0.0));
    }
}
