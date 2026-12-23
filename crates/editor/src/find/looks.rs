//! Finds a piece of a picture again in other pictures by its pixels, wherever it is now and even
//! if only a part of it can be seen.
//!
//! A rough search compares a few points of a small picture with everything. The pixels of the
//! large picture then decide.

/// The brightness of an upright picture.
#[derive(Clone, Copy)]
pub struct Luma<'a> {
    pub bytes: &'a [u8],
    /// From one row to the next.
    pub row: usize,
    pub width: usize,
    pub height: usize,
}

/// A rectangle in pixels of the large picture. The right and bottom are not a part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn size(&self) -> i64 {
        i64::from(self.width().max(0)) * i64::from(self.height().max(0))
    }

    pub fn is_empty(&self) -> bool {
        self.size() == 0
    }

    pub fn grown(&self, by: i32) -> Self {
        Self {
            left: self.left - by,
            top: self.top - by,
            right: self.right + by,
            bottom: self.bottom + by,
        }
    }

    pub fn around(&self, other: &Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// Has no size if they do not touch.
    pub fn shared(&self, other: &Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    pub fn moved(&self, x: i32, y: i32) -> Self {
        Self {
            left: self.left + x,
            top: self.top + y,
            right: self.right + x,
            bottom: self.bottom + y,
        }
    }

    /// How much of the smaller one is also in the other one, from 0 to 1.
    pub fn overlap(&self, other: &Self) -> f32 {
        let least = self.size().min(other.size()).max(1);
        self.shared(other).size() as f32 / least as f32
    }

    /// Twice the way from middle to middle, first to the side and then up or down.
    pub fn distance(&self, other: &Self) -> i32 {
        let x = self.left + self.right - other.left - other.right;
        let y = self.top + self.bottom - other.top - other.bottom;
        x.abs() + y.abs()
    }
}

/// The longer side of a small picture is at least this long.
const SMALL_SIDE: usize = 960;
/// The side of the squares in which small pictures are compared.
const TILE: usize = 8;
/// The mean difference that makes a square another one. Compressing a video changes less.
const CHANGE: u32 = 3;
/// The least difference between two sides that is an edge, times 4.
const EDGE: i16 = 28;

/// To the right, to the left, down and up.
const DIRECTIONS: usize = 4;
const DOWN: usize = 2;

/// A small version of a picture, and where its edges are.
#[derive(Clone)]
pub struct Small {
    /// How many pixels of the large picture become one.
    pub step: usize,
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    /// For each row, a row of bits for each direction in which it gets lighter.
    edges: Vec<u64>,
    /// Whether there is any edge in these rows of bits.
    has_edges: Vec<bool>,
}

impl Small {
    pub fn new(width: usize, height: usize) -> Self {
        let step = (width.max(height) / SMALL_SIDE).clamp(1, 8);
        let (width, height) = (width / step, height / step);
        Self {
            step,
            width,
            height,
            pixels: vec![0; width * height],
            edges: vec![0; width.div_ceil(64) * DIRECTIONS * height],
            has_edges: vec![false; DIRECTIONS * height],
        }
    }

    pub fn draw(&mut self, picture: &Luma) {
        match self.step {
            1 => self.shrink::<1>(picture),
            2 => self.shrink::<2>(picture),
            3 => self.shrink::<3>(picture),
            4 => self.shrink::<4>(picture),
            5 => self.shrink::<5>(picture),
            6 => self.shrink::<6>(picture),
            7 => self.shrink::<7>(picture),
            _ => self.shrink::<8>(picture),
        }
    }

    /// The compiler makes this fast if it knows the step.
    fn shrink<const STEP: usize>(&mut self, picture: &Luma) {
        let mut sums = vec![0u16; self.width];
        let count = (STEP * STEP) as u16;
        for (y, pixels) in self.pixels.chunks_exact_mut(self.width).enumerate() {
            sums.fill(0);
            for row in picture.bytes[y * STEP * picture.row..]
                .chunks(picture.row)
                .take(STEP)
            {
                let (blocks, _) = row[..self.width * STEP].as_chunks::<STEP>();
                for (sum, block) in sums.iter_mut().zip(blocks) {
                    *sum += block.iter().map(|pixel| u16::from(*pixel)).sum::<u16>();
                }
            }
            for (pixel, sum) in pixels.iter_mut().zip(&sums) {
                *pixel = (sum / count) as u8;
            }
        }
    }

    /// Whether nothing can be seen that was not already in `other`.
    pub fn is_like(&self, other: &Self) -> bool {
        self.changes(other).next().is_none()
    }

    /// Everything that is not the same in both.
    pub fn changed(&self, other: &Self) -> Option<Area> {
        self.changes(other).reduce(|all, one| all.around(&one))
    }

    /// The changed part of each row of squares, from top to bottom.
    pub fn changes(&self, other: &Self) -> impl Iterator<Item = Area> {
        let rows = self.pixels.chunks(self.width * TILE);
        let others = other.pixels.chunks(self.width * TILE);
        let mut sums = vec![0u32; self.width.div_ceil(TILE)];
        rows.zip(others).enumerate().filter_map(move |(y, (a, b))| {
            if a == b {
                return None;
            }
            sums.fill(0);
            for (a, b) in a.chunks(self.width).zip(b.chunks(self.width)) {
                for ((sum, a), b) in sums.iter_mut().zip(a.chunks(TILE)).zip(b.chunks(TILE)) {
                    let differences = a.iter().zip(b).map(|(a, b)| u32::from(a.abs_diff(*b)));
                    *sum += differences.sum::<u32>();
                }
            }
            let is_changed = |sum: &u32| *sum >= CHANGE * (TILE * TILE) as u32;
            let first = sums.iter().position(is_changed)?;
            let last = sums.iter().rposition(is_changed)?;
            let side = (TILE * self.step) as i32;
            Some(Area {
                left: first as i32 * side,
                top: y as i32 * side,
                right: (last + 1) as i32 * side,
                bottom: (y + 1) as i32 * side,
            })
        })
    }

    /// Takes the pixels of `other` inside of `area`. The rest stays as it was, so that slow
    /// changes add up.
    pub fn take(&mut self, other: &Self, area: &Area) {
        let step = self.step as i32;
        let clamp = |value: i32, most: usize| (value / step).clamp(0, most as i32) as usize;
        let (left, right) = (clamp(area.left, self.width), clamp(area.right, self.width));
        // The last square may be cut off, and so are the last rows of the large picture.
        for y in clamp(area.top, self.height)..clamp(area.bottom, self.height) {
            let row = y * self.width;
            self.pixels[row + left..row + right]
                .copy_from_slice(&other.pixels[row + left..row + right]);
        }
    }

    /// How much lighter it gets to the right and to the bottom, times 4.
    fn slope(&self, x: usize, y: usize) -> (i16, i16) {
        let at = |x, y| i16::from(self.pixels[y * self.width + x]);
        let (l, r, t, b) = (x - 1, x + 1, y - 1, y + 1);
        let across = at(r, t) + 2 * at(r, y) + at(r, b) - at(l, t) - 2 * at(l, y) - at(l, b);
        let down = at(l, b) + 2 * at(x, b) + at(r, b) - at(l, t) - 2 * at(x, t) - at(r, t);
        (across, down)
    }

    /// Must come before looking for something in this picture.
    pub fn find_edges(&mut self) {
        let width = self.width;
        let words = width.div_ceil(64);
        let mut edges = vec![0u8; words * 64];
        for y in 1..self.height - 1 {
            let above = &self.pixels[(y - 1) * width..][..width];
            let here = &self.pixels[y * width..][..width];
            let below = &self.pixels[(y + 1) * width..][..width];
            let columns = above.windows(3).zip(here.windows(3)).zip(below.windows(3));
            for (edge, ((above, here), below)) in edges[1..].iter_mut().zip(columns) {
                let [a, b, c] = [0, 1, 2].map(|x| i16::from(above[x]));
                let [d, f] = [0, 2].map(|x| i16::from(here[x]));
                let [g, h, i] = [0, 1, 2].map(|x| i16::from(below[x]));
                let across = c + 2 * f + i - a - 2 * d - g;
                let down = g + 2 * h + i - a - 2 * b - c;
                *edge = u8::from(across > EDGE)
                    | u8::from(across < -EDGE) << 1
                    | u8::from(down > EDGE) << 2
                    | u8::from(down < -EDGE) << 3;
            }
            let (eights, _) = edges.as_chunks::<8>();
            let rows = &mut self.edges[y * words * DIRECTIONS..][..words * DIRECTIONS];
            for (direction, row) in rows.chunks_exact_mut(words).enumerate() {
                for (word, eights) in row.iter_mut().zip(eights.as_chunks::<8>().0) {
                    *word = eights.iter().rev().fold(0, |word, eight| {
                        // Moves the lowest bits of eight bytes together.
                        let bits = u64::from_le_bytes(*eight) >> direction & 0x0101_0101_0101_0101;
                        word << 8 | bits.wrapping_mul(0x0102_0408_1020_4080) >> 56
                    });
                }
                self.has_edges[y * DIRECTIONS + direction] = row.iter().any(|word| *word != 0);
            }
        }
    }

    /// Whether there is this kind of edge at 64 places from here to the right. The first one is
    /// the lowest bit.
    fn edges(&self, x: i32, y: i32, direction: usize) -> u64 {
        if !(0..self.height as i32).contains(&y) {
            return 0;
        }
        let words = self.width.div_ceil(64);
        let row = &self.edges[(y as usize * DIRECTIONS + direction) * words..][..words];
        let word = |at: i32| row.get(at as usize).copied().unwrap_or(0);
        let (at, shift) = (x.div_euclid(64), x.rem_euclid(64));
        // In two steps, because nothing can be moved by 64.
        word(at) >> shift | word(at + 1) << 1 << (63 - shift)
    }
}

/// An edge, from the top left of a thing in pixels of the small picture.
struct Point {
    x: i32,
    y: i32,
    direction: usize,
}

/// A part of a thing whose pixels are compared.
struct Cell {
    /// From the top left of the thing.
    area: Area,
    /// Only every so many rows are compared, because there are enough pixels.
    stride: usize,
    count: f32,
    sum: f32,
    /// How different its pixels are, times the square of their number.
    contrast: f32,
}

/// Where something is, and how much of it can be seen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub area: Area,
    /// Zero if all of it can be seen, or else the height or width of what can.
    pub rest: i32,
    /// Whether there is something else to the left or right where the rest should be. It may be
    /// hidden by that, but it may also be another text that only starts or ends in the same way.
    pub is_other: bool,
}

