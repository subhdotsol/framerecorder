//! Joins what is seen in single pictures to stretches of time.

use std::collections::HashMap;

use super::looks::Area;
use super::{Found, Kind, Seen, area_at};

/// Seconds. A shorter time in which something cannot be found is bridged.
const LONGEST_GAP: f64 = 1.0;
/// Seconds before and after. A mask that is too long does less harm than one that is too short.
const EXTRA: f64 = 0.12;
/// Seconds. What has moved just before is still moving.
const STILL: f64 = 0.3;
/// Seconds. If only a piece of something can be seen, a smaller piece may be there for this long
/// before and after.
const LONGEST_PIECE: f64 = 3.0;

/// From one picture to the next, nothing moves further than this part of the picture.
const FAR: i32 = 8;

/// Something that can be seen in a picture.
#[derive(Clone, Debug)]
pub struct Sight {
    pub kind: Kind,
    pub area: Area,
    /// Zero if all of it can be seen, or else the height or width of what can.
    pub rest: i32,
    /// Whether it may be something else that only looks similar. Then it counts only where the
    /// real one was just before.
    pub is_other: bool,
    /// The numbers of what it looks like. Faces have none.
    pub looks: Vec<usize>,
}

/// Makes one of all that are on top of each other. What may be something else stays as it is.
fn merged(sights: Vec<Sight>) -> Vec<Sight> {
    let mut merged: Vec<Sight> = Vec::with_capacity(sights.len());
    let (others, sure): (Vec<_>, Vec<_>) = sights.into_iter().partition(|sight| sight.is_other);
    for mut sight in sure {
        // It may connect some that did not touch before.
        while let Some(place) = merged
            .iter()
            .position(|other| other.area.overlap(&sight.area) > 0.5)
        {
            let other = merged.swap_remove(place);
            sight.kind = other.kind;
            sight.area = sight.area.around(&other.area);
            sight.rest = if sight.rest == 0 || other.rest == 0 {
                0
            } else {
                sight.rest.max(other.rest)
            };
            sight.looks.extend(other.looks);
        }
        merged.push(sight);
    }
    merged.extend(others);
    merged
}

/// How something moves from one picture to the next.
#[derive(Clone, Copy)]
struct Move {
    time: f64,
    x: i32,
    y: i32,
    /// Pixels per second.
    speed: f64,
}

/// All movements since something could be found the last time.
#[derive(Clone, Copy, Default)]
struct Way {
    x: i32,
    y: i32,
}

impl Way {
    fn add(&mut self, movement: &Move) {
        self.x += movement.x;
        self.y += movement.y;
    }

    /// Whether what could be seen of something is hidden after that.
    fn hides(&self, rest: i32) -> bool {
        self.x.abs().max(self.y.abs()) >= rest * 5 / 4
    }
}

struct Stretch {
    kind: Kind,
    looks: Vec<usize>,
    start: f64,
    end: f64,
    track: Vec<(f64, Area)>,
    area: Area,
    rest: i32,
    /// When it came to this place.
    since: f64,
    movement: Option<Move>,
    is_gone: bool,
    /// Set if a piece that is too small to be found may still be there, together with the seconds
    /// for which this has been so.
    piece: Option<(Way, f64)>,
}

impl Stretch {
    /// `flows` are how everything has moved until now.
    fn new(time: f64, before: f64, sight: Sight, flows: &[Move]) -> Self {
        let mut start = time - EXTRA;
        let mut track = Vec::new();
        if let Some(flow) = flows.last().filter(|flow| flow.time == time) {
            // A first piece of it may have been so small that it was not found.
            track.push((before, onwards(&sight.area, -flow.x, -flow.y)));
            let (rest, mut way) = piece(&sight.area, sight.rest, flow);
            for flow in flows.iter().rev().skip(1) {
                if way.hides(rest) || time - flow.time > LONGEST_PIECE {
                    break;
                }
                way.add(flow);
                start = flow.time - EXTRA;
            }
        }
        track.push((time, sight.area));
        Self {
            kind: sight.kind,
            looks: sight.looks,
            start,
            end: time,
            track,
            area: sight.area,
            rest: sight.rest,
            since: time,
            movement: None,
            is_gone: false,
            piece: None,
        }
    }

