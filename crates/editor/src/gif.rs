//! Writes GIF files one picture at a time. Image I/O would keep all of them in memory until the end.
//!
//! A GIF can only show 256 colors per picture, but every picture may have its own, and may leave
//! out whatever has not changed since the last one.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use gif::{DisposalMethod, Encoder, EncodingError, Frame, Repeat};

/// The last color stands for what has not changed.
const UNCHANGED: u8 = 255;
const MAX_COLORS: usize = 255;
/// Differences up to this are noise of the video, and stay as they were.
const NOISE: u8 = 4;
/// Colors are counted in groups: 5 bits of red and blue, 6 bits of green.
const GROUPS: usize = 1 << 16;
const UNKNOWN: u16 = u16::MAX;
/// Spreads two colors evenly where neither is right.
const PATTERN: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

type Rgb = [u8; 3];

/// A picture in memory, with blue, green, red and an unused byte for each pixel.
#[derive(Clone, Copy)]
pub struct Pixels<'a> {
    pub bytes: &'a [u8],
    /// From one row to the next.
    pub row: usize,
}

impl Pixels<'_> {
    fn row(&self, y: usize, width: usize) -> &[[u8; 4]] {
        self.bytes[y * self.row..][..width * 4].as_chunks().0
    }
}

fn group([r, g, b]: Rgb) -> usize {
    usize::from(r >> 3) << 11 | usize::from(g >> 2) << 5 | usize::from(b >> 3)
}

fn differs(a: Rgb, b: Rgb) -> bool {
    a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > NOISE)
}

/// How often the colors of a group are used, and their sum.
#[derive(Clone, Copy, Default)]
struct Count {
    number: u32,
    sum: [u32; 3],
}

impl Count {
    fn color(&self) -> Rgb {
        self.sum.map(|sum| (sum / self.number.max(1)) as u8)
    }
}

/// The colors of one picture.
struct Palette {
    counts: Vec<Count>,
    colors: Vec<Rgb>,
    /// The best color for each group, once it is known.
    nearest: Vec<u16>,
}

impl Palette {
    fn new() -> Self {
        Self {
            counts: vec![Count::default(); GROUPS],
            colors: Vec::with_capacity(MAX_COLORS),
            nearest: vec![UNKNOWN; GROUPS],
        }
    }

    fn count(&mut self, color: Rgb) {
        let count = &mut self.counts[group(color)];
        count.number += 1;
        for (sum, value) in count.sum.iter_mut().zip(color) {
            *sum += u32::from(value);
        }
    }

    /// Chooses the colors by halving the box of colors that is the worst fit, again and again.
    fn choose(&mut self) {
        self.colors.clear();
        self.nearest.fill(UNKNOWN);
        let mut used: Vec<(Rgb, u16)> = (0..GROUPS)
            .filter(|&group| self.counts[group].number > 0)
            .map(|group| (self.counts[group].color(), group as u16))
            .collect();
        let mut boxes = vec![(0, used.len(), self.spread(&used))];
        while boxes.len() < MAX_COLORS {
            let worst = (0..boxes.len()).max_by(|&a, &b| boxes[a].2.1.total_cmp(&boxes[b].2.1));
            let Some(worst) = worst.filter(|&worst| boxes[worst].2.1 > 0.0) else {
                break;
            };
            let (from, to, (channel, _)) = boxes[worst];
            let part = &mut used[from..to];
            part.sort_unstable_by_key(|(color, _)| color[channel]);
            let number = |(_, group): &(Rgb, u16)| u64::from(self.counts[*group as usize].number);
            let half = part.iter().map(number).sum::<u64>() / 2;
            let mut sum = 0;
            let middle = part.iter().position(|entry| {
                sum += number(entry);
                sum > half
            });
            // Both halves need at least one color.
            let middle = from + middle.unwrap_or_default().clamp(1, part.len() - 1);
            boxes[worst] = (from, middle, self.spread(&used[from..middle]));
            boxes.push((middle, to, self.spread(&used[middle..to])));
        }
        for (index, (from, to, _)) in boxes.into_iter().enumerate() {
            let mut sum = [0_u64; 3];
            let mut number = 0;
            for (_, group) in &used[from..to] {
                let count = self.counts[*group as usize];
                number += u64::from(count.number);
                for (sum, value) in sum.iter_mut().zip(count.sum) {
                    *sum += u64::from(value);
                }
                self.nearest[*group as usize] = index as u16;
            }
            self.colors.push(sum.map(|sum| (sum / number.max(1)) as u8));
        }
        for (_, group) in used {
            self.counts[group as usize] = Count::default();
        }
    }

