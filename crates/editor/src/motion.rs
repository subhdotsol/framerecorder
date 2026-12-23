//! Movement: automatic zooms, the camera that carries them out, and a calm pointer.
//!
//! Everything is worked out once, before the first frame. A frame then only looks up its place, so
//! the preview and the exported file always agree, whichever frame is asked for first.

use crate::log::{Click, Log};
use crate::scene::{Button, Focus, Pace, Point, Pointer, Scene, Zoom};

/// Steps per second.
const RATE: f64 = 60.0;

/// Clicks this close together belong to one zoom.
const GROUP_GAP: f64 = 2.5;
const LEAD_IN: f64 = 1.0;
const HOLD: f64 = 1.5;
/// Zooms with less between them become one, instead of zooming out and right in again.
const MIN_GAP: f64 = 1.0;
/// The last click is usually the one that stopped the recording.
const END: f64 = 0.7;
const LEVEL: f32 = 1.8;
/// A zoom that the user asked for starts right away, and stays long enough to look around.
const MARK_LEAD_IN: f64 = 0.3;
const MARK_HOLD: f64 = 3.0;

/// Between closer zooms the camera may stay zoomed in.
const CONNECTED: f64 = 1.5;

/// Seconds that the pointer takes to go back to where it started.
const RETURN: f64 = 0.8;

/// How quickly the camera moves, in 1/s. It never overshoots.
#[derive(Clone, Copy)]
struct Speeds {
    zoom_in: f32,
    zoom_out: f32,
    pan: f32,
}

impl Speeds {
    fn of(pace: Pace) -> Self {
        match pace {
            Pace::Focused => Self {
                zoom_in: 7.0,
                zoom_out: 5.5,
                pan: 5.0,
            },
            Pace::Cinematic => Self {
                zoom_in: 3.6,
                zoom_out: 2.8,
                pan: 2.8,
            },
            Pace::Snappy => Self {
                zoom_in: 13.0,
                zoom_out: 10.0,
                pan: 9.0,
            },
            Pace::Floating => Self {
                zoom_in: 7.0,
                zoom_out: 6.0,
                pan: 6.0,
            },
            // One divided by the seconds that a movement takes.
            Pace::Steady => Self {
                zoom_in: 1.6,
                zoom_out: 1.4,
                pan: 1.6,
            },
        }
    }
}

/// The pointer moves the camera when it is closer than this to the edge of the picture.
const SAFE_ZONE: f32 = 0.25;

/// Seconds that `smoothing: 1` averages over.
const SMOOTHING: f64 = 0.15;
/// The pointer was still, and did not move slowly, if nothing was logged for this long.
const STILL: f64 = 0.05;
const IDLE: f64 = 2.0;
const FADE_OUT: f64 = 0.3;
const FADE_IN: f64 = 0.15;
const PRESS: f64 = 0.23;

/// Zooms for the places that the user marked while recording, and for clicks if `with_clicks`.
pub fn suggest_zooms(log: &Log, length: f64, with_clicks: bool) -> Vec<Zoom> {
    let is_inside = |[x, y]: Point| (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y);
    let clicks = log.clicks.iter().filter(|_| with_clicks);
    let clicks = clicks.filter(|click| click.button == Button::Left && click.time < length - END);
    let clicks = clicks.map(|click| (click.time, click.point, LEAD_IN, HOLD));
    let marks = log.marks.iter();
    let marks = marks.map(|(time, point)| (*time, *point, MARK_LEAD_IN, MARK_HOLD));
    let mut places: Vec<_> = clicks
        .chain(marks)
        .filter(|(_, point, ..)| is_inside(*point))
        .collect();
    places.sort_by(|(a, ..), (b, ..)| a.total_cmp(b));
    let mut zooms: Vec<Zoom> = Vec::new();
    let mut before = f64::NEG_INFINITY;
    for (t, _, lead_in, hold) in places {
        let (start, end) = ((t - lead_in).max(0.0), (t + hold).min(length));
        let is_close = t - before <= GROUP_GAP;
        before = t;
        match zooms.last_mut() {
            Some(last) if is_close || start - last.end < MIN_GAP => {
                last.end = last.end.max(end);
            }
            _ => zooms.push(Zoom {
                start,
                end,
                level: LEVEL,
                focus: Focus::Pointer,
            }),
        }
    }
    zooms
}