    fn add(&mut self, time: f64, area: Area) {
        if let [.., (_, before), (last, at_last)] = &mut self.track[..]
            && *before == area
            && *at_last == area
        {
            *last = time;
        } else if self.track.last().is_none_or(|(last, _)| *last < time) {
            self.track.push((time, area));
        }
    }

    /// `before` is a time at which it was still at its old place.
    fn see(&mut self, time: f64, before: f64, mut sight: Sight) {
        for look in sight.looks {
            if !self.looks.contains(&look) {
                self.looks.push(look);
            }
        }
        if self.is_gone {
            self.is_gone = false;
            self.movement = None;
            self.add(time, sight.area);
            self.since = time;
        } else if sight.area != self.area {
            // Its size may be another one because it was read differently, so the side that has
            // moved less counts.
            let least = |a: i32, b: i32| if a.abs() < b.abs() { a } else { b };
            let (now, last) = (&sight.area, &self.area);
            let x = least(now.left - last.left, now.right - last.right);
            let y = least(now.top - last.top, now.bottom - last.bottom);
            // Of what is partly hidden, only a shorter reading may be found.
            let is_smaller = now.width() < last.width() || now.height() < last.height();
            if sight.rest > 0 && is_smaller {
                sight.area = now.around(&last.moved(x, y));
            }
            let passed = time - self.since;
            let speed = f64::from(x.abs().max(y.abs())) / passed;
            if self.track.len() == 1 && passed < STILL {
                // It was already moving when it came, so it was somewhere else before.
                let (first, area) = self.track[0];
                self.start -= hidden_time(self.rest, speed);
                self.track
                    .insert(0, (first - passed, onwards(&area, -x, -y)));
            }
            self.add(before, self.area);
            self.add(time, sight.area);
            self.movement = Some(Move { time, x, y, speed });
            self.since = time;
        }
        self.area = sight.area;
        self.rest = sight.rest;
    }

    /// `flow` is how everything else has just moved.
    fn lose(&mut self, time: f64, before: f64, flow: Option<&Move>) {
        self.add(before, self.area);
        self.is_gone = true;
        let last = self.movement.filter(|last| time - last.time < STILL);
        // A last piece of it may be so small that it was not found.
        let next = [last.as_ref(), flow].into_iter().flatten();
        let area = next.fold(self.area, |area, movement| {
            area.around(&onwards(&self.area, movement.x, movement.y))
        });
        if area != self.area {
            self.add(time, area);
        }
        self.end = time + EXTRA;
        if let Some(last) = last {
            self.end += hidden_time(self.rest, last.speed);
        }
        self.piece = flow.and_then(|flow| {
            let (rest, way) = piece(&self.area, self.rest, flow);
            self.rest = rest;
            (!way.hides(rest)).then_some((way, 0.0))
        });
    }

    /// Waits until everything else has moved far enough to hide a last piece. `passed` is the
    /// time since something has changed.
    fn wait(&mut self, time: f64, passed: f64, flow: Option<&Move>) {
        let Some((way, waited)) = &mut self.piece else {
            return;
        };
        self.end = self.end.max(time + EXTRA);
        // Nothing can disappear while nothing changes.
        *waited += passed.min(EXTRA);
        flow.inspect(|flow| way.add(flow));
        if way.hides(self.rest) || *waited > LONGEST_PIECE {
            self.piece = None;
        }
    }

    /// How well it goes with a sight. Lower is better. `far` is how far it may have come alone,
    /// and `flow` is how everything else has just moved.
    fn match_with(&self, sight: &Sight, far: i32, flow: Option<&Move>) -> Option<(bool, i32)> {
        let is_same = sight.looks.iter().any(|look| self.looks.contains(look));
        // Then something similar is near by, and is not mistaken for it.
        let (x, y) = flow.map_or((0, 0), |flow| (flow.x, flow.y));
        let far = flow.map_or(far, |_| self.area.width().min(self.area.height()));
        let distance = self.area.moved(x, y).distance(&sight.area);
        (is_same && distance < far || self.area.overlap(&sight.area) > 0.3)
            .then_some((self.is_gone, distance))
    }
}

/// How much of something may still have been seen before it moved like this, and how far it has moved
/// since then.
fn piece(area: &Area, rest: i32, flow: &Move) -> (i32, Way) {
    let mut way = Way::default();
    if rest > 0 {
        way.add(flow);
        return (rest, way);
    }
    // All of it was there, and then less than half of it, or it would have been found.
    let is_across = flow.x.abs() > flow.y.abs();
    let size = if is_across {
        area.width()
    } else {
        area.height()
    };
    (size / 2, way)
}

