//! Where arrows, pictures and masks are on the video, and how they are moved by hand.

use std::sync::Arc;

use crate::find::area_at;
use crate::scene::{Mark, Point, Shape};

/// Compared with the shorter side of the canvas.
const STROKE: f32 = 0.006;
/// How far from an arrow a click still counts.
const REACH: f32 = 0.015;
const MIN_PICTURE: f32 = 0.03;
const MAX_PICTURE: f32 = 4.0;
/// The shortest side of a mask, compared with the recording.
const MIN_MASK: f32 = 0.01;
/// The corners from the top left one clockwise, and then the middles of the edges from the top.
/// Each says on which side of the middle it is.
const HOLDS: [[f32; 2]; 8] = [
    [-1.0, -1.0],
    [1.0, -1.0],
    [1.0, 1.0],
    [-1.0, 1.0],
    [0.0, -1.0],
    [1.0, 0.0],
    [0.0, 1.0],
    [-1.0, 0.0],
];

/// Where the recording is on the canvas at one moment. It moves while the video zooms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    /// In pixels.
    pub canvas: [f32; 2],
    /// Left, top, width and height of what is shown of the recording, in pixels.
    pub area: [f32; 4],
    /// The part of the recording that is shown.
    pub crop: [f32; 4],
    pub zoom: f32,
}

impl Default for Space {
    fn default() -> Self {
        let whole = [0.0, 0.0, 1.0, 1.0];
        Self {
            canvas: [1.0, 1.0],
            area: whole,
            crop: whole,
            zoom: 1.0,
        }
    }
}

impl Space {
    /// A point of the recording in pixels of the canvas.
    pub(crate) fn pixels(&self, point: Point) -> Point {
        [0, 1].map(|i| {
            let part = (point[i] - self.crop[i]) / self.crop[i + 2];
            self.area[i] + part * self.area[i + 2]
        })
    }

    /// The same as a part of the canvas, from 0 to 1.
    pub fn to_canvas(&self, point: Point) -> Point {
        let at = self.pixels(point);
        [0, 1].map(|i| at[i] / self.canvas[i])
    }

    /// The point of the recording at a point of the canvas, both from 0 to 1.
    pub fn to_recording(&self, point: Point) -> Point {
        [0, 1].map(|i| {
            let part = (point[i] * self.canvas[i] - self.area[i]) / self.area[i + 2];
            self.crop[i] + part * self.crop[i + 2]
        })
    }

    fn short(&self) -> f32 {
        self.canvas[0].min(self.canvas[1])
    }

    /// How thick an arrow is, in pixels.
    pub(crate) fn stroke(&self, width: f32) -> f32 {
        width * STROKE * self.short() * self.zoom
    }

    /// Width and height of a picture, in pixels.
    pub(crate) fn picture(&self, size: f32, ratio: f32) -> [f32; 2] {
        let width = size * self.short();
        [width, width * ratio]
    }
}

fn distance(at: Point, from: Point, to: Point) -> f32 {
    let line = [to[0] - from[0], to[1] - from[1]];
    let own = [at[0] - from[0], at[1] - from[1]];
    let length = (line[0] * line[0] + line[1] * line[1]).max(f32::EPSILON);
    let part = ((own[0] * line[0] + own[1] * line[1]) / length).clamp(0.0, 1.0);
    (own[0] - part * line[0]).hypot(own[1] - part * line[1])
}

impl Shape {
    /// Left, top, width and height on the canvas in pixels. For an arrow, from its start.
    fn frame(&self, space: &Space) -> [f32; 4] {
        match self {
            Self::Arrow { from, to, .. } => {
                let (from, to) = (space.pixels(*from), space.pixels(*to));
                [from[0], from[1], to[0] - from[0], to[1] - from[1]]
            }
            Self::Picture {
                place, size, ratio, ..
            } => {
                let [w, h] = space.picture(*size, *ratio);
                let [x, y] = [place[0] * space.canvas[0], place[1] * space.canvas[1]];
                [x - w / 2.0, y - h / 2.0, w, h]
            }
            Self::Mask { area, .. } => {
                let [x, y] = space.pixels([area[0], area[1]]);
                let end = space.pixels([area[0] + area[2], area[1] + area[3]]);
                [x, y, end[0] - x, end[1] - y]
            }
        }
    }

