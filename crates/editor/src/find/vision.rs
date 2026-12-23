//! Reads text and finds faces with Apple's Vision framework. It is only loaded when it is needed,
//! because it would slow down the start of the app.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ops::Range;

use media::Reason;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_video::CVPixelBuffer;
use objc2_foundation::{NSArray, NSDictionary, NSError, NSRange, NSString};

use super::Kind;
use super::patterns;

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
}

/// Loads only what is used.
const LAZY: c_int = 1;
/// So many ways to read a line are looked at.
const READINGS: usize = 3;

/// A rectangle in the upright picture, from 0 to 1: left, top, right and bottom.
pub type Part = [f64; 4];

pub struct Vision {
    handler: &'static AnyClass,
    text: &'static AnyClass,
    faces: &'static AnyClass,
    /// How the picture must be turned, as Image I/O counts.
    orientation: u32,
}

impl Vision {
    /// `turns` are the quarter turns to the right that the pictures need.
    pub fn load(turns: u8) -> Result<Self, Reason> {
        let path = c"/System/Library/Frameworks/Vision.framework/Vision";
        // SAFETY: a framework of macOS. It is never closed.
        unsafe { dlopen(path.as_ptr(), LAZY) };
        let class = |name: &CStr| {
            AnyClass::get(name).ok_or_else(|| Reason::from("macOS cannot look for text and faces"))
        };
        Ok(Self {
            handler: class(c"VNImageRequestHandler")?,
            text: class(c"VNRecognizeTextRequest")?,
            faces: class(c"VNDetectFaceRectanglesRequest")?,
            orientation: [1, 6, 3, 8][usize::from(turns)],
        })
    }

    fn perform(&self, picture: &CVPixelBuffer, request: &AnyObject) -> Result<(), Reason> {
        // SAFETY: the types are those that Vision documents. The handler does not outlive the
        // picture.
        let result: Result<(), Retained<NSError>> = unsafe {
            let handler: Retained<AnyObject> = msg_send![
                msg_send![self.handler, alloc],
                initWithCVPixelBuffer: picture,
                orientation: self.orientation,
                options: &*NSDictionary::<NSString, AnyObject>::new(),
            ];
            let requests = NSArray::from_slice(&[request]);
            msg_send![&handler, performRequests: &*requests, error: _]
        };
        result.map_err(|error| error.localizedDescription().to_string())
    }

    /// Where the faces are.
    pub fn faces(&self, picture: &CVPixelBuffer) -> Result<Vec<Part>, Reason> {
        // SAFETY: the types are those that Vision documents.
        unsafe {
            let request: Retained<AnyObject> = msg_send![self.faces, new];
            self.perform(picture, &request)?;
            let results: Option<Retained<NSArray<AnyObject>>> = msg_send![&request, results];
            let results = results.iter().flatten();
            let whole = [0.0, 0.0, 1.0, 1.0];
            Ok(results
                .map(|face| part(msg_send![&face, boundingBox], &whole))
                .collect())
        }
    }

    /// Reads the text in a region of the picture, and returns where the pieces are that `search`
    /// finds in a line.
    pub fn texts(
        &self,
        picture: &CVPixelBuffer,
        region: &Part,
        is_english: bool,
        search: impl Fn(&str) -> Vec<(Kind, Range<usize>)>,
    ) -> Result<Vec<(Kind, Part)>, Reason> {
        let mut found = Vec::new();
        let lines = self.lines(picture, region, is_english)?;
        // A key that has several lines, and where it begins.
        let mut key: Option<Part> = None;
        for (number, line) in lines.iter().enumerate() {
            if let Some([left, _, right, _]) = key
                && line.part[0] < right
                && line.part[2] > left
            {
                found.push((Kind::Key, line.part));
                if patterns::ends_key(&line.readings[0].text) {
                    key = None;
                }
                continue;
            }
            let mut readings = line
                .readings
                .iter()
                .map(|reading| (reading, search(&reading.text)));
            let Some((reading, pieces)) = readings.find(|(_, pieces)| !pieces.is_empty()) else {
                found.extend(spaced(&lines, number, &search));
                continue;
            };
            if patterns::begins_key(&reading.text) && pieces[0].0 == Kind::Key {
                key = Some(line.part);
            }
            for (kind, piece) in pieces {
                found.push((kind, reading.part(piece, region).unwrap_or(line.part)));
            }
        }
        // What is cut off at a side is whole in the region next to it.
        let [left, _, right, _] = *region;
        let edge = (right - left) * EDGE;
        found.retain(|(_, part)| {
            (left <= 0.0 || part[0] > left + edge) && (right >= 1.0 || part[2] < right - edge)
        });
        Ok(found)
    }