    /// The channel in which `colors` differ the most, and how much a split would help.
    fn spread(&self, colors: &[(Rgb, u16)]) -> (usize, f32) {
        let range = |channel: usize| {
            let values = colors.iter().map(|(color, _)| color[channel]);
            let (min, max) = values.fold((255, 0), |(min, max), v| (v.min(min), v.max(max)));
            max - min.min(max)
        };
        let ranges = [range(0), range(1), range(2)];
        let channel = (0..3).max_by_key(|&i| ranges[i]).unwrap_or_default();
        let number: u64 = colors
            .iter()
            .map(|(_, group)| u64::from(self.counts[*group as usize].number))
            .sum();
        // Large areas count more, but not so much that small details lose their color.
        (channel, f32::from(ranges[channel]) * (number as f32).sqrt())
    }

    fn nearest(&mut self, color: Rgb) -> u8 {
        let group = group(color);
        if self.nearest[group] == UNKNOWN {
            let distance = |other: &Rgb| -> i32 {
                let part = |i: usize| i32::from(other[i]) - i32::from(color[i]);
                (0..3).map(|i| part(i) * part(i)).sum()
            };
            let best = (0..self.colors.len()).min_by_key(|&i| distance(&self.colors[i]));
            self.nearest[group] = best.unwrap_or_default() as u16;
        }
        self.nearest[group] as u8
    }

    /// The color for a pixel. If none is close, neighbors get different ones that are right
    /// together.
    fn at(&mut self, color: Rgb, x: usize, y: usize) -> u8 {
        let best = self.nearest(color);
        let got = self.colors[usize::from(best)];
        if color.iter().zip(got).all(|(a, b)| a.abs_diff(b) <= 1) {
            return best;
        }
        let part = i32::from(PATTERN[y % 4][x % 4]);
        let mut wanted = color;
        for (wanted, got) in wanted.iter_mut().zip(got) {
            let value = i32::from(*wanted);
            *wanted = (value + (value - i32::from(got)) * part / 8).clamp(0, 255) as u8;
        }
        self.nearest(wanted)
    }
}

pub struct Gif<W: Write> {
    encoder: Encoder<W>,
    width: usize,
    height: usize,
    /// Hundredths of a second for each picture.
    delay: u16,
    /// What is on screen now.
    shown: Vec<Rgb>,
    palette: Palette,
    /// Written once it is known how long it stays.
    waiting: Option<Frame<'static>>,
}

fn io_error(error: EncodingError) -> io::Error {
    match error {
        EncodingError::Io(error) => error,
        error => io::Error::other(error.to_string()),
    }
}

impl Gif<BufWriter<File>> {
    pub fn create(path: &Path, size: (u32, u32), fps: u32, repeats: bool) -> io::Result<Self> {
        Self::new(BufWriter::new(File::create_new(path)?), size, fps, repeats)
    }
}

impl<W: Write> Gif<W> {
    fn new(to: W, (width, height): (u32, u32), fps: u32, repeats: bool) -> io::Result<Self> {
        let too_large = |_| io::Error::other("a GIF cannot be this large");
        let size = (
            u16::try_from(width).map_err(too_large)?,
            u16::try_from(height).map_err(too_large)?,
        );
        let mut encoder = Encoder::new(to, size.0, size.1, &[]).map_err(io_error)?;
        if repeats {
            encoder.set_repeat(Repeat::Infinite).map_err(io_error)?;
        }
        Ok(Self {
            encoder,
            width: width as usize,
            height: height as usize,
            delay: (100 / fps.max(1)) as u16,
            shown: Vec::new(),
            palette: Palette::new(),
            waiting: None,
        })
    }