/// How long it takes to hide the rest of something, even if it gets slower.
fn hidden_time(rest: i32, speed: f64) -> f64 {
    if rest > 0 {
        (f64::from(2 * rest) / speed.max(1.0)).min(LONGEST_GAP)
    } else {
        0.0
    }
}

/// The area and where it is next if it moves on, or gets a little faster.
fn onwards(area: &Area, x: i32, y: i32) -> Area {
    area.around(&area.moved(x * 5 / 4, y * 5 / 4))
}

/// Gets what is seen in one picture after the other.
pub struct Stretches {
    /// Of the picture in pixels.
    size: (usize, usize),
    /// Where the video starts and ends.
    range: (f64, f64),
    /// When something has changed the last time, and where all looks were then.
    last: f64,
    places: Vec<(usize, Area)>,
    /// How most things have moved, each time that they have.
    flows: Vec<Move>,
    open: Vec<Stretch>,
    found: Vec<Found>,
}

impl Stretches {
    pub fn new(size: (usize, usize), range: (f64, f64)) -> Self {
        Self {
            size,
            range,
            last: range.0,
            places: Vec::new(),
            flows: Vec::new(),
            open: Vec::new(),
            found: Vec::new(),
        }
    }

    /// Says what can be seen from `time` on. Until `before`, everything was where it was the last
    /// time, and in between, it may have been anywhere on its way.
    pub fn see(&mut self, time: f64, before: f64, sights: Vec<Sight>) {
        let is_over = |stretch: &Stretch| {
            stretch.is_gone && stretch.piece.is_none() && time - stretch.end > LONGEST_GAP
        };
        let (over, mut open): (Vec<_>, Vec<_>) = self.open.drain(..).partition(is_over);
        for stretch in over {
            self.close(stretch);
        }

        self.notice_flow(time, &sights);
        let flow = self.flows.last().filter(|flow| flow.time == time);
        let passed = time - self.last;
        self.last = time;
        let (others, sights): (Vec<_>, Vec<_>) =
            merged(sights).into_iter().partition(|sight| sight.is_other);
        // Further away, it is another one, or came back at another place. Distances are doubled.
        let far = self.size.0.max(self.size.1) as i32 / FAR * 2;
        let mut pairs: Vec<_> = open
            .iter()
            .enumerate()
            .flat_map(|(number, stretch)| {
                let sights = sights.iter().enumerate();
                sights.filter_map(move |(at, sight)| {
                    Some((stretch.match_with(sight, far, flow)?, number, at))
                })
            })
            .collect();
        pairs.sort_unstable();
        let mut sights: Vec<Option<Sight>> = sights.into_iter().map(Some).collect();
        let mut is_seen = vec![false; open.len()];
        for (_, number, at) in pairs {
            if !is_seen[number]
                && let Some(sight) = sights[at].take()
            {
                open[number].see(time, before, sight);
                is_seen[number] = true;
            }
        }
        for (stretch, is_seen) in open.iter_mut().zip(is_seen) {
            if is_seen {
                continue;
            }
            if stretch.is_gone {
                stretch.wait(time, passed, flow);
                continue;
            }
            let is_same = |other: &&Sight| {
                let is_near = stretch.area.overlap(&other.area) > 0.5;
                is_near && other.looks.iter().any(|look| stretch.looks.contains(look))
            };
            match others.iter().find(is_same) {
                Some(other) => stretch.see(time, before, other.clone()),
                None => stretch.lose(time, before, flow),
            }
        }
        open.extend(
            sights
                .into_iter()
                .flatten()
                .map(|sight| Stretch::new(time, before, sight, &self.flows)),
        );
        self.open = open;
    }