/// What the camera sees: `scale` times larger, around `center`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub center: Point,
    pub scale: f32,
}

/// The pointer in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub point: Point,
    pub opacity: f32,
    /// Movement to the right, in widths of the picture per second.
    pub speed: f32,
}

/// A click that can still be seen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    pub point: Point,
    /// Seconds since the click.
    pub age: f64,
    pub button: Button,
}

pub struct Motion {
    /// One for each step.
    views: Vec<View>,
    spots: Vec<Spot>,
    /// Those that can be seen.
    clicks: Vec<Click>,
    /// Where each video of the reel starts.
    starts: Vec<f64>,
}

impl Motion {
    /// Points are in the part of the picture that the crop leaves. `length` is that of the reel.
    pub fn new(log: &Log, scene: &Scene, length: f64) -> Self {
        let steps = (length * RATE).ceil() as usize + 1;
        // Only the recording itself is cropped.
        let cropped = log.starts.get(1).copied().unwrap_or(f64::INFINITY);
        let [left, top, width, height] = scene.crop;
        let place = |time: f64, [x, y]: Point| {
            if time < cropped {
                [(x - left) / width, (y - top) / height]
            } else {
                [x, y]
            }
        };
        let mut spots = spots(log, &scene.pointer, steps);
        for (step, spot) in spots.iter_mut().enumerate() {
            spot.point = place(step as f64 / RATE, spot.point);
        }
        if scene.pointer.returns {
            // Without clips, the video is the first one of the reel.
            let first = scene.parts.first().map_or(0.0, |part| part.start);
            let last = scene.parts.last().map(|part| (part.start, part.end));
            go_back(
                &mut spots,
                first,
                last.unwrap_or((0.0, cropped.min(length))),
            );
        }
        lean(&mut spots);
        let clicks = log.clicks.iter();
        let clicks = clicks.filter(|click| scene.pointer.shows(click.button));
        let clicks = clicks.map(|click| Click {
            point: place(click.time, click.point),
            ..*click
        });
        Self {
            views: views(&spots, scene, &log.starts, steps),
            clicks: clicks.collect(),
            starts: log.starts.clone(),
            spots,
        }
    }

    /// The time around `time` that a camera would see in one frame if it is open for so many
    /// `seconds`. It never goes on into another video.
    pub fn shutter(&self, time: f64, seconds: f64) -> (f64, f64) {
        let step = 1.0 / RATE;
        let next = self.starts.partition_point(|start| *start <= time);
        let from = next.checked_sub(1).map_or(0.0, |i| self.starts[i]);
        let to = self.starts.get(next).map_or(f64::INFINITY, |to| to - step);
        let (open, close) = (time - seconds / 2.0, time + seconds / 2.0);
        if to < from {
            return (time, time);
        }
        (open.clamp(from, to), close.clamp(from, to))
    }

    pub fn view(&self, time: f64) -> View {
        let (a, b, part) = between(&self.views, time);
        View {
            center: mix(a.center, b.center, part),
            scale: a.scale + (b.scale - a.scale) * part,
        }
    }

    /// Nothing if the video has no pointer log.
    pub fn spot(&self, time: f64) -> Option<Spot> {
        if self.spots.is_empty() {
            return None;
        }
        let (a, b, part) = between(&self.spots, time);
        Some(Spot {
            point: mix(a.point, b.point, part),
            opacity: a.opacity + (b.opacity - a.opacity) * part,
            speed: a.speed + (b.speed - a.speed) * part,
        })
    }

    /// The last click before `time`.
    pub fn click(&self, time: f64) -> Option<Press> {
        let next = self.clicks.partition_point(|click| click.time <= time);
        let click = self.clicks[next.checked_sub(1)?];
        Some(Press {
            point: click.point,
            age: time - click.time,
            button: click.button,
        })
    }

    /// How far the pointer is pressed down, from 0 to 1.
    pub fn press(&self, time: f64) -> f32 {
        let part = self.click(time).map_or(1.0, |click| click.age / PRESS);
        if part < 1.0 {
            (part * std::f64::consts::PI).sin() as f32
        } else {
            0.0
        }
    }
}