/// What something looks like, together with what is around it.
pub struct Look {
    width: i32,
    height: i32,
    /// The pixels, and where the thing begins in them.
    patch: Vec<u8>,
    patch_width: i32,
    around: [i32; 2],
    /// Where it was within a pixel of the small picture.
    offset: [i32; 2],
    /// The halves: top, bottom, left and right. Then what is above and below.
    points: [Vec<Point>; 6],
    cells: Vec<Cell>,
    above: Vec<Cell>,
    below: Vec<Cell>,
    /// Very low rows of the thing, from top to bottom.
    slices: Vec<Cell>,
    /// Its left end, which is all that there is of a text while it is written.
    begin: Vec<Cell>,
    /// This many cells are enough to know it.
    least: usize,
}

/// How many points are compared of each quarter, across and down.
const POINTS: [i32; 2] = [6, 2];
/// Fewer points could be anywhere.
const LEAST_POINTS: usize = 8;
/// One of so many points may be another one.
const WRONG_POINTS: usize = 8;
/// How similar pixels must be, from -1 to 1, whatever the brightness and contrast.
const SAME_PIXELS: f32 = 0.7;
/// The same for a few low rows of something whose place is already known.
const SAME_SLICE: f32 = 0.6;
/// So many low rows are looked at when only an edge of something may be seen.
const SLICE: i32 = 2;
/// No more places than this are compared exactly, first of those where a part of the thing seems to
/// be, and then of those where only what is around it seems to be.
const MOST_CANDIDATES: [usize; 2] = [12, 6];
/// So many cells are enough to say where exactly something is.
const PROBES: usize = 8;
/// What the points say about a place: that a part of the thing is there, or what is above or below.
const PART: u8 = 1;
const ABOVE: u8 = 2;
const BELOW: u8 = 4;

