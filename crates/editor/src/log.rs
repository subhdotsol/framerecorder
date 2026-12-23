//! Reads the pointer log that the recorder writes next to a video.

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use serde::Deserialize;

use crate::reel::Reel;
use crate::scene::{Button, Point};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    pub time: f64,
    pub point: Point,
    pub button: Button,
}

/// The pointer during a recording. Times are seconds in the video, in order.
#[derive(Debug, Default)]
pub struct Log {
    /// The pointer stays at each place until the next one.
    pub moves: Vec<(f64, Point)>,
    pub clicks: Vec<Click>,
    /// Where the user wanted a zoom while recording.
    pub marks: Vec<(f64, Point)>,
    pub shapes: Vec<(f64, String)>,
    /// How many points the recorded area is wide, from a time on. Shows how large a pointer is in it.
    pub widths: Vec<(f64, f64)>,
    /// When no pointer is drawn: the video itself already shows it, or none was recorded.
    pub hidden: Vec<(f64, f64)>,
    /// Where another video starts, and the picture with it.
    pub starts: Vec<f64>,
}

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    fixed: bool,
    #[serde(default)]
    t: f64,
    area: Option<[f64; 4]>,
    x: Option<f64>,
    y: Option<f64>,
    down: Option<String>,
    shape: Option<String>,
    #[serde(default)]
    zoom: bool,
}

impl Log {
    /// A video without a log has no pointer, which is fine.
    pub fn read(video: &Path) -> io::Result<Self> {
        match File::open(video.with_extension("cursor.jsonl")) {
            Ok(file) => Self::parse(BufReader::new(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn parse(file: impl BufRead) -> io::Result<Self> {
        let mut log = Self::default();
        let mut area = None;
        let mut position = None;
        let mut is_fixed = false;
        for line in file.lines() {
            // The last line is incomplete after a crash.
            let Ok(line) = serde_json::from_str::<Line>(&line?) else {
                continue;
            };
            is_fixed |= line.fixed;
            if let Some([.., width, _]) = line.area {
                area = line.area;
                if log.widths.last().is_none_or(|(_, last)| *last != width) {
                    log.widths.push((line.t, width));
                }
            }
            if let (Some(x), Some(y)) = (line.x, line.y) {
                position = Some((x, y));
            }
            let (Some([left, top, width, height]), Some((x, y))) = (area, position) else {
                if let Some(shape) = line.shape {
                    log.shapes.push((line.t, shape));
                }
                continue;
            };
            let point = [((x - left) / width) as f32, ((y - top) / height) as f32];
            // A window that moves under a still pointer also moves the pointer in the video.
            if line.x.is_some() || line.area.is_some() {
                log.moves.push((line.t, point));
            }
            if let Some(button) = line.down {
                let button = match button.as_str() {
                    "left" => Button::Left,
                    "right" => Button::Right,
                    _ => Button::Other,
                };
                log.clicks.push(Click {
                    time: line.t,
                    point,
                    button,
                });
            }
            if line.zoom {
                log.marks.push((line.t, point));
            }
            if let Some(shape) = line.shape {
                log.shapes.push((line.t, shape));
            }
        }
        if is_fixed {
            log.hidden.push((0.0, f64::INFINITY));
        }
        Ok(log)
    }

    /// The pointer on the whole reel.
    pub fn of(reel: &Reel) -> io::Result<Self> {
        let mut all = Self::default();
        for source in reel.sources() {
            let mut log = Self::read(&source.path)?;
            let (start, end) = (source.start, source.start + source.length);
            if log.moves.is_empty() {
                log.hidden.push((0.0, f64::INFINITY));
                // Zooms that follow the pointer look at the middle.
                log.moves.push((0.0, [0.5, 0.5]));
            }
            // The log goes on a little longer than the video.
            let place = |t: f64| (t < source.length).then_some(start + t);
            let points = |list: Vec<(f64, Point)>| {
                let list = list.into_iter();
                list.filter_map(move |(t, at)| Some((place(t)?, at)))
            };
            all.moves.extend(points(log.moves));
            let clicks = log.clicks.into_iter();
            all.clicks.extend(clicks.filter_map(|click| {
                let time = place(click.time)?;
                Some(Click { time, ..click })
            }));
            all.marks.extend(points(log.marks));
            // Every video starts with an arrow.
            all.shapes.push((start, "arrow".into()));
            let shapes = log.shapes.into_iter();
            all.shapes
                .extend(shapes.filter_map(|(t, shape)| Some((place(t)?, shape))));
            let widths = log.widths.into_iter();
            all.widths
                .extend(widths.filter_map(|(t, width)| Some((place(t)?, width))));
            let hidden = log.hidden.into_iter();
            all.hidden
                .extend(hidden.map(|(from, to)| (start + from, (start + to).min(end))));
            all.starts.push(start);
        }
        Ok(all)
    }

    /// How many points the recorded area is wide at `time`.
    pub fn width(&self, time: f64) -> f64 {
        let next = self.widths.partition_point(|(t, _)| *t <= time);
        let width = self.widths.get(next.max(1) - 1);
        width.map_or(1.0, |(_, width)| *width)
    }

    pub fn is_hidden(&self, time: f64) -> bool {
        let mut hidden = self.hidden.iter();
        hidden.any(|(from, to)| (*from..*to).contains(&time))
    }

    /// The shape of the pointer at `time`.
    pub fn shape(&self, time: f64) -> &str {
        let next = self.shapes.partition_point(|(t, _)| *t <= time);
        next.checked_sub(1).map_or("arrow", |i| &self.shapes[i].1)
    }
}