    /// All lines in a region of the picture, from top to bottom.
    fn lines(
        &self,
        picture: &CVPixelBuffer,
        region: &Part,
        is_english: bool,
    ) -> Result<Vec<Line>, Reason> {
        let [left, top, right, bottom] = *region;
        // SAFETY: the types are those that Vision documents.
        let mut lines: Vec<Line> = unsafe {
            let request: Retained<AnyObject> = msg_send![self.text, new];
            // Names and keys are not in a dictionary.
            let _: () = msg_send![&request, setUsesLanguageCorrection: false];
            let _: () = msg_send![&request, setAutomaticallyDetectsLanguage: !is_english];
            let rectangle = CGRect::new(
                CGPoint::new(left, 1.0 - bottom),
                CGSize::new(right - left, bottom - top),
            );
            let _: () = msg_send![&request, setRegionOfInterest: rectangle];
            self.perform(picture, &request)?;
            let results: Option<Retained<NSArray<AnyObject>>> = msg_send![&request, results];
            let line = |line: Retained<AnyObject>| {
                let readings: Retained<NSArray<AnyObject>> =
                    msg_send![&line, topCandidates: READINGS];
                let reading = |reading: Retained<AnyObject>| {
                    let text: Retained<NSString> = msg_send![&reading, string];
                    let text = text.to_string();
                    Reading { text, reading }
                };
                Line {
                    part: part(msg_send![&line, boundingBox], region),
                    readings: readings.iter().map(reading).collect(),
                }
            };
            results.iter().flatten().map(line).collect()
        };
        // Text that is cut off is read wrongly.
        let edge = (bottom - top) * EDGE;
        lines.retain(|line| {
            let [_, from, _, to] = line.part;
            (top <= 0.0 || from > top + edge)
                && (bottom >= 1.0 || to < bottom - edge)
                && !line.readings.is_empty()
        });
        lines.sort_by(|a, b| a.part[1].total_cmp(&b.part[1]));
        Ok(lines)
    }
}

/// What is nearer than this part of a region to its edge may be cut off.
const EDGE: f64 = 0.002;

struct Line {
    part: Part,
    /// The best one comes first.
    readings: Vec<Reading>,
}

struct Reading {
    text: String,
    reading: Retained<AnyObject>,
}

impl Reading {
    /// Where a range of bytes of the text is.
    fn part(&self, range: Range<usize>, region: &Part) -> Option<Part> {
        let start = self.text[..range.start].encode_utf16().count();
        let length = self.text[range].encode_utf16().count();
        // SAFETY: the types are those that Vision documents, and the range is inside of the text.
        unsafe {
            let exact: Result<Retained<AnyObject>, Retained<NSError>> = msg_send![
                &self.reading,
                boundingBoxForRange: NSRange::new(start, length),
                error: _
            ];
            exact
                .ok()
                .map(|exact| part(msg_send![&exact, boundingBox], region))
        }
    }
}

/// Numbers with wide gaps are read as several lines that are next to each other. Returns what is
/// found if they are read as one, from line `first` on.
fn spaced(
    lines: &[Line],
    first: usize,
    search: impl Fn(&str) -> Vec<(Kind, Range<usize>)>,
) -> Option<(Kind, Part)> {
    /// A gap may be so many times as wide as a line is high, if the picture is square.
    const GAP: f64 = 1.5;
    let is_number = |line: &&Line| {
        let text = &line.readings[0].text;
        text.len() < 20 && text.chars().any(|letter| letter.is_ascii_digit())
    };
    let mut all = lines[first].part;
    let mut text = lines.get(first).filter(is_number)?.readings[0].text.clone();
    let mut last = &lines[first];
    loop {
        let height = last.part[3] - last.part[1];
        let next = lines.iter().filter(is_number).filter(|next| {
            let shared = next.part[3].min(last.part[3]) - next.part[1].max(last.part[1]);
            let gap = next.part[0] - last.part[2];
            shared > height / 2.0
                && gap > -height / 2.0
                && gap < height * GAP
                && next.part[0] > last.part[0]
        });
        last = next.min_by(|a, b| a.part[0].total_cmp(&b.part[0]))?;
        text = format!("{text} {}", last.readings[0].text);
        let part = last.part;
        all = [all[0], all[1].min(part[1]), part[2], all[3].max(part[3])];
        if let Some((kind, _)) = search(&text).into_iter().next() {
            return Some((kind, all));
        }
    }
}

/// Vision counts from the bottom left of the region that it looked at.
fn part(found: CGRect, [left, top, right, bottom]: &Part) -> Part {
    let (width, height) = (right - left, bottom - top);
    let (x, y) = (found.origin.x, 1.0 - found.origin.y - found.size.height);
    [
        left + x * width,
        top + y * height,
        left + (x + found.size.width) * width,
        top + (y + found.size.height) * height,
    ]
}