    /// The points to take hold of on the canvas, from 0 to 1. The first four of a picture or a
    /// mask are its corners, in order.
    pub fn handles(&self, space: &Space) -> Vec<Point> {
        let [x, y, w, h] = self.frame(space);
        let part = |x: f32, y: f32| [x / space.canvas[0], y / space.canvas[1]];
        let count = match self {
            Self::Arrow { .. } => return vec![part(x, y), part(x + w, y + h)],
            // Its shape stays, so it only has corners.
            Self::Picture { .. } => 4,
            Self::Mask { .. } => 8,
        };
        let holds = HOLDS[..count].iter();
        let points =
            holds.map(|[side, top]| part(x + w * (side + 1.0) / 2.0, y + h * (top + 1.0) / 2.0));
        points.collect()
    }

    /// Whether it is at a point of the canvas, from 0 to 1.
    fn is_at(&self, at: Point, space: &Space) -> bool {
        let at = [at[0] * space.canvas[0], at[1] * space.canvas[1]];
        let [x, y, w, h] = self.frame(space);
        match self {
            Self::Arrow { width, .. } => {
                let reach = space.stroke(*width).max(REACH * space.short());
                distance(at, [x, y], [x + w, y + h]) <= reach
            }
            _ => (x..=x + w).contains(&at[0]) && (y..=y + h).contains(&at[1]),
        }
    }

    /// This shape after a drag on the canvas, by one of its handles or as a whole.
    pub fn dragged(&self, handle: Option<usize>, from: Point, to: Point, space: &Space) -> Self {
        let mut new = self.clone();
        let (start, end) = (space.to_recording(from), space.to_recording(to));
        // In the recording.
        let by = [end[0] - start[0], end[1] - start[1]];
        match &mut new {
            Self::Arrow { from, to, .. } => {
                let points = match handle {
                    Some(0) => [Some(from), None],
                    Some(_) => [None, Some(to)],
                    None => [Some(from), Some(to)],
                };
                for point in points.into_iter().flatten() {
                    *point = [point[0] + by[0], point[1] + by[1]];
                }
            }
            Self::Picture {
                place, size, ratio, ..
            } => {
                let Some([side, top]) = handle.and_then(|i| HOLDS.get(i)) else {
                    *place = [0, 1].map(|i| (place[i] + to[i] - from[i]).clamp(0.0, 1.0));
                    return new;
                };
                // The opposite corner stays where it is.
                let [x, y, w, h] = self.frame(space);
                let grow = [0, 1].map(|i| (to[i] - from[i]) * space.canvas[i]);
                // Along the diagonal, so that a drag in any direction counts.
                let along = grow[0] * side + grow[1] * top * *ratio;
                let wide = w + along / (1.0 + *ratio * *ratio);
                *size = (wide / space.short()).clamp(MIN_PICTURE, MAX_PICTURE);
                let [wide, high] = space.picture(*size, *ratio);
                let middle = [
                    x + w / 2.0 + (wide - w) / 2.0 * side,
                    y + h / 2.0 + (high - h) / 2.0 * top,
                ];
                *place = [0, 1].map(|i| middle[i] / space.canvas[i]);
            }
            Self::Mask { area, track, .. } => {
                let old = *area;
                let hold = handle.and_then(|i| HOLDS.get(i));
                for i in [0, 1] {
                    let (first, last) = (area[i], area[i] + area[i + 2]);
                    let (first, last) = match hold.map(|hold| hold[i]) {
                        None => {
                            let first = (first + by[i]).clamp(0.0, 1.0 - area[i + 2]);
                            (first, first + area[i + 2])
                        }
                        Some(side) if side < 0.0 => {
                            ((first + by[i]).clamp(0.0, last - MIN_MASK), last)
                        }
                        Some(side) if side > 0.0 => {
                            (first, (last + by[i]).clamp(first + MIN_MASK, 1.0))
                        }
                        Some(_) => (first, last),
                    };
                    (area[i], area[i + 2]) = (first, last - first);
                }
                // Wherever it goes later, it is as much larger or further away there.
                for seen in Arc::make_mut(track) {
                    for i in 0..4 {
                        seen.area[i] += area[i] - old[i];
                    }
                }
            }
        }
        new
    }