    /// Finds out how most things have moved. Most of the time, everything that moves scrolls
    /// together, and even what only looks similar does.
    fn notice_flow(&mut self, time: f64, sights: &[Sight]) {
        let places: Vec<(usize, Area)> = sights
            .iter()
            .flat_map(|sight| sight.looks.iter().map(|look| (*look, sight.area)))
            .collect();
        let mut votes: HashMap<(i32, i32), i32> = HashMap::new();
        for (look, area) in &places {
            for (_, last) in self.places.iter().filter(|(other, _)| other == look) {
                let way = (area.left - last.left, area.top - last.top);
                *votes.entry(way).or_default() += 1;
            }
        }
        self.places = places;
        let last = self.flows.last().filter(|flow| flow.time == self.last);
        let last = last.map_or((0, 0), |flow| (flow.x, flow.y));
        // If in doubt, it goes on like before.
        let best = votes.into_iter().max_by_key(|((x, y), count)| {
            let change = (x - last.0).abs() + (y - last.1).abs();
            (*count, -change, *x, *y)
        });
        if let Some(((x, y), _)) = best.filter(|(way, _)| *way != (0, 0)) {
            let speed = f64::from(x.abs().max(y.abs())) / (time - self.last);
            self.flows.push(Move { time, x, y, speed });
        }
    }

    fn close(&mut self, stretch: Stretch) {
        let (width, height) = (self.size.0 as f32, self.size.1 as f32);
        let part = |at: i32, size: f32| (at as f32 / size).clamp(0.0, 1.0);
        let track = stretch.track.iter().map(|(time, area)| {
            let (left, top) = (part(area.left, width), part(area.top, height));
            let (right, bottom) = (part(area.right, width), part(area.bottom, height));
            Seen {
                time: *time,
                area: [left, top, right - left, bottom - top],
            }
        });
        self.found.push(Found {
            kind: stretch.kind,
            start: stretch.start.max(self.range.0),
            end: stretch.end.min(self.range.1),
            track: track.collect(),
        });
    }

    /// All stretches in order of time.
    pub fn finish(mut self) -> Vec<Found> {
        for mut stretch in std::mem::take(&mut self.open) {
            if !stretch.is_gone {
                stretch.add(self.range.1, stretch.area);
            }
            if !stretch.is_gone || stretch.piece.is_some() {
                stretch.end = self.range.1;
            }
            self.close(stretch);
        }
        let mut found = self.found;
        let mut place = 0;
        while place < found.len() {
            let one = &found[place];
            let is_hidden = found
                .iter()
                .enumerate()
                .any(|(number, other)| number != place && covers(other, one));
            if is_hidden {
                found.swap_remove(place);
            } else {
                place += 1;
            }
        }
        found.sort_by(|a, b| a.start.total_cmp(&b.start));
        found
    }
}