/// Moves the pointer back to where it is at `first`, just before the last clip ends.
fn go_back(spots: &mut [Spot], first: f64, (start, last): (f64, f64)) {
    let step = |time: f64| (time * RATE).round() as usize;
    let Some(home) = spots.get(step(first)).copied() else {
        return;
    };
    let from = last - RETURN.min((last - start) / 2.0);
    let end = (step(last) + 1).min(spots.len());
    for (i, spot) in spots[..end].iter_mut().enumerate().skip(step(from)) {
        let part = ((i as f64 / RATE - from) / (last - from)).clamp(0.0, 1.0) as f32;
        let part = part * part * (3.0 - 2.0 * part);
        spot.point = mix(spot.point, home.point, part);
        // It has to be seen on its way.
        spot.opacity += (1.0 - spot.opacity) * (4.0 * part).min(1.0);
    }
}

/// Works out how fast the pointer moves, over a short time so that it does not tremble.
fn lean(spots: &mut [Spot]) {
    const REACH: usize = 6;
    let xs: Vec<f32> = spots.iter().map(|spot| spot.point[0]).collect();
    for (i, spot) in spots.iter_mut().enumerate() {
        let (from, to) = (i.saturating_sub(REACH), (i + REACH).min(xs.len() - 1));
        let seconds = (to - from) as f32 / RATE as f32;
        spot.speed = if seconds > 0.0 {
            (xs[to] - xs[from]) / seconds
        } else {
            0.0
        };
    }
}

/// The steps before and after `time`, and how far it is between them.
fn between<T: Copy>(steps: &[T], time: f64) -> (T, T, f32) {
    let at = (time * RATE).clamp(0.0, (steps.len() - 1) as f64);
    let first = at as usize;
    let second = (first + 1).min(steps.len() - 1);
    (steps[first], steps[second], at.fract() as f32)
}

fn mix(a: Point, b: Point, part: f32) -> Point {
    [a[0] + (b[0] - a[0]) * part, a[1] + (b[1] - a[1]) * part]
}

fn spots(log: &Log, pointer: &Pointer, steps: usize) -> Vec<Spot> {
    let Some(first) = log.moves.first() else {
        return Vec::new();
    };
    let mut next = 0;
    let mut spots: Vec<_> = (0..steps)
        .map(|step| {
            let time = step as f64 / RATE;
            while log.moves.get(next).is_some_and(|(t, _)| *t <= time) {
                next += 1;
            }
            let (t, point) = next.checked_sub(1).map_or(*first, |last| log.moves[last]);
            let after = log.moves.get(next);
            let point = match after {
                Some((after, to)) if after - t < STILL && time > t => {
                    mix(point, *to, ((time - t) / (after - t)) as f32)
                }
                _ => point,
            };
            let opacity = if pointer.hides_when_idle {
                let fading = 1.0 - (time - t - IDLE) / FADE_OUT;
                let returning = after.map_or(0.0, |(after, _)| 1.0 - (after - time) / FADE_IN);
                fading.max(returning).clamp(0.0, 1.0) as f32
            } else {
                1.0
            };
            Spot {
                point,
                opacity,
                speed: 0.0,
            }
        })
        .collect();

    // Forwards and then backwards, so that the pointer is not late.
    let seconds = f64::from(pointer.smoothing) * SMOOTHING;
    if seconds > 0.0 {
        let part = (1.0 - (-1.0 / (seconds * RATE)).exp()) as f32;
        let recorded: Vec<_> = spots.iter().map(|spot| spot.point).collect();
        for i in 1..steps {
            spots[i].point = mix(spots[i - 1].point, spots[i].point, part);
        }
        for i in (0..steps - 1).rev() {
            spots[i].point = mix(spots[i + 1].point, spots[i].point, part);
        }
        // It has to be exactly on what it clicks.
        let clicks = log.clicks.iter();
        let clicks = clicks.filter(|click| pointer.shows(click.button));
        for t in clicks.map(|click| click.time) {
            let reach = 2.0 * seconds;
            let from = ((t - reach) * RATE).max(0.0).ceil() as usize;
            let to = (((t + reach) * RATE).max(0.0) as usize + 1).min(steps);
            for i in from..to {
                let distance = ((i as f64 / RATE - t).abs() / reach).min(1.0) as f32;
                let part = (1.0 - distance) * (1.0 - distance) * (1.0 + 2.0 * distance);
                spots[i].point = mix(spots[i].point, recorded[i], part);
            }
        }
    }
    spots
}

