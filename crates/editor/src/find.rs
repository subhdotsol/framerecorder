//! Finds private data in a video, and follows it while it scrolls or moves, so that masks can
//! hide it in every picture.
//!
//! macOS reads the text and finds the faces, but too slowly to look at every picture. So the video
//! is read twice: first to find things now and then, and then to look for their pixels in every
//! picture.

mod looks;
mod patterns;
mod stretches;
mod vision;

use std::num::NonZero;
use std::path::Path;
use std::thread::available_parallelism;

use media::Reason;
use objc2::rc::autoreleasepool;
use objc2_core_video::*;
use serde::{Deserialize, Serialize};

use crate::export::{Frames, Stored};
use looks::{Area, Look, Luma, Place, Small};
use stretches::{Sight, Stretches};
use vision::{Part, Vision};

/// Where something is from a moment on: left, top, width and height in the whole upright picture,
/// from 0 to 1, with the origin at the top left. The time is in seconds in the video file.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub time: f64,
    pub area: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Email,
    Phone,
    Card,
    Key,
    Face,
    /// One of the words that were asked for, or whatever is followed.
    Word,
}

/// What to look for.
#[derive(Clone, Debug, Default)]
pub struct Wanted {
    pub emails: bool,
    pub phones: bool,
    pub cards: bool,
    pub keys: bool,
    pub faces: bool,
    /// Any text with one of these in it, whatever the case.
    pub words: Vec<String>,
}

impl Wanted {
    fn has_text(&self) -> bool {
        let has_kind = self.emails || self.phones || self.cards || self.keys;
        has_kind || !self.words.is_empty()
    }
}

/// One stretch of time in which something can be seen without a break.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub kind: Kind,
    pub start: f64,
    pub end: f64,
    /// In order of time. See `area_at`.
    pub track: Vec<Seen>,
}

impl Found {
    /// The same in a video that starts so many seconds later.
    pub fn later(mut self, seconds: f64) -> Self {
        self.start += seconds;
        self.end += seconds;
        for seen in &mut self.track {
            seen.time += seconds;
        }
        self
    }
}

/// What has to be hidden at `time`: between two entries of a track, everything around both,
/// because it may already be at the next place. The first and the last one stay.
pub fn area_at(track: &[Seen], time: f64) -> Option<[f32; 4]> {
    let next = track.partition_point(|seen| seen.time <= time);
    let Some(last) = next.checked_sub(1).map(|last| track[last]) else {
        return track.first().map(|first| first.area);
    };
    let Some(next) = track.get(next).filter(|_| last.time < time) else {
        return Some(last.area);
    };
    Some(around(last.area, next.area))
}

/// The smallest rectangle around both.
pub(crate) fn around(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (left, top) = (a[0].min(b[0]), a[1].min(b[1]));
    let (right, bottom) = (
        (a[0] + a[2]).max(b[0] + b[2]),
        (a[1] + a[3]).max(b[1] + b[3]),
    );
    [left, top, right - left, bottom - top]
}

/// Seconds between two times of reading the text, while something changes.
const READ_EVERY: f64 = 0.5;
/// The same while most of the picture changes, because text may pass by quickly.
const READ_QUICKLY: f64 = 0.3;
/// Seconds. If nothing changes for this long, the text is read right away.
const SETTLED: f64 = 0.15;
/// So many pictures whose text was read are remembered, for things that blink.
const KNOWN: usize = 3;
/// Seconds between two times of looking for faces. A little less than six pictures.
const FACES_EVERY: f64 = 0.095;
/// How much larger the area around a face is made.
const FACE_MARGIN: f64 = 0.25;
/// Seconds without changes after which reading the video a second time skips some of it.
const SKIPPED: f64 = 1.0;
/// Seconds. Before something is seen at a new place, it was at its old place until then.
const JUMP: f64 = 0.05;
/// The part of the work that is done after looking for things.
const FOUND: f32 = 0.6;

/// A video that is read picture by picture.
struct Film<'a> {
    path: &'a Path,
    turns: u8,
    /// Width and height of the upright picture.
    size: (usize, usize),
    length: f64,
}