/// Whether `other` is not needed, because all of it is inside of `one` all the time.
fn covers(one: &Found, other: &Found) -> bool {
    let is_inside = |seen: &Seen| {
        area_at(&one.track, seen.time).is_some_and(|area| {
            let [left, top, width, height] = area;
            let [x, y, across, down] = seen.area;
            const ROUNDING: f32 = 1e-5;
            left <= x + ROUNDING
                && top <= y + ROUNDING
                && left + width >= x + across - ROUNDING
                && top + height >= y + down - ROUNDING
        })
    };
    one.start <= other.start && one.end >= other.end && other.track.iter().all(is_inside)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (usize, usize) = (1000, 1000);

    fn sight(left: i32, top: i32, look: usize) -> Sight {
        Sight {
            kind: Kind::Email,
            area: Area {
                left,
                top,
                right: left + 100,
                bottom: top + 20,
            },
            rest: 0,
            is_other: false,
            looks: vec![look],
        }
    }

    /// Shows what `seen` says at 10 pictures per second.
    fn stretches(count: i32, seen: impl Fn(i32) -> Vec<Sight>) -> Vec<Found> {
        let mut stretches = Stretches::new(SIZE, (0.0, f64::from(count) / 10.0));
        for number in 0..count {
            let time = f64::from(number) / 10.0;
            stretches.see(time, (time - 0.05).max(0.0), seen(number));
        }
        stretches.finish()
    }

    #[test]
    fn keeps_little_of_what_stands_still() {
        let found = stretches(100, |_| vec![sight(50, 60, 0)]);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].start, found[0].end), (0.0, 10.0));
        assert_eq!(found[0].track.len(), 2);
        let [left, top, width, height] = found[0].track[0].area;
        assert_eq!((left, top, height), (0.05, 0.06, 0.02));
        assert!((width - 0.1).abs() < 1e-6);
    }

    #[test]
    fn starts_early_and_ends_late() {
        let is_seen = |number| (30..50).contains(&number);
        let found = stretches(100, |number| {
            is_seen(number)
                .then(|| sight(50, 60, 0))
                .into_iter()
                .collect()
        });
        assert_eq!(found.len(), 1);
        assert!((found[0].start - 2.88).abs() < 1e-6 && (found[0].end - 5.12).abs() < 1e-6);
    }

    #[test]
    fn bridges_only_short_gaps() {
        let gap = |length: i32| {
            stretches(100, |number| {
                let is_seen = !(30..30 + length).contains(&number);
                is_seen.then(|| sight(50, 60, 0)).into_iter().collect()
            })
        };
        assert_eq!(gap(8).len(), 1);
        assert_eq!(gap(20).len(), 2);
    }

    #[test]
    fn covers_the_whole_way() {
        let place = |number: i32| 60 + number * 40;
        let found = stretches(20, |number| vec![sight(50, place(number), 0)]);
        assert_eq!(found.len(), 1);
        for number in 1..19 {
            let time = f64::from(number) / 10.0;
            let [_, top, _, height] = area_at(&found[0].track, time + 0.099).unwrap();
            assert!(top <= place(number) as f32 / 1000.0);
            assert!(top + height >= (place(number + 1) + 20) as f32 / 1000.0 - 1e-6);
        }
    }

    #[test]
    fn follows_two_that_look_the_same() {
        let found = stretches(20, |number| {
            vec![sight(50, 60 + number, 0), sight(50, 500 + number, 0)]
        });
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|found| found.track[0].area[3] < 0.03));
    }

    #[test]
    fn covers_what_comes_with_something_else() {
        let found = stretches(20, |number| {
            let mut all = vec![sight(50, 500 - number * 40, 0)];
            if number == 10 {
                all.push(sight(400, 700, 1));
            }
            all
        });
        let other = found.iter().find(|found| found.track[0].area[0] > 0.3);
        let [_, top, _, height] = area_at(&other.unwrap().track, 0.9).unwrap();
        assert!(top <= 0.7 && top + height >= 0.76);
        let [_, top, _, _] = area_at(&other.unwrap().track, 1.1).unwrap();
        assert!(top <= 0.66);
    }

    #[test]
    fn waits_for_the_last_piece() {
        let mut stretches = Stretches::new(SIZE, (0.0, 20.0));
        // Then everything stands still, while a piece that is too small to be found is left.
        for number in 0..10 {
            let time = f64::from(number) / 10.0;
            let mut all = vec![sight(50, 500 - number, 0)];
            if number < 8 {
                all.push(sight(400, 120 - number, 1));
            }
            stretches.see(time, time, all);
        }
        for number in 0..10 {
            let time = 8.0 + f64::from(number) / 10.0;
            stretches.see(time, time, vec![sight(50, 480 - 5 * number, 0)]);
        }
        let found = stretches.finish();
        let is_other = |found: &&Found| found.track[0].area[0] > 0.3;
        let end = found.iter().find(is_other).unwrap().end;
        assert!((8.0..8.5).contains(&end), "{end}");
    }

    #[test]
    fn extends_what_comes_and_goes_in_pieces() {
        // At 10 pixels per second, the last 10 pixels take one more second.
        let found = stretches(60, |number| {
            let is_seen = (20..30).contains(&number);
            let mut sight = sight(50, 60 + number, 0);
            sight.rest = 10;
            is_seen.then_some(sight).into_iter().collect()
        });
        assert!((found[0].start - 0.88).abs() < 1e-6);
        assert!((found[0].end - 4.12).abs() < 1e-6);
    }

    #[test]
    fn merges_different_readings() {
        let mut longer = sight(48, 60, 1);
        longer.area.right += 10;
        let all = merged(vec![sight(50, 61, 0), sight(50, 300, 0), longer.clone()]);
        assert_eq!(all.len(), 2);
        let both = all.iter().find(|sight| sight.looks.len() == 2).unwrap();
        assert_eq!(both.area, longer.area.around(&sight(50, 61, 0).area));
    }

    #[test]
    fn does_not_start_with_what_may_be_something_else() {
        let other = |top| Sight {
            is_other: true,
            ..sight(50, top, 0)
        };
        assert_eq!(stretches(10, |_| vec![other(60)]), []);
        let found = stretches(40, |number| match number {
            0 => vec![sight(50, 60, 0)],
            1..20 => vec![other(60), other(300)],
            _ => Vec::new(),
        });
        assert_eq!(found.len(), 1);
        assert!((found[0].end - 2.12).abs() < 1e-6);
    }
}