/// A value that follows a target smoothly and stops there without overshooting.
#[derive(Clone, Copy)]
struct Follower {
    value: f32,
    speed: f32,
    /// Goes ahead of the value if that has to start gently: its place and its speed.
    guide: (f32, f32),
}

impl Follower {
    fn still(value: f32) -> Self {
        Self {
            value,
            speed: 0.0,
            guide: (value, 0.0),
        }
    }

    fn step(&mut self, target: f32, quickness: f32, pace: Pace) -> f32 {
        match pace {
            Pace::Steady => self.walk(target, quickness),
            Pace::Floating => {
                let (value, speed) = self.guide;
                let mut guide = Self {
                    speed,
                    ..Self::still(value)
                };
                guide.spring(target, quickness);
                self.guide = (guide.value, guide.speed);
                self.spring(guide.value, quickness)
            }
            Pace::Focused | Pace::Cinematic | Pace::Snappy => self.spring(target, quickness),
        }
    }

    /// Goes to the target at one speed, which only grows if the target runs away.
    fn walk(&mut self, target: f32, quickness: f32) -> f32 {
        const CLOSE: f32 = 1e-4;
        const SLOWEST: f32 = 0.02;
        let distance = target - self.value;
        if distance.abs() < CLOSE {
            self.speed = 0.0;
        } else {
            self.speed = self.speed.max(distance.abs() * quickness).max(SLOWEST);
            let far = (self.speed / RATE as f32).min(distance.abs());
            self.value += far * distance.signum();
        }
        self.value
    }

    fn spring(&mut self, target: f32, quickness: f32) -> f32 {
        // A critically damped spring, solved exactly for one step.
        let time = 1.0 / RATE as f32;
        let distance = self.value - target;
        let push = (self.speed + quickness * distance) * time;
        let decay = (-quickness * time).exp();
        self.value = target + (distance + push) * decay;
        self.speed = (self.speed - quickness * push) * decay;
        self.value
    }
}

/// The zoom at `time`, or the last one if the next one follows closely enough to stay zoomed in.
fn zoom_at(zooms: &[Zoom], time: f64, connects: bool) -> Option<usize> {
    let now = zooms.iter().position(|z| z.start <= time && time < z.end);
    now.or_else(|| {
        let last = zooms.iter().rposition(|z| z.end <= time)?;
        let next = zooms.get(last + 1)?;
        (connects && next.start - zooms[last].end <= CONNECTED).then_some(last)
    })
}