    pub fn add(&mut self, pixels: Pixels) -> io::Result<()> {
        let width = self.width;
        let is_first = self.shown.is_empty();
        self.shown.resize(width * self.height, [0; 3]);
        // The smallest area with all changes.
        let (mut left, mut right, mut top, mut bottom) = (width, 0, self.height, 0);
        for y in 0..self.height {
            let shown = &self.shown[y * width..][..width];
            for (x, (&[b, g, r, _], shown)) in pixels.row(y, width).iter().zip(shown).enumerate() {
                if is_first || differs([r, g, b], *shown) {
                    self.palette.count([r, g, b]);
                    (left, right) = (left.min(x), right.max(x + 1));
                    (top, bottom) = (top.min(y), y + 1);
                }
            }
        }
        if bottom == 0 {
            if let Some(frame) = &mut self.waiting {
                frame.delay = frame.delay.saturating_add(self.delay);
            }
            return Ok(());
        }
        self.palette.choose();
        let mut indices = Vec::with_capacity((right - left) * (bottom - top));
        for y in top..bottom {
            let row = &pixels.row(y, width)[left..right];
            let shown = &mut self.shown[y * width..][left..right];
            for (i, (&[b, g, r, _], shown)) in row.iter().zip(shown).enumerate() {
                let color = [r, g, b];
                if is_first || differs(color, *shown) {
                    *shown = color;
                    indices.push(self.palette.at(color, left + i, y));
                } else {
                    indices.push(UNCHANGED);
                }
            }
        }
        let mut colors = self.palette.colors.clone();
        colors.resize(MAX_COLORS + 1, [0; 3]);
        let next = Frame {
            delay: self.delay,
            dispose: DisposalMethod::Keep,
            transparent: Some(UNCHANGED),
            left: left as u16,
            top: top as u16,
            width: (right - left) as u16,
            height: (bottom - top) as u16,
            palette: Some(colors.into_flattened()),
            buffer: indices.into(),
            ..Frame::default()
        };
        self.write(Some(next))
    }

    fn write(&mut self, next: Option<Frame<'static>>) -> io::Result<()> {
        match std::mem::replace(&mut self.waiting, next) {
            Some(frame) => self.encoder.write_frame(&frame).map_err(io_error),
            None => Ok(()),
        }
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.write(None)?;
        self.encoder.into_inner().map_err(io_error)?.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (64, 48);

    /// Reads a GIF again: the pictures as they are seen, with their delay.
    fn read(bytes: &[u8]) -> Vec<(Vec<Rgb>, u16)> {
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = options.read_info(bytes).unwrap();
        let mut screen = vec![[0; 3]; (SIZE.0 * SIZE.1) as usize];
        let mut pictures = Vec::new();
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            for (i, pixel) in frame.buffer.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i % frame.width as usize, i / frame.width as usize);
                if pixel[3] > 0 {
                    let place = (y + frame.top as usize) * SIZE.0 as usize + x;
                    screen[place + frame.left as usize] = [pixel[0], pixel[1], pixel[2]];
                }
            }
            pictures.push((screen.clone(), frame.delay));
        }
        pictures
    }

    fn picture(color: impl Fn(u32, u32) -> Rgb) -> Vec<u8> {
        let places = (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y)));
        places
            .flat_map(|(x, y)| {
                let [r, g, b] = color(x, y);
                [b, g, r, 255]
            })
            .collect()
    }

    fn write(pictures: &[Vec<u8>]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut gif = Gif::new(&mut file, SIZE, 20, true).unwrap();
        for bytes in pictures {
            let row = SIZE.0 as usize * 4;
            gif.add(Pixels { bytes, row }).unwrap();
        }
        gif.finish().unwrap();
        file
    }

    #[test]
    fn few_colors_stay_exact_and_only_changes_are_written() {
        let plain = |x, y| {
            if (x / 8 + y / 8) % 2 == 0 {
                [250, 250, 252]
            } else {
                [20, 90, 200]
            }
        };
        let changed = |x, y| {
            if x < 5 && y > 40 {
                [255, 0, 0]
            } else {
                plain(x, y)
            }
        };
        let (first, second) = (picture(plain), picture(changed));
        let read = read(&write(&[first.clone(), first.clone(), first, second]));
        // The three that are the same became one that stays three times as long.
        let delays: Vec<_> = read.iter().map(|(_, delay)| *delay).collect();
        assert_eq!(delays, [15, 5]);
        for (i, color) in read[1].0.iter().enumerate() {
            assert_eq!(*color, changed(i as u32 % SIZE.0, i as u32 / SIZE.0));
        }
    }

    #[test]
    fn many_colors_stay_close() {
        let color = |x: u32, y: u32| [(x * 4) as u8, (y * 5) as u8, (255 - x * 2 - y) as u8];
        let read = read(&write(&[picture(color)]));
        for (i, got) in read[0].0.iter().enumerate() {
            let wanted = color(i as u32 % SIZE.0, i as u32 / SIZE.0);
            let is_close = got.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) < 40);
            assert!(is_close, "{got:?} instead of {wanted:?}");
        }
    }
}
