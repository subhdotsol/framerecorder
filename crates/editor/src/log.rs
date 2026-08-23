//! Reads the pointer log that the recorder writes next to a video.

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use serde::Deserialize;

use crate::scene::Point;

/// The pointer during a recording. Times are seconds in the video, in order.
#[derive(Debug, Default)]
pub struct Log {
    /// The pointer stays at each place until the next one.
    pub moves: Vec<(f64, Point)>,
    /// Presses of the left button.
    pub clicks: Vec<(f64, Point)>,
    pub shapes: Vec<(f64, String)>,
    /// How many points the recorded area is wide. Shows how large a pointer is in it.
    pub width: f64,
    /// The video itself already shows the pointer, so it must not be drawn again.
    pub is_fixed: bool,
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
        for line in file.lines() {
            // The last line is incomplete after a crash.
            let Ok(line) = serde_json::from_str::<Line>(&line?) else {
                continue;
            };
            log.is_fixed |= line.fixed;
            if let Some([.., width, _]) = line.area {
                area = line.area;
                log.width = width;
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
            if line.down.as_deref() == Some("left") {
                log.clicks.push((line.t, point));
            }
            if let Some(shape) = line.shape {
                log.shapes.push((line.t, shape));
            }
        }
        Ok(log)
    }

    /// The shape of the pointer at `time`.
    pub fn shape(&self, time: f64) -> &str {
        let next = self.shapes.partition_point(|(t, _)| *t <= time);
        next.checked_sub(1).map_or("arrow", |i| &self.shapes[i].1)
    }
}