impl<'a> Film<'a> {
    fn open(path: &'a Path) -> Result<Self, Reason> {
        let stored = Stored::of(path)?;
        let (width, height) = stored.upright();
        let length = media::video_length(path).ok_or("the video cannot be played")?;
        Ok(Self {
            path,
            turns: stored.turns,
            size: (width as usize, height as usize),
            length: length.as_secs_f64(),
        })
    }

    fn whole(&self) -> Area {
        Area {
            left: 0,
            top: 0,
            right: self.size.0 as i32,
            bottom: self.size.1 as i32,
        }
    }

    /// Hands over each picture of a range, with the time from which and until which it is shown.
    /// Stops when `look` says so, and then returns false.
    fn play(
        &self,
        range: (f64, f64),
        mut look: impl FnMut(f64, f64, &CVPixelBuffer) -> Result<bool, Reason>,
    ) -> Result<bool, Reason> {
        let mut frames = Frames::open(self.path, range)?;
        loop {
            // Without the pool, every picture would stay in memory until the end.
            let goes_on = autoreleasepool(|_| {
                let Some((time, picture)) = frames.next.take() else {
                    return Ok(None);
                };
                frames.next = frames.read();
                let until = frames.next.as_ref().map_or(range.1, |(time, _)| *time);
                look(time, until, &picture).map(Some)
            })?;
            if let Some(false) | None = goes_on {
                return Ok(goes_on.is_none());
            }
        }
    }

    /// Lets `work` use the brightness of an upright picture. `spare` is reused for turning it.
    fn with_luma<T>(
        &self,
        picture: &CVPixelBuffer,
        spare: &mut Vec<u8>,
        work: impl FnOnce(&Luma) -> T,
    ) -> Result<T, Reason> {
        let is_read_only = CVPixelBufferLockFlags::ReadOnly;
        // SAFETY: the memory is only read while it is locked. The first plane has the brightness.
        unsafe {
            if CVPixelBufferLockBaseAddress(picture, is_read_only) != kCVReturnSuccess {
                return Err("a picture cannot be read".into());
            }
            let (width, height) = (
                CVPixelBufferGetWidthOfPlane(picture, 0),
                CVPixelBufferGetHeightOfPlane(picture, 0),
            );
            let row = CVPixelBufferGetBytesPerRowOfPlane(picture, 0);
            let bytes = CVPixelBufferGetBaseAddressOfPlane(picture, 0).cast::<u8>();
            let bytes = std::slice::from_raw_parts(bytes.cast_const(), row * height);
            let luma = Luma {
                bytes,
                row,
                width,
                height,
            };
            let result = if self.turns == 0 {
                work(&luma)
            } else {
                work(&luma.turned(self.turns, spare))
            };
            CVPixelBufferUnlockBaseAddress(picture, is_read_only);
            Ok(result)
        }
    }
}

/// A piece of text that was read, or whatever is followed.
struct Thing {
    kind: Kind,
    look: Look,
    /// The mask is this much larger on each side, so that no edge of a letter can be seen.
    margin: i32,
    /// Where it can be seen in the picture before.
    places: Vec<Place>,
}

impl Thing {
    /// Adds a place if it is not known yet, and says whether it is new.
    fn add(&mut self, place: Place) -> bool {
        let is_new = |old: &Place| old.area.overlap(&place.area) <= 0.5;
        let is_new = self.places.iter().all(is_new);
        if is_new {
            self.places.push(place);
        }
        is_new
    }
}

/// A thing that was read at a time and a place, even if its pixels are not found there.
struct Sure {
    time: f64,
    thing: usize,
    area: Area,
}