fn views(spots: &[Spot], scene: &Scene, starts: &[f64], steps: usize) -> Vec<View> {
    let zooms = &scene.zooms;
    let speeds = Speeds::of(scene.pace);
    let mut starts = starts.iter().skip(1).peekable();
    let still = Follower::still;
    let (mut x, mut y, mut scale) = (still(0.5), still(0.5), still(1.0));
    let mut target = [0.5, 0.5];
    let mut current: Option<usize> = None;
    (0..steps)
        .map(|step| {
            let time = step as f64 / RATE;
            if starts.next_if(|start| **start <= time).is_some() {
                // Another video starts without the zoom of the one before.
                (x, y, scale) = (still(0.5), still(0.5), still(1.0));
                target = [0.5, 0.5];
            }
            let zoom = zoom_at(zooms, time, scene.connects_zooms);
            let level = zoom.map_or(1.0, |i| zooms[i].level.max(1.0));
            match zoom.map(|i| zooms[i].focus) {
                Some(Focus::Point(point)) => target = point,
                Some(Focus::Pointer) => {
                    if let Some(spot) = spots.get(step) {
                        // A new zoom looks right at the pointer. Later it may move around in the
                        // middle, which keeps the picture calm.
                        let room = if zoom == current {
                            (0.5 - SAFE_ZONE) / level
                        } else {
                            0.0
                        };
                        for (target, at) in target.iter_mut().zip(spot.point) {
                            *target = target.clamp(at - room, at + room);
                        }
                    }
                }
                None => {}
            }
            current = zoom;
            let quickness = if level < scale.value {
                speeds.zoom_out
            } else {
                speeds.zoom_in
            };
            let scale = scale.step(level, quickness, scene.pace).max(1.0);
            // Never looks past the edge of the screen.
            let edge = 0.5 / level;
            let center = [
                x.step(target[0].clamp(edge, 1.0 - edge), speeds.pan, scene.pace),
                y.step(target[1].clamp(edge, 1.0 - edge), speeds.pan, scene.pace),
            ];
            let edge = 0.5 / scale;
            View {
                center: center.map(|at| at.clamp(edge, 1.0 - edge)),
                scale,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

    fn click(time: f64, point: Point) -> Click {
        Click {
            time,
            point,
            button: Button::Left,
        }
    }

    fn log(clicks: &[f64]) -> Log {
        Log {
            moves: vec![(0.0, [0.5, 0.5])],
            clicks: clicks.iter().map(|t| click(*t, [0.9, 0.1])).collect(),
            ..Log::default()
        }
    }

    fn scene(zooms: &[Zoom], crop: [f32; 4]) -> Scene {
        Scene {
            zooms: zooms.into(),
            crop,
            ..Scene::default()
        }
    }

    #[test]
    fn close_zooms_can_be_connected() {
        let zoom = |start, end| Zoom {
            start,
            end,
            level: 2.0,
            focus: Focus::Point([0.5, 0.5]),
        };
        let mut scene = scene(&[zoom(1.0, 4.0), zoom(5.0, 7.0), zoom(10.0, 12.0)], WHOLE);
        let motion = Motion::new(&log(&[]), &scene, 14.0);
        assert!(motion.view(4.9).scale > 1.99, "stays zoomed in");
        assert!(motion.view(9.5).scale < 1.05, "the next one is too far");
        scene.connects_zooms = false;
        assert!(Motion::new(&log(&[]), &scene, 14.0).view(4.9).scale < 1.2);
        // The slow pace takes longer to get there.
        scene.pace = Pace::Cinematic;
        let slow = Motion::new(&log(&[]), &scene, 14.0).view(1.4).scale;
        assert!(slow < motion.view(1.4).scale - 0.2);
    }

    #[test]
    fn another_video_starts_fresh() {
        let mut log = log(&[]);
        log.moves = vec![(0.0, [0.9, 0.9]), (5.0, [0.5, 0.5])];
        log.starts = vec![0.0, 5.0];
        let zoom = Zoom {
            start: 1.0,
            end: 5.0,
            level: 2.0,
            focus: Focus::Pointer,
        };
        let motion = Motion::new(&log, &scene(&[zoom], [0.5, 0.5, 0.5, 0.5]), 8.0);
        assert!(motion.view(4.9).scale > 1.9);
        assert_eq!(motion.view(5.1).scale, 1.0);
        // The crop is only for the recording itself.
        assert!((motion.spot(7.0).unwrap().point[0] - 0.5).abs() < 0.01);
    }

    fn ranges(clicks: &[f64], length: f64) -> Vec<(f64, f64)> {
        let zooms = suggest_zooms(&log(clicks), length, true);
        zooms.iter().map(|zoom| (zoom.start, zoom.end)).collect()
    }

    #[test]
    fn close_clicks_share_a_zoom() {
        assert_eq!(ranges(&[3.0, 5.0, 12.0], 20.0), [(2.0, 6.5), (11.0, 13.5)]);
        // Too little time to zoom out in between.
        assert_eq!(ranges(&[3.0, 6.0], 20.0), [(2.0, 7.5)]);
    }

    #[test]
    fn zooms_stay_in_the_video_and_ignore_the_stop_button() {
        assert_eq!(ranges(&[0.2, 9.8], 10.0), [(0.0, 1.7)]);
        assert!(ranges(&[0.1], 0.5).is_empty());
        let mut outside = log(&[3.0]);
        outside.clicks[0].point = [1.2, 0.5];
        assert!(suggest_zooms(&outside, 10.0, true).is_empty());
    }

    #[test]
    fn a_marked_place_gets_a_zoom_even_without_clicks() {
        let mut log = log(&[2.0, 12.0]);
        log.clicks[1].button = Button::Right;
        log.marks = vec![(6.0, [0.5, 0.5])];
        let ranges = |with_clicks| -> Vec<_> {
            let zooms = suggest_zooms(&log, 20.0, with_clicks).into_iter();
            zooms.map(|zoom| (zoom.start, zoom.end)).collect()
        };
        assert_eq!(ranges(false), [(5.7, 9.0)]);
        assert_eq!(ranges(true), [(1.0, 3.5), (5.7, 9.0)]);
        // One that is asked for right before the end counts as well, unlike a click.
        log.marks[0].0 = 19.9;
        assert_eq!(suggest_zooms(&log, 20.0, false).len(), 1);
    }

    #[test]
    fn every_pace_arrives_and_never_goes_too_far() {
        let zoom = Zoom {
            start: 1.0,
            end: 5.0,
            level: 2.0,
            focus: Focus::Point([0.9, 0.5]),
        };
        for pace in [
            Pace::Focused,
            Pace::Cinematic,
            Pace::Snappy,
            Pace::Floating,
            Pace::Steady,
        ] {
            let mut scene = scene(&[zoom], WHOLE);
            scene.pace = pace;
            let motion = Motion::new(&log(&[]), &scene, 9.0);
            let mut before = 1.0;
            for step in 60..300 {
                let scale = motion.view(f64::from(step) / 60.0).scale;
                assert!(
                    scale >= before - 1e-4 && scale <= 2.0 + 1e-4,
                    "{pace:?} {scale}"
                );
                before = scale;
            }
            assert!(before > 1.99, "{pace:?} only gets to {before}");
            assert!(motion.view(8.9).scale < 1.02, "{pace:?}");
        }
    }

    #[test]
    fn the_shutter_stays_in_its_video() {
        let mut log = log(&[]);
        log.starts = vec![0.0, 5.0];
        let motion = Motion::new(&log, &scene(&[], WHOLE), 8.0);
        assert_eq!(motion.shutter(2.0, 0.5), (1.75, 2.25));
        assert_eq!(motion.shutter(5.0, 0.5), (5.0, 5.25));
        let (open, close) = motion.shutter(4.99, 0.5);
        assert!(open < 4.8 && close < 4.99);
    }

    #[test]
    fn the_pointer_can_end_where_it_started() {
        let moves = (0..500).map(|i| (f64::from(i) * 0.01, [0.1 + i as f32 / 1000.0, 0.5]));
        let log = Log {
            moves: moves.collect(),
            ..Log::default()
        };
        let mut scene = scene(&[], WHOLE);
        scene.pointer.returns = true;
        let motion = Motion::new(&log, &scene, 5.0);
        let x = |time| motion.spot(time).unwrap().point[0];
        assert!((x(5.0) - x(0.0)).abs() < 1e-3);
        assert!((x(4.0) - 0.5).abs() < 0.01, "not before it has to");
    }

    #[test]
    fn the_camera_shows_the_pointer_but_never_past_the_edge() {
        let mut log = log(&[]);
        log.moves[0].1 = [0.98, 0.02];
        let zoom = Zoom {
            start: 1.0,
            end: 4.0,
            level: 2.0,
            focus: Focus::Pointer,
        };
        let motion = Motion::new(&log, &scene(&[zoom], WHOLE), 8.0);
        assert_eq!(motion.view(0.5).scale, 1.0);
        let view = motion.view(3.9);
        assert!((view.scale - 2.0).abs() < 0.01, "{view:?}");
        for step in 0..480 {
            let View { center, scale } = motion.view(f64::from(step) / 60.0);
            assert!(
                center
                    .iter()
                    .all(|c| *c >= 0.499 / scale && *c <= 1.0 - 0.499 / scale)
            );
            assert!((1.0..=2.0).contains(&scale));
        }
        assert!((motion.view(8.0).scale - 1.0).abs() < 0.01);
    }

    #[test]
    fn a_smooth_pointer_is_exact_when_it_clicks() {
        let moves = (0..200).map(|i| (f64::from(i) * 0.01, [i as f32 / 200.0, 0.5]));
        let log = Log {
            moves: moves.collect(),
            clicks: vec![click(1.0, [0.5, 0.5])],
            ..Log::default()
        };
        let motion = Motion::new(&log, &scene(&[], WHOLE), 3.0);
        let spot = motion.spot(1.0).unwrap();
        assert!((spot.point[0] - 0.5).abs() < 0.001, "{spot:?}");
        assert!(motion.press(1.1) > 0.9 && motion.press(0.9) == 0.0);
        assert!(motion.click(0.9).is_none());

        // The right half of the picture.
        let motion = Motion::new(&log, &scene(&[], [0.5, 0.0, 0.5, 1.0]), 3.0);
        assert!(motion.spot(1.0).unwrap().point[0].abs() < 0.002);
    }
}