impl Look {
    /// Remembers what is at `area`. Nothing if it is only a flat color.
    ///
    /// The edges of `small` must be known. `is_picky` is for things that are easily mistaken, so
    /// that a small part is not enough.
    pub fn new(picture: &Luma, small: &Small, area: &Area, is_picky: bool) -> Option<Self> {
        if area.is_empty() {
            return None;
        }
        let (width, height) = (area.width(), area.height());
        let reach = (width.min(height) * 5 / 2).clamp(24, 160);
        let whole = Area {
            left: 0,
            top: 0,
            right: picture.width as i32,
            bottom: picture.height as i32,
        };
        let wide = area.grown(reach).shared(&whole);
        let mut patch = Vec::with_capacity(wide.size() as usize);
        for y in wide.top..wide.bottom {
            let row = y as usize * picture.row;
            patch.extend_from_slice(
                &picture.bytes[row + wide.left as usize..row + wide.right as usize],
            );
        }

        let step = small.step as i32;
        let (left, top) = (area.left / step, area.top / step);
        let (right, bottom) = ((area.right - 1) / step + 1, (area.bottom - 1) / step + 1);
        let (middle, center) = ((left + right) / 2, (top + bottom) / 2);
        let points = |left, top, right, bottom, [across, down]: [i32; 2]| {
            let mut points = Vec::new();
            for number in 0..across * down {
                let (x, y) = (number % across, number / across);
                let part = |from, to, at, count| from + (to - from) * at / count;
                points.extend(strongest(
                    small,
                    part(left, right, x, across)..part(left, right, x + 1, across),
                    part(top, bottom, y, down)..part(top, bottom, y + 1, down),
                    [area.left / step, area.top / step],
                ));
            }
            // Lines go on to the left and the right, so they do not say where something is.
            let across = points.iter().filter(|point| point.direction < DOWN).count();
            if across >= LEAST_POINTS {
                points.retain(|point| point.direction < DOWN);
            }
            points
        };
        let [near, far] = [wide.left / step, wide.right / step];
        let context = [POINTS[0] * 2, POINTS[1]];
        let mut points = [
            points(left, top, right, center, context),
            points(left, center, right, bottom, context),
            points(left, top, middle, bottom, [POINTS[0], POINTS[1] * 2]),
            points(middle, top, right, bottom, [POINTS[0], POINTS[1] * 2]),
            points(near, wide.top / step, far, top - 1, context),
            points(near, bottom + 1, far, wide.bottom / step, context),
        ];
        for around in &mut points[4..] {
            around.retain(|point| point.direction < DOWN);
        }

        let mut look = Self {
            width,
            height,
            patch,
            patch_width: wide.width(),
            around: [area.left - wide.left, area.top - wide.top],
            offset: [area.left % step, area.top % step],
            points,
            cells: Vec::new(),
            above: Vec::new(),
            below: Vec::new(),
            slices: Vec::new(),
            begin: Vec::new(),
            least: 0,
        };
        let thing = Area {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let columns = |width: i32| (width / height).clamp(4, 24);
        let outer = wide.moved(-area.left, -area.top);
        look.cells = look.cut(&thing, columns(width), 4);
        look.above = look.cut(&Area { bottom: 0, ..outer }, columns(outer.width()), 2);
        look.below = look.cut(
            &Area {
                top: height,
                ..outer
            },
            columns(outer.width()),
            2,
        );
        // Without the sides, because there may be the edge of something that does not move.
        let side = (height / 2).min(width / 4);
        let middle = Area {
            left: side,
            right: width - side,
            ..thing
        };
        look.slices = look.cut(&middle, 1, height / SLICE);
        look.slices.sort_by_key(|slice| slice.area.top);
        let end = Area {
            right: width.min(height / 2),
            ..thing
        };
        // The same, or only a line.
        let upper = Area {
            bottom: height / 2,
            ..end
        };
        let lower = (area.left, area.top + height / 4);
        let mut halves = look.cut(&upper, 1, 1).into_iter();
        if !halves.any(|half| look.likeness(picture, &half, lower) > SAME_PIXELS) {
            look.begin = look.cut(&end, 1, 1);
        }
        let has_points = look.points[..4]
            .iter()
            .any(|half| half.len() >= LEAST_POINTS);
        if !has_points || look.cells.len() < 2 {
            return None;
        }
        let usual = look.cells.len() * 2 / 5;
        look.least = if is_picky {
            // About five letters, or twice as many that are cut in half.
            let cell = thing.size() / i64::from(columns(width) * 4);
            let letters = 2 * i64::from(height) * i64::from(height) / cell.max(1);
            usual.max(letters as usize)
        } else {
            usual
        };
        look.least = look.least.clamp(1, look.whole());
        Some(look)
    }

    /// Cuts a part into cells, and leaves out the flat ones, which could be anywhere.
    fn cut(&self, area: &Area, columns: i32, rows: i32) -> Vec<Cell> {
        let mut cells = Vec::new();
        for number in 0..columns * rows {
            let (x, y) = (number % columns, number / columns);
            let part = |from, size, at, count| from + size * at / count;
            let area = Area {
                left: part(area.left, area.width(), x, columns),
                top: part(area.top, area.height(), y, rows),
                right: part(area.left, area.width(), x + 1, columns),
                bottom: part(area.top, area.height(), y + 1, rows),
            };
            if area.size() < 8 {
                continue;
            }
            // Enough to be sure, and sums that fit.
            let stride = (area.size() / 256 + 1).min(i64::from(area.height())) as usize;
            let (mut count, mut sum, mut squares) = (0.0, 0.0, 0.0);
            for row in self.rows(&area).step_by(stride) {
                count += row.len() as f32;
                sum += row.iter().map(|pixel| u32::from(*pixel)).sum::<u32>() as f32;
                let square = |pixel: &u8| u32::from(*pixel) * u32::from(*pixel);
                squares += row.iter().map(square).sum::<u32>() as f32;
            }
            cells.push(Cell {
                area,
                stride,
                count,
                sum,
                contrast: squares * count - sum * sum,
            });
        }
        let variance = |cell: &Cell| cell.contrast / (cell.count * cell.count);
        let most = cells.iter().map(variance).fold(0.0, f32::max);
        // Four levels are more than what compressing a video changes.
        cells.retain(|cell| variance(cell) > (most * 0.01).max(16.0));
        // The best ones of each quarter come first, because they alone say where it is.
        cells.sort_by(|a, b| variance(b).total_cmp(&variance(a)));
        let mut counts = [0; 4];
        cells.sort_by_cached_key(|cell| {
            let is_right = cell.area.left + cell.area.right > area.left + area.right;
            let is_low = cell.area.top + cell.area.bottom > area.top + area.bottom;
            let quarter = usize::from(is_right) + 2 * usize::from(is_low);
            counts[quarter] += 1;
            counts[quarter]
        });
        cells
    }

    fn rows(&self, area: &Area) -> impl Iterator<Item = &[u8]> {
        let row = self.patch_width as usize;
        let left = (area.left + self.around[0]) as usize;
        let start = (area.top + self.around[1]) as usize * row + left;
        let width = area.width() as usize;
        let count = area.height() as usize;
        self.patch[start..]
            .chunks(row)
            .take(count)
            .map(move |row| &row[..width])
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    /// So many cells are the whole thing. A pointer may be over the others.
    fn whole(&self) -> usize {
        (self.cells.len() * 4).div_ceil(5)
    }

    /// Everywhere in the picture where it can be seen, if it touches `changed` there. The edges
    /// of `small` must be known.
    pub fn places(&self, picture: &Luma, small: &Small, changed: &Area) -> Vec<Place> {
        let step = small.step as i32;
        let mut found: Vec<(usize, Place)> = Vec::new();
        for ((x, y), hits) in self.candidates(small, changed) {
            let (x, y) = (x * step + self.offset[0], y * step + self.offset[1]);
            let area = self.area((x, y));
            let is_whole =
                |(_, place): &(usize, Place)| place.rest == 0 && place.area.overlap(&area) > 0.5;
            if !found.iter().any(is_whole) {
                found.extend(self.compare(picture, (x, y), hits, step.max(2)));
            }
        }
        // Something that repeats itself, like `4242 4242`, is also similar a little further on.
        found.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
        let mut places: Vec<Place> = Vec::new();
        for (_, place) in found {
            if places
                .iter()
                .all(|better| better.area.overlap(&place.area) < 0.2)
            {
                places.push(place);
            }
        }
        places
    }

    /// Where all of it is if its top left is here.
    fn area(&self, (left, top): (i32, i32)) -> Area {
        Area {
            left,
            top,
            right: left + self.width,
            bottom: top + self.height,
        }
    }

    /// Where it could be, in pixels of the small picture, with the best first, and what says so.
    fn candidates(&self, small: &Small, changed: &Area) -> Vec<((i32, i32), u8)> {
        let step = small.step as i32;
        let (width, height) = (small.width as i32, small.height as i32);
        let range = |from: i32, to: i32, size: i32, most: i32| {
            let size = size / step + 1;
            (from / step - size).max(1 - size)..(to / step + 1).min(most)
        };
        let xs = range(changed.left, changed.right, self.width, width);
        let ys = range(changed.top, changed.bottom, self.height, height);
        let mut found = Vec::new();
        for y in ys {
            // Most rows are too empty.
            let halves = self.points.each_ref().map(|half| {
                let is_wrong = |point: &&Point| {
                    let row = (y + point.y) * DIRECTIONS as i32 + point.direction as i32;
                    !small
                        .has_edges
                        .get(row as usize)
                        .is_some_and(|has_edges| *has_edges)
                };
                let is_possible = half.len() >= LEAST_POINTS
                    && half.iter().filter(is_wrong).count() <= wrong_points(half);
                if is_possible { &half[..] } else { &[] }
            });
            if halves.iter().all(|half| half.is_empty()) {
                continue;
            }
            for x in xs.clone().step_by(64) {
                let hits = halves.map(|half| alike(half, small, x, y));
                let mut all = hits.iter().fold(0, |all, hits| all | hits);
                while all != 0 {
                    let place = all.trailing_zeros() as i32;
                    all &= all - 1;
                    if x + place >= xs.end {
                        break;
                    }
                    let is_hit = hits.map(|hits| hits >> place & 1 != 0);
                    let hit = (u8::from(is_hit[..4].contains(&true)) * PART)
                        | (u8::from(is_hit[4]) * ABOVE)
                        | (u8::from(is_hit[5]) * BELOW);
                    let place = (x + place, y);
                    let is_same = |point: &&Point| {
                        let (x, y) = (place.0 + point.x, place.1 + point.y);
                        small.edges(x, y, point.direction) & 1 != 0
                    };
                    let score = self.points.iter().flatten().filter(is_same).count();
                    found.push((score, place, hit));
                }
            }
        }
        found.sort_by_key(|(score, ..)| std::cmp::Reverse(*score));
        let mut best: Vec<((i32, i32), u8)> = Vec::new();
        let mut counts = [0; 2];
        for (_, (x, y), hit) in found {
            // Comparing exactly also looks at the pixels around it.
            let is_near =
                |((a, b), _): &&mut ((i32, i32), u8)| (*a - x).abs() < 2 && (*b - y).abs() < 2;
            if let Some((_, hits)) = best.iter_mut().find(is_near) {
                *hits |= hit;
                continue;
            }
            // Many texts may have a part that is the same.
            let reason = usize::from(hit & PART == 0);
            if counts[reason] < MOST_CANDIDATES[reason] {
                counts[reason] += 1;
                best.push(((x, y), hit));
            }
        }
        best
    }

    /// Looks closely whether it is at most `radius` pixels away from here, and how many cells
    /// are the same.
    fn compare(
        &self,
        picture: &Luma,
        at: (i32, i32),
        hits: u8,
        radius: i32,
    ) -> Option<(usize, Place)> {
        let place = |at, rest| Place {
            area: self.area(at),
            rest,
            is_other: false,
        };
        let part = (hits & PART != 0).then(|| self.align(picture, &self.cells, at, radius));
        if let Some(at) = part.flatten() {
            let (count, _) = self.alike(picture, &self.cells, at);
            if count >= self.whole() {
                return Some((count, place(at, 0)));
            }
            if count >= self.least {
                let mut place = place(at, 0);
                (place.rest, place.is_other) = self.rest(picture, at);
                return Some((count, place));
            }
        }
        // Only an edge of it can be seen, but what is next to it says where it is.
        [(ABOVE, &self.above), (BELOW, &self.below)]
            .into_iter()
            .filter(|(hit, cells)| hits & hit != 0 && cells.len() >= 4)
            .find_map(|(_, cells)| {
                let at = self.align(picture, cells, at, radius)?;
                let (count, _) = self.alike(picture, cells, at);
                if count * 4 < cells.len() * 3 {
                    return None;
                }
                let is_same = |slice: &Cell| self.likeness(picture, slice, at) > SAME_SLICE;
                // From one side on. In between, it would be something else.
                let first = self
                    .slices
                    .iter()
                    .take_while(|slice| is_same(slice))
                    .count();
                let last = self
                    .slices
                    .iter()
                    .rev()
                    .take_while(|slice| is_same(slice))
                    .count();
                let count = first.max(last) as i32;
                let is_begun = || self.begin.iter().any(is_same);
                (count > 0 || is_begun()).then(|| (0, place(at, count.max(1) * SLICE)))
            })
    }

    /// The place at most `radius` pixels away from here where the first cells are the most
    /// similar.
    fn align(
        &self,
        picture: &Luma,
        cells: &[Cell],
        (x, y): (i32, i32),
        radius: i32,
    ) -> Option<(i32, i32)> {
        let probes = &cells[..cells.len().min(PROBES)];
        // One of each quarter.
        let (first, others) = probes.split_at(probes.len().min(4));
        let mut best = (0, 0.0, (x, y));
        for down in -radius..=radius {
            for across in -radius..=radius {
                let at = (x + across, y + down);
                let (count, sum) = self.alike(picture, first, at);
                if count == 0 {
                    continue;
                }
                let (more, rest) = self.alike(picture, others, at);
                if (count + more, sum + rest) > (best.0, best.1) {
                    best = (count + more, sum + rest, at);
                }
            }
        }
        // Even if only a half can be seen, there are four.
        (best.0 * 4 >= probes.len()).then_some(best.2)
    }

    /// The height or width of what can be seen, and whether something else is next to it where the
    /// rest should be.
    fn rest(&self, picture: &Luma, at: (i32, i32)) -> (i32, bool) {
        let alike = self
            .cells
            .iter()
            .map(|cell| self.likeness(picture, cell, at));
        let alike: Vec<(&Area, f32)> = self
            .cells
            .iter()
            .map(|cell| &cell.area)
            .zip(alike)
            .collect();
        let is_same = |(_, alike): &&(&Area, f32)| *alike > SAME_PIXELS;
        let seen = alike.iter().filter(is_same).map(|(area, _)| **area);
        let Some(seen) = seen.reduce(|all, area| all.around(&area)) else {
            return (0, true);
        };
        let beside = alike
            .iter()
            .filter(|(area, _)| area.top < seen.bottom && area.bottom > seen.top);
        let missing = beside.filter(|one| !is_same(one));
        let (mut count, mut others) = (0, 0);
        for (_, alike) in missing {
            count += 1;
            others += usize::from(*alike > -1.0);
        }
        // The side on which it is cut off.
        let is_low = seen.height() * self.width < seen.width() * self.height;
        let rest = if is_low { seen.height() } else { seen.width() };
        // A pointer may be over a few of them.
        (rest, others * 3 > count && others * 8 > self.cells.len())
    }

    /// How many cells are the same when it is at this place, and how similar all of them are.
    fn alike(&self, picture: &Luma, cells: &[Cell], at: (i32, i32)) -> (usize, f32) {
        cells.iter().fold((0, 0.0), |(count, sum), cell| {
            let alike = self.likeness(picture, cell, at);
            (
                count + usize::from(alike > SAME_PIXELS),
                sum + alike.max(0.0),
            )
        })
    }

    /// How similar a cell is, from -1 to 1. It is -1 where the picture is flat or ends.
    fn likeness(&self, picture: &Luma, cell: &Cell, (x, y): (i32, i32)) -> f32 {
        let area = cell.area.moved(x, y);
        if area.left < 0
            || area.top < 0
            || area.right > picture.width as i32
            || area.bottom > picture.height as i32
        {
            return -1.0;
        }
        let start = area.top as usize * picture.row + area.left as usize;
        let rows = picture.bytes[start..].chunks(picture.row);
        let (mut sum, mut squares, mut products) = (0u32, 0u32, 0u32);
        for (ours, theirs) in self.rows(&cell.area).zip(rows).step_by(cell.stride) {
            for (a, b) in ours.iter().zip(theirs) {
                let (a, b) = (u32::from(*a), u32::from(*b));
                sum += b;
                squares += b * b;
                products += a * b;
            }
        }
        let (sum, squares, products) = (sum as f32, squares as f32, products as f32);
        let contrast = squares * cell.count - sum * sum;
        // Much less contrast is only noise.
        if contrast < cell.contrast * 0.04 {
            return -1.0;
        }
        (products * cell.count - sum * cell.sum) / (contrast * cell.contrast).sqrt()
    }
}

/// So many points may be other ones.
fn wrong_points(points: &[Point]) -> usize {
    (points.len() / WRONG_POINTS).min(2)
}

/// At which of 64 places from here to the right nearly all `points` are the same.
fn alike(points: &[Point], small: &Small, x: i32, y: i32) -> u64 {
    if points.is_empty() {
        return 0;
    }
    // The places with not more than no, one and two wrong points.
    let mut places = [u64::MAX; 3];
    let most = wrong_points(points);
    for point in points {
        let is_same = small.edges(x + point.x, y + point.y, point.direction);
        places[2] = places[2] & is_same | places[1];
        places[1] = places[1] & is_same | places[0];
        places[0] &= is_same;
        if places[most] == 0 {
            return 0;
        }
    }
    places[most]
}

/// The clearest edge in a part of the small picture, seen from `origin`.
fn strongest(
    small: &Small,
    xs: std::ops::Range<i32>,
    ys: std::ops::Range<i32>,
    origin: [i32; 2],
) -> Option<Point> {
    let xs = xs.start.max(1)..xs.end.min(small.width as i32 - 1);
    let ys = ys.start.max(1)..ys.end.min(small.height as i32 - 1);
    let slopes = ys
        .flat_map(|y| xs.clone().map(move |x| (x, y)))
        .map(|(x, y)| {
            let (across, down) = small.slope(x as usize, y as usize);
            // The top and the bottom of letters are the same in every line of text.
            let (size, edge) = if across.abs() > EDGE * 2 {
                (across, 0)
            } else {
                (down / 4, DOWN)
            };
            (size.abs(), x, y, edge + usize::from(size < 0))
        });
    let (size, x, y, direction) = slopes.max_by_key(|(size, ..)| *size)?;
    // Clear enough to stay one when it is moved by less than a pixel.
    (size > EDGE / 2).then_some(Point {
        x: x - origin[0],
        y: y - origin[1],
        direction,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 400;
    const HEIGHT: usize = 300;
    const THING: Area = Area {
        left: 0,
        top: 0,
        right: 120,
        bottom: 24,
    };

    /// Something like a line of text, which is another one for each `seed`.
    fn draw(picture: &mut [u8], at: (i32, i32), seed: u32, visible: &Area) {
        for y in 0..THING.bottom {
            for x in 0..THING.right {
                let letter = (x as u32 / 10) * 31 + seed * 977;
                let stroke = (y as u32 / 4) * 7 + (x as u32 % 10) / 3;
                let bits = letter.wrapping_mul(2_654_435_761) >> 7;
                let is_dark = x % 10 < 8 && y > 2 && y < 21 && bits >> (stroke % 24) & 1 == 1;
                let (x, y) = (x + at.0, y + at.1);
                let is_visible = x >= visible.left
                    && x < visible.right
                    && y >= visible.top
                    && y < visible.bottom;
                if is_dark && is_visible {
                    picture[y as usize * WIDTH + x as usize] = 40;
                }
            }
        }
    }

    const EVERYWHERE: Area = Area {
        left: 0,
        top: 0,
        right: WIDTH as i32,
        bottom: HEIGHT as i32,
    };

    fn luma(bytes: &[u8]) -> Luma<'_> {
        Luma {
            bytes,
            row: WIDTH,
            width: WIDTH,
            height: HEIGHT,
        }
    }

    fn small(bytes: &[u8]) -> Small {
        let mut small = Small::new(WIDTH, HEIGHT);
        small.draw(&luma(bytes));
        small.find_edges();
        small
    }

    /// A thing at 100, 100 with other lines above and below, moved down by `y`.
    fn page(y: i32, visible: &Area) -> Vec<u8> {
        let mut bytes = vec![230; WIDTH * HEIGHT];
        for line in -2..=2 {
            let place = (100, 100 + y + line * 34);
            draw(&mut bytes, place, (line + 5) as u32, visible);
        }
        bytes
    }

    fn look() -> Look {
        let bytes = page(0, &EVERYWHERE);
        let area = THING.moved(100, 100);
        Look::new(&luma(&bytes), &small(&bytes), &area, true).unwrap()
    }

    fn places(bytes: &[u8]) -> Vec<Place> {
        look().places(&luma(bytes), &small(bytes), &EVERYWHERE)
    }

    #[test]
    fn finds_what_has_moved() {
        for y in [0, 1, -50, 77] {
            let found = places(&page(y, &EVERYWHERE));
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].area, THING.moved(100, 100 + y));
            assert_eq!(found[0].rest, 0);
        }
    }

    #[test]
    fn finds_it_with_less_contrast() {
        let dim: Vec<u8> = page(9, &EVERYWHERE)
            .iter()
            .map(|pixel| pixel / 2 + 10)
            .collect();
        assert_eq!(places(&dim)[0].area, THING.moved(100, 109));
    }

    #[test]
    fn finds_what_is_partly_hidden() {
        // Less and less of it can be seen above the bottom of a scroll area at 200.
        for y in [80, 85, 88, 92, 94] {
            let visible = Area {
                bottom: 200,
                ..EVERYWHERE
            };
            let found = places(&page(y, &visible));
            assert_eq!(found.len(), 1, "{y}");
            assert_eq!(found[0].area, THING.moved(100, 100 + y));
        }
        let visible = Area {
            left: 160,
            ..EVERYWHERE
        };
        let found = places(&page(0, &visible));
        assert_eq!(found[0].area, THING.moved(100, 100));
        assert!((48..=72).contains(&found[0].rest));
    }

    #[test]
    fn does_not_find_what_is_gone() {
        let visible = Area {
            bottom: 200,
            ..EVERYWHERE
        };
        assert_eq!(places(&page(101, &visible)), []);
        assert_eq!(places(&vec![230; WIDTH * HEIGHT]), []);
        let mut other = vec![230; WIDTH * HEIGHT];
        draw(&mut other, (100, 100), 99, &EVERYWHERE);
        assert_eq!(places(&other), []);
    }

    #[test]
    fn finds_two_that_look_the_same() {
        let mut bytes = vec![230; WIDTH * HEIGHT];
        draw(&mut bytes, (20, 30), 5, &EVERYWHERE);
        draw(&mut bytes, (201, 231), 5, &EVERYWHERE);
        let mut found = places(&bytes);
        found.sort_by_key(|place| place.area.top);
        let areas: Vec<Area> = found.iter().map(|place| place.area).collect();
        assert_eq!(areas, [THING.moved(20, 30), THING.moved(201, 231)]);
    }

    #[test]
    fn does_not_remember_a_flat_color() {
        let bytes = vec![128; WIDTH * HEIGHT];
        let area = THING.moved(100, 100);
        assert!(Look::new(&luma(&bytes), &small(&bytes), &area, false).is_none());
    }

    #[test]
    fn sees_only_real_changes() {
        let before = page(0, &EVERYWHERE);
        let noisy: Vec<u8> = before
            .iter()
            .zip(0..)
            .map(|(p, i)| p + (i % 3) as u8)
            .collect();
        assert!(small(&noisy).is_like(&small(&before)));
        let mut changed = before.clone();
        draw(&mut changed, (200, 250), 1, &EVERYWHERE);
        let area = small(&changed).changed(&small(&before)).unwrap();
        assert!(area.left >= 192 && area.top >= 240 && area.bottom <= 280);
    }
}