/// Looks for private data in all of `video`. `progress` gets a number from 0 to 1, and says
/// whether to go on. If it does not, nothing is returned.
pub fn find(
    video: &Path,
    wanted: &Wanted,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Option<Vec<Found>>, Reason> {
    let film = Film::open(video)?;
    if !wanted.has_text() && !wanted.faces {
        return Ok(Some(Vec::new()));
    }
    let mut search = Search::new(&film, wanted)?;
    let length = film.length;
    let is_done = film.play((0.0, length), |time, until, picture| {
        if !progress((time / length) as f32 * FOUND) {
            return Ok(false);
        }
        search.look(time, until, picture)?;
        Ok(true)
    })?;
    if !is_done {
        return Ok(None);
    }
    let Search {
        mut things,
        sure,
        faces,
        moving,
        ..
    } = search;
    let mut found = faces.finish();
    if !things.is_empty() {
        let mut stretches = Stretches::new(film.size, (0.0, length));
        let is_done = track(
            &film,
            &moving,
            &mut things,
            sure,
            |time| progress(FOUND + (time / length) as f32 * (1.0 - FOUND)),
            |time, before, things| {
                stretches.see(time, before, sights(things));
            },
        )?;
        if !is_done {
            return Ok(None);
        }
        found.append(&mut stretches.finish());
        found.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
    progress(1.0);
    Ok(Some(found))
}

/// Everything that can be seen, with the space that is hidden around it.
fn sights(things: &[Thing]) -> Vec<Sight> {
    let sights = things.iter().enumerate().flat_map(|(number, thing)| {
        thing.places.iter().map(move |place| Sight {
            kind: thing.kind,
            area: place.area.grown(thing.margin),
            rest: place.rest,
            is_other: place.is_other,
            looks: vec![number],
        })
    });
    sights.collect()
}

/// Follows what is in `area` at the time `at`, forwards and backwards within `range`.
pub fn follow(
    video: &Path,
    at: f64,
    area: [f32; 4],
    range: (f64, f64),
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Option<Vec<Found>>, Reason> {
    let film = Film::open(video)?;
    let range = (range.0.max(0.0), range.1.min(film.length));
    let (width, height) = (film.size.0 as f32, film.size.1 as f32);
    let [left, top, across, down] = area;
    let pixels = Area {
        left: (left * width).floor() as i32,
        top: (top * height).floor() as i32,
        right: ((left + across) * width).ceil() as i32,
        bottom: ((top + down) * height).ceil() as i32,
    };
    let pixels = pixels.shared(&film.whole());

    let mut frames = Frames::open(video, ((at - 1.0).max(0.0), film.length))?;
    let picture = frames.at(at).ok_or("the recording has no pictures")?;
    let look = film.with_luma(picture, &mut Vec::new(), |luma| {
        let mut small = Small::new(luma.width, luma.height);
        small.draw(luma);
        small.find_edges();
        Look::new(luma, &small, &pixels, false)
    })?;
    drop(frames);
    let mut things = [Thing {
        kind: Kind::Word,
        look: look.ok_or("there is nothing in this area that can be followed")?,
        margin: 0,
        places: Vec::new(),
    }];

    let mut stretches = Stretches::new(film.size, range);
    let is_done = track(
        &film,
        &[range],
        &mut things,
        Vec::new(),
        |time| progress(((time - range.0) / (range.1 - range.0)) as f32),
        |time, before, things| {
            let height = things[0].look.height();
            let mut sights = sights(things);
            for sight in &mut sights {
                // Many texts have the same start or end, but only one is followed.
                sight.is_other |= sight.rest > height;
            }
            stretches.see(time, before, sights);
        },
    )?;
    if !is_done {
        return Ok(None);
    }
    progress(1.0);
    Ok(Some(chosen(stretches.finish(), at, area)))
}

/// The stretches of one thing, if others look the same. It is in `area` at the time `at`. After it is
/// gone, it is the next one that comes, or the closest one if there are several at once.
fn chosen(mut found: Vec<Found>, at: f64, area: [f32; 4]) -> Vec<Found> {
    /// Seconds. More than twice what is added to both ends of a stretch.
    const SHARED: f64 = 0.5;
    /// Seconds. Less than between two pictures.
    const AT_ONCE: f64 = 0.004;
    let distance = |a: [f32; 4], b: [f32; 4]| {
        let middle = |area: [f32; 4]| (area[0] + area[2] / 2.0, area[1] + area[3] / 2.0);
        let ((a, b), (c, d)) = (middle(a), middle(b));
        (a - c).abs() + (b - d).abs()
    };
    let closest = |all: &mut dyn Iterator<Item = (usize, [f32; 4])>, to: [f32; 4]| {
        all.min_by(|a, b| distance(a.1, to).total_cmp(&distance(b.1, to)))
            .map(|(number, _)| number)
    };
    let mut at_that_time = found.iter().enumerate().filter_map(|(number, one)| {
        let is_seen = one.start <= at && at <= one.end;
        is_seen
            .then(|| area_at(&one.track, at))
            .flatten()
            .map(|area| (number, area))
    });
    let Some(first) = closest(&mut at_that_time, area) else {
        return Vec::new();
    };
    let mut chosen = vec![found.swap_remove(first)];
    loop {
        let last = &chosen[chosen.len() - 1];
        let later = found
            .iter()
            .map(|one| one.start)
            .filter(|start| *start > last.end - SHARED);
        let soonest = later.fold(f64::MAX, f64::min);
        let mut next = found.iter().enumerate().filter_map(|(number, one)| {
            let is_next = one.start > last.end - SHARED && one.start < soonest + AT_ONCE;
            is_next.then(|| (number, one.track[0].area))
        });
        let place = last.track[last.track.len() - 1].area;
        let Some(next) = closest(&mut next, place) else {
            break;
        };
        chosen.push(found.swap_remove(next));
    }
    loop {
        let last = &chosen[0];
        let earlier = found
            .iter()
            .map(|one| one.end)
            .filter(|end| *end < last.start + SHARED);
        let soonest = earlier.fold(f64::MIN, f64::max);
        let mut next = found.iter().enumerate().filter_map(|(number, one)| {
            let is_next = one.end < last.start + SHARED && one.end > soonest - AT_ONCE;
            is_next.then(|| (number, one.track[one.track.len() - 1].area))
        });
        let place = last.track[0].area;
        let Some(next) = closest(&mut next, place) else {
            break;
        };
        chosen.insert(0, found.swap_remove(next));
    }
    chosen
}

/// Looks for the pixels of all things in every picture that is not the same as the one before,
/// and calls `see` with its time and a time at which everything was still at its old place. What
/// is `sure` must be in order of time. Returns false if `progress` says to stop.
fn track(
    film: &Film,
    ranges: &[(f64, f64)],
    things: &mut [Thing],
    sure: Vec<Sure>,
    mut progress: impl FnMut(f64) -> bool,
    mut see: impl FnMut(f64, f64, &mut [Thing]),
) -> Result<bool, Reason> {
    let mut small = Small::new(film.size.0, film.size.1);
    // What the places were found in.
    let mut known: Option<Small> = None;
    let mut spare = Vec::new();
    let mut last = 0.0;
    let mut sure = sure.into_iter().peekable();
    for range in ranges {
        let is_done = film.play(*range, |time, _, picture| {
            if !progress(time) {
                return Ok(false);
            }
            film.with_luma(picture, &mut spare, |luma| {
                small.draw(luma);
                let changed = match &mut known {
                    Some(known) => small
                        .changed(known)
                        .inspect(|area| known.take(&small, area)),
                    None => {
                        known = Some(small.clone());
                        Some(film.whole())
                    }
                };
                let mut is_new = changed.is_some();
                if let Some(changed) = changed {
                    small.find_edges();
                    find_places(things, luma, &small, &changed);
                }
                while let Some(sure) = sure.next_if(|sure| sure.time <= time) {
                    is_new |= things[sure.thing].add(Place {
                        area: sure.area,
                        rest: 0,
                        is_other: false,
                    });
                }
                if is_new {
                    see(time, f64::max(last, time - JUMP), things);
                }
            })?;
            last = time;
            Ok(true)
        })?;
        if !is_done {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Updates where things are in a picture of which only one area has changed.
fn find_places(things: &mut [Thing], luma: &Luma, small: &Small, changed: &Area) {
    let update = |thing: &mut Thing| {
        thing
            .places
            .retain(|place| place.area.shared(changed).is_empty());
        for place in thing.look.places(luma, small, changed) {
            thing.add(place);
        }
    };
    // Starting a thread takes about as long as looking for one or two things.
    const LEAST: usize = 3;
    let threads = available_parallelism().map_or(1, NonZero::get);
    let share = things.len().div_ceil(threads).max(LEAST);
    std::thread::scope(|scope| {
        let mut shares = things.chunks_mut(share);
        let ours = shares.next();
        for share in shares {
            scope.spawn(move || share.iter_mut().for_each(update));
        }
        ours.into_iter().flatten().for_each(update);
    });
}

/// The first time through the video.
struct Search<'a> {
    film: &'a Film<'a>,
    vision: Vision,
    wanted: &'a Wanted,
    is_english: bool,
    small: Small,
    /// The last picture that was not the same as the one before, and since when it is shown.
    last: Option<(f64, Small)>,
    /// Pictures whose text is known, with the last one at the end.
    known: Vec<Small>,
    /// Whether there is something new since the text was read.
    is_unread: bool,
    read_at: f64,
    /// The last moment at which the known faces were still at their places, if something has
    /// changed since.
    faces_until: Option<f64>,
    faces_at: f64,
    before: f64,
    spare: Vec<u8>,
    things: Vec<Thing>,
    sure: Vec<Sure>,
    faces: Stretches,
    /// The ranges of the video in which something changes.
    moving: Vec<(f64, f64)>,
}

impl<'a> Search<'a> {
    fn new(film: &'a Film, wanted: &'a Wanted) -> Result<Self, Reason> {
        Ok(Self {
            film,
            vision: Vision::load(film.turns)?,
            wanted,
            is_english: wanted.words.iter().all(|word| word.is_ascii()),
            small: Small::new(film.size.0, film.size.1),
            last: None,
            known: Vec::new(),
            is_unread: false,
            read_at: f64::MIN,
            faces_until: None,
            faces_at: f64::MIN,
            before: 0.0,
            spare: Vec::new(),
            things: Vec::new(),
            sure: Vec::new(),
            faces: Stretches::new(film.size, (0.0, film.length)),
            moving: Vec::new(),
        })
    }

    fn look(&mut self, time: f64, until: f64, picture: &CVPixelBuffer) -> Result<(), Reason> {
        let mut spare = std::mem::take(&mut self.spare);
        let result = self.film.with_luma(picture, &mut spare, |luma| {
            self.small.draw(luma);
            self.notice(time, until);
            // The last picture, or one that is shown for a while.
            let is_long = until - time >= FACES_EVERY || until >= self.film.length;
            let is_time = is_long || time - self.faces_at >= FACES_EVERY;
            if self.faces_until.is_some() && is_time {
                self.find_faces(time, picture)?;
            }
            if self.is_unread && self.is_time_to_read(time, until) {
                self.read(time, picture, luma)?;
                // The second time, this picture is needed as well.
                self.moving.last_mut().unwrap().1 = until;
            }
            Ok(())
        });
        self.spare = spare;
        self.before = time;
        result?
    }

    /// Remembers whether the picture has changed, and what has to be looked at because of that.
    fn notice(&mut self, time: f64, until: f64) {
        let is_same = |(_, last): &(f64, Small)| self.small.is_like(last);
        if self.last.as_ref().is_some_and(is_same) {
            return;
        }
        match &mut self.last {
            Some((since, last)) => {
                *since = time;
                last.clone_from(&self.small);
            }
            None => self.last = Some((time, self.small.clone())),
        }
        match self.moving.last_mut() {
            Some((_, end)) if time - *end < SKIPPED => *end = until,
            _ => self.moving.push((time, until)),
        }
        if self.wanted.faces {
            self.faces_until.get_or_insert(self.before);
        }
        let is_known = |known: &Small| self.small.is_like(known);
        self.is_unread = self.wanted.has_text() && !self.known.iter().any(is_known);
    }

    fn is_time_to_read(&self, time: f64, until: f64) -> bool {
        let since = self.last.as_ref().map_or(time, |(since, _)| *since);
        let Some(known) = self.known.last() else {
            return true;
        };
        let passed = time - self.read_at;
        until - since >= SETTLED
            || until >= self.film.length
            || passed >= READ_EVERY
            || passed >= READ_QUICKLY && {
                let changed = self.small.changed(known);
                changed.is_some_and(|area| area.size() * 2 > self.film.whole().size())
            }
    }

    fn find_faces(&mut self, time: f64, picture: &CVPixelBuffer) -> Result<(), Reason> {
        let sights = self.vision.faces(picture)?.into_iter().map(|part| {
            let area = self.pixels(&part);
            let margin = |side: i32| (f64::from(side) * FACE_MARGIN / 2.0).ceil() as i32;
            let (across, down) = (margin(area.width()), margin(area.height()));
            Sight {
                kind: Kind::Face,
                area: Area {
                    left: area.left - across,
                    top: area.top - down,
                    right: area.right + across,
                    bottom: area.bottom + down,
                },
                rest: 0,
                is_other: false,
                looks: Vec::new(),
            }
        });
        let sights = sights.collect();
        let before = self.faces_until.take().unwrap_or(time);
        self.faces.see(time, before, sights);
        self.faces_at = time;
        Ok(())
    }

    fn pixels(&self, [left, top, right, bottom]: &Part) -> Area {
        let (width, height) = (self.film.size.0 as f64, self.film.size.1 as f64);
        Area {
            left: (left * width).floor() as i32,
            top: (top * height).floor() as i32,
            right: (right * width).ceil() as i32,
            bottom: (bottom * height).ceil() as i32,
        }
    }

    /// Reads the text where it is new.
    fn read(&mut self, time: f64, picture: &CVPixelBuffer, luma: &Luma) -> Result<(), Reason> {
        self.small.find_edges();
        for region in regions(self.film.size, &self.unread()) {
            let search = |text: &str| patterns::matches(text, self.wanted);
            let texts = self
                .vision
                .texts(picture, &region, self.is_english, search)?;
            for (kind, part) in texts {
                let area = self.pixels(&part).shared(&self.film.whole());
                self.remember(time, kind, area, luma);
            }
        }
        if self.known.len() == KNOWN {
            self.known.remove(0);
        }
        self.known.push(self.small.clone());
        self.read_at = time;
        self.is_unread = false;
        Ok(())
    }

    /// The heights between which the text has changed, with enough space for lines that are only
    /// partly new.
    fn unread(&self) -> Vec<(i32, i32)> {
        let height = self.film.size.1 as i32;
        let Some(known) = self.known.last() else {
            return vec![(0, height)];
        };
        let space = height / 20;
        let mut bands: Vec<(i32, i32)> = Vec::new();
        for area in self.small.changes(known) {
            let (top, bottom) = ((area.top - space).max(0), (area.bottom + space).min(height));
            match bands.last_mut() {
                Some((_, end)) if *end >= top => *end = bottom,
                _ => bands.push((top, bottom)),
            }
        }
        let all: i32 = bands.iter().map(|(top, bottom)| bottom - top).sum();
        if bands.len() > 3 || all * 2 > height {
            return vec![(0, height)];
        }
        bands
    }

    fn remember(&mut self, time: f64, kind: Kind, area: Area, luma: &Luma) {
        // The same text at another place, or read again a little differently.
        let is_known = self.things.iter().any(|thing| {
            let covers = |place: &Place| {
                let shared = place.area.grown(thing.margin).shared(&area);
                // Another text may have the same start or end.
                let is_half = place.rest > thing.look.height();
                !place.is_other && !is_half && shared == area
            };
            let look = &thing.look;
            thing.kind == kind && look.places(luma, &self.small, &area).iter().any(covers)
        });
        if is_known {
            return;
        }
        // Without any edges, there would have been no text.
        let Some(look) = Look::new(luma, &self.small, &area, true) else {
            return;
        };
        let thing = self.things.len();
        self.things.push(Thing {
            kind,
            look,
            margin: area.height() / 10 + 2,
            places: Vec::new(),
        });
        self.sure.push(Sure { time, thing, area });
    }
}

/// Cuts bands of a picture into parts that macOS reads without making them smaller. They overlap, so
/// that most texts are whole in one of them.
fn regions((width, height): (usize, usize), bands: &[(i32, i32)]) -> Vec<Part> {
    /// Pixels. Small letters are lost in larger pictures.
    const LARGEST: f64 = 2600.0;
    const OVERLAP: f64 = 0.1;
    let (width, height) = (width as f64, height as f64);
    let pieces = |from: f64, to: f64, size: f64| {
        let count = ((to - from) * size / LARGEST).ceil();
        let side = (to - from) / count;
        let more = if count > 1.0 { side * OVERLAP } else { 0.0 };
        (0..count as i32).map(move |number| {
            let start = from + side * f64::from(number);
            ((start - more).max(from), (start + side + more).min(to))
        })
    };
    let bands = bands.iter().flat_map(|(top, bottom)| {
        pieces(
            f64::from(*top) / height,
            f64::from(*bottom) / height,
            height,
        )
    });
    bands
        .flat_map(|(top, bottom)| {
            pieces(0.0, 1.0, width).map(move |(left, right)| [left, top, right, bottom])
        })
        .collect()
}

impl Luma<'_> {
    /// The same picture after some quarter turns to the right.
    fn turned<'a>(&self, turns: u8, into: &'a mut Vec<u8>) -> Luma<'a> {
        let (width, height) = if turns.is_multiple_of(2) {
            (self.width, self.height)
        } else {
            (self.height, self.width)
        };
        into.resize(width * height, 0);
        // In squares, because reading down a column of the whole picture is slow.
        const SQUARE: usize = 32;
        for top in (0..height).step_by(SQUARE) {
            for left in (0..width).step_by(SQUARE) {
                for y in top..(top + SQUARE).min(height) {
                    for x in left..(left + SQUARE).min(width) {
                        let (from_x, from_y) = match turns {
                            1 => (y, self.height - 1 - x),
                            2 => (self.width - 1 - x, self.height - 1 - y),
                            _ => (self.width - 1 - y, x),
                        };
                        into[y * width + x] = self.bytes[from_y * self.row + from_x];
                    }
                }
            }
        }
        Luma {
            bytes: into,
            row: width,
            width,
            height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_with_one_of_two_that_look_the_same() {
        let one = |start, end, top| Found {
            kind: Kind::Word,
            start,
            end,
            track: vec![Seen {
                time: start,
                area: [0.0, top, 0.25, 0.125],
            }],
        };
        let all = vec![
            one(0.0, 9.0, 0.25),
            one(0.0, 2.0, 0.5),
            one(4.0, 6.0, 0.5),
            // Both come back at once.
            one(8.0, 9.0, 0.0),
            one(8.0, 9.0, 0.75),
        ];
        let found = chosen(all, 5.0, [0.0, 0.5, 0.25, 0.125]);
        let found: Vec<_> = found
            .iter()
            .map(|one| (one.start, one.track[0].area[1]))
            .collect();
        assert_eq!(found, [(0.0, 0.5), (4.0, 0.5), (8.0, 0.75)]);
    }

    #[test]
    fn hides_the_way_between_two_places() {
        let seen = |time, left, top| Seen {
            time,
            area: [left, top, 0.25, 0.125],
        };
        let track = [
            seen(1.0, 0.0, 0.0),
            seen(2.0, 0.5, 0.25),
            seen(3.0, 0.5, 0.25),
        ];
        assert_eq!(area_at(&track, 0.0), Some([0.0, 0.0, 0.25, 0.125]));
        assert_eq!(area_at(&track, 1.0), Some([0.0, 0.0, 0.25, 0.125]));
        assert_eq!(area_at(&track, 1.5), Some([0.0, 0.0, 0.75, 0.375]));
        assert_eq!(area_at(&track, 2.0), Some([0.5, 0.25, 0.25, 0.125]));
        assert_eq!(area_at(&track, 2.5), Some([0.5, 0.25, 0.25, 0.125]));
        assert_eq!(area_at(&track, 9.0), Some([0.5, 0.25, 0.25, 0.125]));
        assert_eq!(area_at(&[], 1.0), None);
    }

    #[test]
    fn cuts_only_large_pictures() {
        assert_eq!(regions((1920, 1200), &[(0, 1200)]), [[0.0, 0.0, 1.0, 1.0]]);
        let all = regions((3840, 2000), &[(0, 500), (1000, 2000)]);
        assert_eq!(all.len(), 4);
        assert!((all[0][2] - 0.55).abs() < 1e-9 && (all[1][0] - 0.45).abs() < 1e-9);
        assert_eq!((all[3][1], all[3][3]), (0.5, 1.0));
    }

    #[test]
    fn turns_pictures_upright() {
        // Stored as `1 2 3` above `4 5 6`, with one byte after each row that is not used.
        let bytes = [1, 2, 3, 0, 4, 5, 6, 0];
        let stored = Luma {
            bytes: &bytes,
            row: 4,
            width: 3,
            height: 2,
        };
        let mut spare = Vec::new();
        let mut turned = |turns| stored.turned(turns, &mut spare).bytes.to_vec();
        assert_eq!(turned(1), [4, 1, 5, 2, 6, 3]);
        assert_eq!(turned(2), [6, 5, 4, 3, 2, 1]);
        assert_eq!(turned(3), [3, 6, 2, 5, 1, 4]);
    }
}