    /// The same at one moment of the reel. A mask that follows something is where that is then.
    pub fn at(&self, time: f64) -> Self {
        let mut now = self.clone();
        if let Self::Mask { area, track, .. } = &mut now
            && let Some(found) = area_at(track, time)
        {
            *area = found;
        }
        now
    }

    /// What is in front of what: pictures cover arrows, and arrows masks.
    fn layer(&self) -> u8 {
        match self {
            Self::Mask { .. } => 0,
            Self::Arrow { .. } => 1,
            Self::Picture { .. } => 2,
        }
    }
}

impl Mark {
    pub fn is_shown(&self, time: f64) -> bool {
        self.start <= time && time < self.end
    }
}

/// The number of the mark in front at a point of the canvas, from 0 to 1.
pub fn mark_at(marks: &[Mark], time: f64, at: Point, space: &Space) -> Option<usize> {
    let marks = marks.iter().enumerate();
    marks
        .filter(|(_, mark)| mark.is_shown(time) && mark.shape.at(time).is_at(at, space))
        .max_by_key(|(number, mark)| (mark.shape.layer(), *number))
        .map(|(number, _)| number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Cover;

    /// Zoomed in twice on the middle, with the left half cropped away.
    const SPACE: Space = Space {
        canvas: [1000.0, 500.0],
        area: [-500.0, -250.0, 2000.0, 1000.0],
        crop: [0.5, 0.0, 0.5, 1.0],
        zoom: 2.0,
    };

    fn mask(area: [f32; 4]) -> Shape {
        Shape::Mask {
            area,
            cover: Cover::Blur,
            strength: 0.5,
            color: [0.0; 3],
            roundness: 0.0,
            track: Arc::default(),
        }
    }

    fn picture(place: Point) -> Shape {
        Shape::Picture {
            path: "a.png".into(),
            place,
            size: 0.4,
            ratio: 0.5,
            opacity: 1.0,
            roundness: 0.0,
        }
    }

    fn arrow(from: Point, to: Point) -> Shape {
        Shape::Arrow {
            from,
            to,
            width: 1.0,
            color: [1.0; 3],
        }
    }

    fn near(a: &[f32], b: &[f32]) {
        let is_near = a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
        assert!(is_near && a.len() == b.len(), "{a:?} is not {b:?}");
    }

    #[test]
    fn points_go_to_the_canvas_and_back() {
        near(&SPACE.to_canvas([0.75, 0.5]), &[0.5, 0.5]);
        near(&SPACE.to_canvas([0.5, 0.0]), &[-0.5, -0.5]);
        near(
            &SPACE.to_recording(SPACE.to_canvas([0.6, 0.3])),
            &[0.6, 0.3],
        );
    }

    #[test]
    fn a_mask_moves_as_far_as_the_pointer_and_stays_in_the_recording() {
        let old = mask([0.7, 0.4, 0.1, 0.2]);
        let area = |shape: Shape| match shape {
            Shape::Mask { area, .. } => area,
            _ => unreachable!(),
        };
        // Half of the canvas is an eighth of the recording across, and a quarter down.
        let moved = old.dragged(None, [0.2, 0.2], [0.7, 0.7], &SPACE);
        near(&area(moved), &[0.825, 0.65, 0.1, 0.2]);
        let far = old.dragged(None, [0.0, 0.0], [9.0, 9.0], &SPACE);
        near(&area(far), &[0.9, 0.8, 0.1, 0.2]);
        // The top left corner cannot pass the others, and the right edge only moves sideways.
        let small = old.dragged(Some(0), [0.0, 0.0], [9.0, 9.0], &SPACE);
        near(&area(small), &[0.79, 0.59, 0.01, 0.01]);
        let wide = old.dragged(Some(5), [0.0, 0.0], [0.4, 0.9], &SPACE);
        near(&area(wide), &[0.7, 0.4, 0.2, 0.2]);
    }

    #[test]
    fn a_mask_that_follows_something_is_moved_everywhere() {
        let mut shape = mask([0.0, 0.0, 1.0, 1.0]);
        let seen = |time, y| crate::find::Seen {
            time,
            area: [0.6, y, 0.1, 0.1],
        };
        if let Shape::Mask { track, .. } = &mut shape {
            *track = Arc::new(vec![seen(0.0, 0.2), seen(1.0, 0.2), seen(1.1, 0.5)]);
        }
        let area = |shape: &Shape, time| match shape.at(time) {
            Shape::Mask { area, .. } => area,
            _ => unreachable!(),
        };
        near(&area(&shape, 0.5), &[0.6, 0.2, 0.1, 0.1]);
        // On its way, all of the way is hidden.
        near(&area(&shape, 1.05), &[0.6, 0.2, 0.1, 0.4]);
        near(&area(&shape, 9.0), &[0.6, 0.5, 0.1, 0.1]);
        let moved = shape.at(0.5).dragged(None, [0.2, 0.2], [0.4, 0.4], &SPACE);
        near(&area(&moved, 0.5), &[0.65, 0.3, 0.1, 0.1]);
        near(&area(&moved, 9.0), &[0.65, 0.6, 0.1, 0.1]);
    }

    #[test]
    fn a_picture_keeps_its_shape_and_the_corner_opposite() {
        let old = picture([0.5, 0.5]);
        let before = old.handles(&SPACE);
        for (corner, hold) in HOLDS[..4].iter().enumerate() {
            let to = [hold[0] * 0.05, 0.0];
            let new = old.dragged(Some(corner), [0.0, 0.0], to, &SPACE);
            let after = new.handles(&SPACE);
            let other = (corner + 2) % 4;
            near(&after[other], &before[other]);
            // 200 pixels wide before. A drag of 50 to the side is 40 along the diagonal.
            near(&[(after[1][0] - after[0][0]) * 1000.0], &[240.0]);
            near(&[(after[3][1] - after[0][1]) * 500.0], &[120.0]);
            let inwards = [-to[0], 0.0];
            let small = old.dragged(Some(corner), [0.0, 0.0], inwards, &SPACE);
            let after = small.handles(&SPACE);
            near(&[(after[1][0] - after[0][0]) * 1000.0], &[160.0]);
        }
    }

    #[test]
    fn an_arrow_is_held_at_its_ends() {
        let old = arrow([0.7, 0.5], [0.8, 0.5]);
        let ends = old.handles(&SPACE);
        near(&ends[0], &[0.3, 0.5]);
        near(&ends[1], &[0.7, 0.5]);
        let new = old.dragged(Some(1), ends[1], [0.7, 0.9], &SPACE);
        near(&new.handles(&SPACE)[0], &ends[0]);
        near(&new.handles(&SPACE)[1], &[0.7, 0.9]);
    }

    #[test]
    fn the_mark_in_front_is_found() {
        let mark = |start, end, shape| Mark { start, end, shape };
        let marks = [
            mark(0.0, 2.0, picture([0.5, 0.5])),
            mark(0.0, 2.0, arrow([0.7, 0.5], [0.8, 0.5])),
            mark(0.0, 9.0, mask([0.5, 0.0, 0.5, 1.0])),
        ];
        let at = |time, point| mark_at(&marks, time, point, &SPACE);
        assert_eq!(at(1.0, [0.5, 0.5]), Some(0));
        assert_eq!(at(1.0, [0.65, 0.5]), Some(1));
        assert_eq!(at(1.0, [0.65, 0.9]), Some(2));
        assert_eq!(at(3.0, [0.5, 0.5]), Some(2), "the others are gone");
        assert_eq!(at(9.0, [0.5, 0.5]), None);
    }
}
