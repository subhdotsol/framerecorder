//! The timeline of the editor: the clips, and below them zooms, texts and sounds. All of them can
//! be dragged. It can be zoomed and scrolled.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use editor::cuts::Cuts;
use editor::scene::{Caption, Cover, Scene, Shape};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CALayer, CATransaction};

use crate::lang::t;
use crate::panel::clock;
use crate::studio::{self, Selection, Studio};
use crate::theme::{accent, grey, white};
use crate::widgets::small_symbol;

const SIDE: f64 = 18.0;
const RULER: f64 = 22.0;
/// Top and height of each row. The others are only there if something is in them.
const VIDEO: (f64, f64) = (28.0, 50.0);
const ZOOMS: (f64, f64) = (86.0, 28.0);
const ROW: f64 = 28.0;
const GAP: f64 = 6.0;
const BOTTOM: f64 = 12.0;
/// Rows for texts, arrows, pictures and masks at most. More would leave no room for the video.
const MAX_LANES: usize = 4;
/// How close to its end something is made longer or shorter instead of moved.
const EDGE: f64 = 8.0;
/// A clip is only moved after this many points, so that a click does not change anything.
const SLACK: f64 = 6.0;
/// Seconds. Shorter ones would only flash by.
const SHORTEST: f64 = 0.5;
/// Pictures of a video, over its whole length.
pub const PICTURES: usize = 40;
/// How many points a second is wide at most.
const CLOSEST: f64 = 400.0;

/// A drag of something with a start and an end.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    Start,
    End,
    /// All of it, with the distance from its start to the pointer in seconds.
    Whole(f64),
}

/// What a drag changes. Everything is meant by its number.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Time,
    Zoom(usize, Hold),
    Caption(usize, Hold),
    /// A text, an arrow, a picture or a mask.
    Overlay(Selection, Hold),
    Sound(usize, Hold),
    /// The start or the end of a clip, and what it was on the reel when the drag began.
    Trim {
        number: usize,
        is_start: bool,
        moment: f64,
    },
    /// The end of a clip, to play it faster or slower.
    Stretch(usize),
    /// A clip that goes to another place, once it has been dragged far enough.
    Move(usize),
}

/// A drag that is going on.
#[derive(Clone, Debug)]
struct Drag {
    grab: Grab,
    /// Where it began.
    from: f64,
    /// Clips as they will be. The video only changes when the button is let go.
    trial: Option<Cuts>,
    /// Where a moved clip will go: before the one with this number.
    place: Option<usize>,
    /// The scale stays the same during a drag, or things would run away from the pointer.
    scale: f64,
}

pub struct Ivars {
    drag: RefCell<Option<Drag>>,
    playhead: Retained<CALayer>,
    /// How much larger than fitting into the window, and the first second that is shown.
    zoom: Cell<f64>,
    offset: Cell<f64>,
    /// Set right after the view exists.
    height: OnceCell<Retained<NSLayoutConstraint>>,
    /// By the number of the video on the reel. Some are missing until they are made.
    pictures: RefCell<Vec<Vec<Option<Retained<NSImage>>>>>,
    /// How loud sound files are, over their whole length. Empty until it is known.
    waves: RefCell<HashMap<PathBuf, Vec<f32>>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderTracks"]
    #[ivars = Ivars]
    pub struct Tracks;

    unsafe impl NSObjectProtocol for Tracks {}

    impl Tracks {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        // A drag here must not move the window.
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            studio::with(|studio| self.draw_tracks(studio));
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let is_stretching = event.modifierFlags().contains(NSEventModifierFlags::Option);
            studio::with(|studio| self.press(studio, point, is_stretching));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            studio::with(|studio| self.pull(studio, point.x));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _: &NSEvent) {
            studio::with(|studio| self.release(studio));
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let zooms = event.modifierFlags().intersects(
                NSEventModifierFlags::Command.union(NSEventModifierFlags::Control),
            );
            studio::with(|studio| {
                if zooms {
                    self.magnify(studio, (event.scrollingDeltaY() / 60.0).exp(), point.x);
                } else {
                    let (x, y) = (event.scrollingDeltaX(), event.scrollingDeltaY());
                    let by = if x.abs() > y.abs() { x } else { y };
                    self.scroll_to(studio, self.ivars().offset.get() - by / self.scale(studio));
                }
            });
        }

        #[unsafe(method(magnifyWithEvent:))]
        fn magnify_with(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            studio::with(|studio| self.magnify(studio, 1.0 + event.magnification(), point.x));
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: `setFrameSize:` of NSView.
            unsafe { let _: () = msg_send![super(self), setFrameSize: size]; }
            self.setNeedsDisplay(true);
        }
    }
);

/// Changes a range that stays between `from` and `to`.
fn pull((start, end): (f64, f64), grab: Hold, time: f64, (from, to): (f64, f64)) -> (f64, f64) {
    match grab {
        Hold::Whole(offset) => {
            let long = end - start;
            let start = (time - offset).min(to - long).max(from);
            (start, start + long)
        }
        Hold::Start => (time.min(end - SHORTEST).max(from), end),
        Hold::End => (start, time.max(start + SHORTEST).min(to)),
    }
}

fn text(text: &str, at: NSPoint, size: f64, color: &NSColor) {
    let font = NSFont::systemFontOfSize(size);
    // SAFETY: constants, with the types that AppKit documents for them.
    unsafe {
        let attributes = NSDictionary::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[font.as_ref(), color.as_ref()],
        );
        NSString::from_str(text).drawAtPoint_withAttributes(at, Some(&attributes));
    }
}

fn rounded(area: NSRect, radius: f64) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, radius, radius)
}

fn right(area: NSRect) -> f64 {
    area.origin.x + area.size.width
}

/// `2×`, `1.25×`.
pub fn speed_name(speed: f64) -> String {
    format!("{}×", (speed * 100.0).round() / 100.0)
}

/// The color of the texts and of the sounds, next to the blue of the zooms.
fn purple() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.55, 0.36, 0.93, 1.0)
}

fn green() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.13, 0.62, 0.44, 1.0)
}

fn orange() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.80, 0.49, 0.10, 1.0)
}

/// Moves a caption, and its words with it. If only one end moves, they stay where they are heard.
fn move_caption(caption: &mut Caption, (start, end): (f64, f64), is_whole: bool) {
    let by = start - caption.start;
    if is_whole {
        for word in &mut caption.words {
            word.start += by;
            word.end += by;
        }
    }
    (caption.start, caption.end) = (start, end);
}

/// A text, an arrow, a picture or a mask in the timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Overlay {
    selection: Selection,
    /// Seconds on the reel.
    range: (f64, f64),
    lane: usize,
}

fn overlays(scene: &Scene) -> Vec<Overlay> {
    let notes = scene.notes.iter().map(|note| (note.start, note.end));
    let notes = notes
        .enumerate()
        .map(|(i, range)| (Selection::Note(i), range));
    let marks = scene.marks.iter().map(|mark| (mark.start, mark.end));
    let marks = marks
        .enumerate()
        .map(|(i, range)| (Selection::Mark(i), range));
    let mut all: Vec<Overlay> = Vec::new();
    for (selection, range) in notes.chain(marks) {
        // The first row with room for it. What does not fit anywhere shares the last one.
        let is_free = |lane: &usize| {
            let mut others = all.iter().filter(|other| other.lane == *lane);
            others.all(|other| range.1 <= other.range.0 || other.range.1 <= range.0)
        };
        let lane = (0..MAX_LANES).find(is_free).unwrap_or(MAX_LANES - 1);
        all.push(Overlay {
            selection,
            range,
            lane,
        });
    }
    all
}

/// What stands on an overlay, and its color.
fn describe(scene: &Scene, selection: Selection) -> (String, Retained<NSColor>) {
    let color =
        |red, green, blue| NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, 1.0);
    let shape = match selection {
        Selection::Note(i) => return (scene.notes[i].text.clone(), purple()),
        Selection::Mark(i) => &scene.marks[i].shape,
        _ => unreachable!("not an overlay"),
    };
    match shape {
        Shape::Arrow { .. } => (t("Arrow").into(), color(0.85, 0.33, 0.24)),
        Shape::Picture { path, .. } => {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            (name.into_owned(), color(0.05, 0.53, 0.62))
        }
        Shape::Mask { cover, .. } => {
            let name = match cover {
                Cover::Blur => t("Blur"),
                Cover::Pixels => t("Pixels"),
                Cover::Color => t("Mask"),
            };
            (name.into(), color(0.40, 0.43, 0.50))
        }
    }
}

impl Tracks {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            drag: RefCell::default(),
            playhead: CALayer::new(),
            zoom: Cell::new(1.0),
            offset: Cell::default(),
            height: OnceCell::new(),
            pictures: RefCell::default(),
            waves: RefCell::default(),
        });
        // SAFETY: `init` of NSView.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        let height = this.heightAnchor().constraintEqualToConstant(0.0);
        height.setActive(true);
        let _ = this.ivars().height.set(height);
        this.setWantsLayer(true);
        if let Some(layer) = this.layer() {
            layer.setMasksToBounds(true);
            let playhead = &this.ivars().playhead;
            let red = NSColor::colorWithSRGBRed_green_blue_alpha(0.94, 0.27, 0.27, 1.0);
            playhead.setBackgroundColor(Some(&red.CGColor()));
            let handle = CALayer::new();
            handle.setBackgroundColor(Some(&red.CGColor()));
            handle.setCornerRadius(5.0);
            handle.setFrame(NSRect::new(
                NSPoint::new(-4.25, 0.0),
                NSSize::new(10.0, 10.0),
            ));
            playhead.addSublayer(&handle);
            layer.addSublayer(playhead);
        }
        this
    }

    /// The height that all rows of `scene` need.
    pub fn height_for(scene: &Scene) -> f64 {
        let (top, height) = Self::sound_row(scene);
        let end = if scene.sounds.is_empty() {
            top - GAP
        } else {
            top + height
        };
        end + BOTTOM
    }

    /// Top and height of the row with this number below the zooms and the captions.
    fn lane(scene: &Scene, number: usize) -> (f64, f64) {
        let before = if scene.captions.is_empty() { 0 } else { 1 };
        Self::row(before + number)
    }

    /// The one below the zooms with this number.
    fn row(number: usize) -> (f64, f64) {
        let first = ZOOMS.0 + ZOOMS.1 + GAP;
        (first + number as f64 * (ROW + GAP), ROW)
    }

    /// The captions, if there are any.
    fn caption_row(scene: &Scene) -> Option<(f64, f64)> {
        (!scene.captions.is_empty()).then(|| Self::row(0))
    }

    fn sound_row(scene: &Scene) -> (f64, f64) {
        let lanes = overlays(scene).iter().map(|overlay| overlay.lane + 1).max();
        Self::lane(scene, lanes.unwrap_or(0))
    }

    /// Where the captions are that can be seen.
    fn captions(&self, studio: &Studio, scene: &Scene, row: (f64, f64)) -> Vec<(usize, NSRect)> {
        let ranges = scene.captions.iter().map(|own| (own.start, own.end));
        let mut areas = self.pieces(studio, ranges, row);
        let width = self.bounds().size.width;
        areas.retain(|(_, area)| right(*area) > 0.0 && area.origin.x < width);
        areas
    }

    /// Where the texts, arrows, pictures and masks are. Cuts can split one into several pieces.
    fn overlay_areas(&self, studio: &Studio, scene: &Scene) -> Vec<(Overlay, NSRect)> {
        let mut areas = Vec::new();
        for overlay in overlays(scene) {
            let row = Self::lane(scene, overlay.lane);
            for (_, area) in self.pieces(studio, [overlay.range].into_iter(), row) {
                areas.push((overlay, area));
            }
        }
        areas
    }

    pub fn set_picture(&self, source: usize, number: usize, picture: Retained<NSImage>) {
        let mut pictures = self.ivars().pictures.borrow_mut();
        let place = pictures.get_mut(source).and_then(|own| own.get_mut(number));
        if let Some(place) = place {
            *place = Some(picture);
            self.setNeedsDisplay(true);
        }
    }

    /// The pictures of this video are being made.
    pub fn expect_pictures(&self, source: usize) {
        let pictures = &mut *self.ivars().pictures.borrow_mut();
        if pictures.len() <= source {
            pictures.resize(source + 1, vec![None; PICTURES]);
        }
    }

    /// Whether the pictures of this video are there or on their way.
    pub fn has_pictures(&self, source: usize) -> bool {
        self.ivars().pictures.borrow().len() > source
    }

    pub fn has_wave(&self, sound: &Path) -> bool {
        self.ivars().waves.borrow().contains_key(sound)
    }

    pub fn set_wave(&self, sound: PathBuf, wave: Vec<f32>) {
        self.ivars().waves.borrow_mut().insert(sound, wave);
        self.setNeedsDisplay(true);
    }

    /// Moves the line that shows the current moment. Nothing is drawn again for that, unless the
    /// timeline has to follow.
    pub fn show_time(&self, studio: &Studio, time: f64, is_playing: bool) {
        let x = self.x(studio, time);
        if is_playing && !(0.0..=self.bounds().size.width - SIDE).contains(&x) {
            self.scroll_to(studio, time - 0.05 * self.shown(studio));
        }
        let x = self.x(studio, time);
        // Without this, the line would glide after the video.
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.ivars().playhead.setFrame(NSRect::new(
            NSPoint::new(x - 0.75, RULER - 8.0),
            NSSize::new(1.5, self.bounds().size.height - RULER + 4.0),
        ));
        CATransaction::commit();
    }

    fn width(&self) -> f64 {
        (self.bounds().size.width - 2.0 * SIDE).max(1.0)
    }

    /// Points for each second.
    fn scale(&self, studio: &Studio) -> f64 {
        let drag = self.ivars().drag.borrow();
        drag.as_ref().map_or_else(
            || self.width() / studio.length().max(0.001) * self.ivars().zoom.get(),
            |drag| drag.scale,
        )
    }

    /// Seconds that fit into the view.
    fn shown(&self, studio: &Studio) -> f64 {
        self.width() / self.scale(studio)
    }

    fn x(&self, studio: &Studio, time: f64) -> f64 {
        SIDE + (time - self.ivars().offset.get()) * self.scale(studio)
    }

    fn time(&self, studio: &Studio, x: f64) -> f64 {
        self.ivars().offset.get() + (x - SIDE) / self.scale(studio)
    }

    fn scroll_to(&self, studio: &Studio, offset: f64) {
        let last = (studio.length() - self.shown(studio)).max(0.0);
        self.ivars().offset.set(offset.clamp(0.0, last));
        self.setNeedsDisplay(true);
        self.show_time(studio, studio.time(), false);
    }

    /// Makes everything wider by `factor`, around the point at `x`.
    fn magnify(&self, studio: &Studio, factor: f64, x: f64) {
        let time = self.time(studio, x);
        self.set_zoom(studio, self.ivars().zoom.get() * factor);
        self.scroll_to(studio, time - (x - SIDE) / self.scale(studio));
        studio.timeline_zoomed();
    }

    fn largest(&self, studio: &Studio) -> f64 {
        (CLOSEST * studio.length() / self.width()).max(1.0)
    }

    fn set_zoom(&self, studio: &Studio, zoom: f64) {
        let zoom = zoom.clamp(1.0, self.largest(studio));
        self.ivars().zoom.set(zoom);
    }

    /// How far it is zoomed in, from 0 to 1.
    pub fn zoom_part(&self, studio: &Studio) -> f64 {
        let largest = self.largest(studio).ln();
        if largest > 0.0 {
            self.ivars().zoom.get().ln() / largest
        } else {
            0.0
        }
    }

    /// Zooms around the current moment.
    pub fn set_zoom_part(&self, studio: &Studio, part: f64) {
        let time = studio.time();
        let x = self.x(studio, time).clamp(SIDE, SIDE + self.width());
        self.set_zoom(studio, (self.largest(studio).ln() * part).exp());
        self.scroll_to(studio, time - (x - SIDE) / self.scale(studio));
    }

    /// Clips may have become fewer, so that there is less to scroll.
    pub fn show_changes(&self, studio: &Studio) {
        self.set_zoom(studio, self.ivars().zoom.get());
        self.scroll_to(studio, self.ivars().offset.get());
    }

    /// The clips to show, which may just be dragged.
    fn cuts(&self, studio: &Studio) -> Cuts {
        let drag = self.ivars().drag.borrow();
        let trial = drag.as_ref().and_then(|drag| drag.trial.clone());
        trial.unwrap_or_else(|| studio.cuts())
    }

    fn area(&self, studio: &Studio, (start, end): (f64, f64), row: (f64, f64)) -> NSRect {
        let (left, right) = (self.x(studio, start), self.x(studio, end));
        NSRect::new(
            NSPoint::new(left, row.0),
            NSSize::new((right - left).max(2.0), row.1),
        )
    }

    /// The clips with their place.
    fn clips(&self, studio: &Studio, cuts: &Cuts) -> Vec<NSRect> {
        let mut before = 0.0;
        let clips = cuts.parts().iter().map(|part| {
            let area = self.area(studio, (before, before + part.length()), VIDEO);
            before += part.length();
            area
        });
        clips.collect()
    }

    /// Where ranges of the reel are seen, with their number. One can be in several clips.
    fn pieces(
        &self,
        studio: &Studio,
        ranges: impl Iterator<Item = (f64, f64)>,
        row: (f64, f64),
    ) -> Vec<(usize, NSRect)> {
        let cuts = self.cuts(studio);
        let mut areas = Vec::new();
        for (i, (start, end)) in ranges.enumerate() {
            let pieces = cuts.pieces(start, end).into_iter();
            areas.extend(pieces.map(|piece| (i, self.area(studio, piece, row))));
        }
        areas
    }

    fn sounds(&self, studio: &Studio, scene: &Scene) -> Vec<(usize, NSRect)> {
        let row = Self::sound_row(scene);
        let sounds = scene.sounds.iter().enumerate();
        sounds
            .map(|(i, sound)| {
                let range = (sound.start, sound.start + sound.length);
                (i, self.area(studio, range, row))
            })
            .collect()
    }

    fn grab_at(&self, studio: &Studio, point: NSPoint, is_stretching: bool) -> (Grab, Selection) {
        let scene = studio.scene();
        let time = self.time(studio, point.x);
        let moment = studio.cuts().to_recording(time);
        let sounds = Self::sound_row(&scene);
        let is_in = |(top, height): (f64, f64)| (top..top + height).contains(&point.y);
        // The last one is on top.
        let hit = |areas: Vec<(usize, NSRect)>| {
            let mut areas = areas.into_iter().rev();
            areas.find(|(_, area)| (area.origin.x..=right(*area)).contains(&point.x))
        };
        let end = |area: NSRect, offset: f64| {
            if point.x - area.origin.x < EDGE {
                Hold::Start
            } else if right(area) - point.x < EDGE {
                Hold::End
            } else {
                Hold::Whole(offset)
            }
        };
        if is_in(ZOOMS) {
            let ranges = scene.zooms.iter().map(|zoom| (zoom.start, zoom.end));
            if let Some((i, area)) = hit(self.pieces(studio, ranges, ZOOMS)) {
                let end = end(area, moment - scene.zooms[i].start);
                return (Grab::Zoom(i, end), Selection::Zoom(i));
            }
        } else if let Some(row) = Self::caption_row(&scene).filter(|row| is_in(*row)) {
            if let Some((i, area)) = hit(self.captions(studio, &scene, row)) {
                let end = end(area, moment - scene.captions[i].start);
                return (Grab::Caption(i, end), Selection::Caption(i));
            }
        } else if point.y >= ZOOMS.0 + ZOOMS.1 && point.y < sounds.0 {
            let areas = self.overlay_areas(studio, &scene).into_iter().rev();
            let is_hit = |(_, area): &(Overlay, NSRect)| {
                (area.origin.x..=right(*area)).contains(&point.x)
                    && (area.origin.y..=area.origin.y + area.size.height).contains(&point.y)
            };
            if let Some((overlay, area)) = areas.into_iter().find(is_hit) {
                let end = end(area, moment - overlay.range.0);
                return (Grab::Overlay(overlay.selection, end), overlay.selection);
            }
        } else if is_in(sounds) {
            if let Some((i, area)) = hit(self.sounds(studio, &scene)) {
                let end = end(area, time - scene.sounds[i].start);
                return (Grab::Sound(i, end), Selection::Sound(i));
            }
        } else if point.y >= VIDEO.0 && point.y < ZOOMS.0 {
            let cuts = studio.cuts();
            for (number, area) in self.clips(studio, &cuts).into_iter().enumerate() {
                // The handles reach a bit over the ends of the video.
                if point.x < area.origin.x - EDGE || point.x > right(area) + EDGE {
                    continue;
                }
                let part = cuts.parts()[number];
                let selection = Selection::Part(number);
                let near = |x: f64| (point.x - x).abs() < EDGE;
                if near(right(area)) && is_stretching {
                    return (Grab::Stretch(number), selection);
                }
                for (is_start, x, moment) in [
                    (true, area.origin.x, part.start),
                    (false, right(area), part.end),
                ] {
                    if near(x) {
                        let grab = Grab::Trim {
                            number,
                            is_start,
                            moment,
                        };
                        return (grab, selection);
                    }
                }
                if point.x > area.origin.x && point.x < right(area) {
                    return (Grab::Move(number), selection);
                }
            }
        }
        (Grab::Time, Selection::Nothing)
    }

    fn press(&self, studio: &Studio, point: NSPoint, is_stretching: bool) {
        let (grab, selection) = self.grab_at(studio, point, is_stretching);
        let is_ruler = point.y < VIDEO.0;
        let scale = self.scale(studio);
        *self.ivars().drag.borrow_mut() = Some(Drag {
            grab,
            from: point.x,
            trial: matches!(grab, Grab::Trim { .. } | Grab::Stretch(_)).then(|| studio.cuts()),
            place: None,
            scale,
        });
        // The ruler only moves the line, and what is selected stays.
        if !is_ruler {
            studio.select(selection);
        }
        // The text of a caption can be changed while it is on screen.
        if matches!(grab, Grab::Time | Grab::Move(_) | Grab::Caption(..)) {
            studio.go_to(self.time(studio, point.x));
        }
    }

    fn pull(&self, studio: &Studio, x: f64) {
        let Some(mut drag) = self.ivars().drag.borrow().clone() else {
            return;
        };
        let time = self.time(studio, x);
        let by = (x - drag.from) / drag.scale;
        match drag.grab {
            Grab::Time => studio.go_to(time),
            Grab::Trim {
                number,
                is_start,
                moment,
            } => {
                // From the clips as they were, or the edge would run away from the pointer.
                let mut cuts = studio.cuts();
                let speed = cuts.parts()[number].speed;
                cuts.trim(number, is_start, moment + by * speed);
                drag.trial = Some(cuts);
            }
            Grab::Stretch(number) => {
                let mut cuts = studio.cuts();
                let length = cuts.parts()[number].length();
                cuts.stretch(number, length + by);
                drag.trial = Some(cuts);
            }
            Grab::Move(number) => {
                let is_far = drag.place.is_some() || (x - drag.from).abs() > SLACK;
                if is_far {
                    let clips = self.clips(studio, &studio.cuts());
                    let place = clips.iter().position(|clip| x < clip.mid().x);
                    let place = place.unwrap_or(clips.len());
                    // Right before or after itself is where it already is.
                    let is_new = place != number && place != number + 1;
                    drag.place = Some(if is_new { place } else { number });
                }
            }
            Grab::Zoom(i, end) => {
                let cuts = studio.cuts();
                let moment = cuts.to_recording(time);
                let mut zooms = studio.zooms();
                let (first, last) = cuts.source_of(zooms[i].start);
                // Zooms never overlap, and stay in their video.
                let before = i.checked_sub(1).map_or(0.0, |i| zooms[i].end);
                let after = zooms.get(i + 1).map_or(f64::INFINITY, |next| next.start);
                let room = (first.max(before), last.min(after));
                let zoom = &mut zooms[i];
                (zoom.start, zoom.end) = pull((zoom.start, zoom.end), end, moment, room);
                studio.set_zooms(zooms);
            }
            Grab::Caption(i, end) => {
                let cuts = studio.cuts();
                let moment = cuts.to_recording(time);
                studio.change(|scene| {
                    let captions = &mut scene.captions;
                    let (first, last) = cuts.source_of(captions[i].start);
                    // Like zooms, there is only one at a time.
                    let before = i.checked_sub(1).map_or(0.0, |i| captions[i].end);
                    let after = captions.get(i + 1).map_or(f64::INFINITY, |next| next.start);
                    let room = (first.max(before), last.min(after));
                    let old = (captions[i].start, captions[i].end);
                    let new = pull(old, end, moment, room);
                    move_caption(&mut captions[i], new, matches!(end, Hold::Whole(_)));
                });
            }
            Grab::Overlay(selection, end) => {
                let cuts = studio.cuts();
                let moment = cuts.to_recording(time);
                studio.change(|scene| {
                    let (start, stop) = match selection {
                        Selection::Note(i) => {
                            let note = &mut scene.notes[i];
                            (&mut note.start, &mut note.end)
                        }
                        Selection::Mark(i) => {
                            let mark = &mut scene.marks[i];
                            (&mut mark.start, &mut mark.end)
                        }
                        _ => return,
                    };
                    let room = cuts.source_of(*start);
                    (*start, *stop) = pull((*start, *stop), end, moment, room);
                });
            }
            Grab::Sound(i, end) => {
                let length = studio.length();
                studio.change(|scene| {
                    let sound = &mut scene.sounds[i];
                    let old = sound.start;
                    // It cannot start before its file does, nor go on after it.
                    let first = old - sound.offset;
                    let room = match end {
                        Hold::Whole(_) => (0.0, f64::INFINITY),
                        _ => (first.max(0.0), first + sound.whole),
                    };
                    let range = (old, old + sound.length);
                    let (start, stop) = pull(range, end, time.min(length + sound.length), room);
                    if end == Hold::Start {
                        sound.offset += start - old;
                    }
                    (sound.start, sound.length) = (start, stop - start);
                });
            }
        }
        *self.ivars().drag.borrow_mut() = Some(drag);
        self.setNeedsDisplay(true);
    }

    fn release(&self, studio: &Studio) {
        let Some(drag) = self.ivars().drag.take() else {
            return;
        };
        if let Some(cuts) = drag.trial {
            studio.set_cuts(&cuts);
        }
        if let (Grab::Move(number), Some(place)) = (drag.grab, drag.place)
            && place != number
        {
            let mut cuts = studio.cuts();
            let number = cuts.shift(number, place);
            studio.set_cuts(&cuts);
            studio.select(Selection::Part(number));
            studio.go_to(cuts.start(number));
        }
        self.show_changes(studio);
    }

    fn draw_tracks(&self, studio: &Studio) {
        let scene = studio.scene();
        let cuts = self.cuts(studio);
        self.draw_ruler(studio, cuts.length());
        self.draw_clips(studio, &cuts);

        let ranges = scene.zooms.iter().map(|zoom| (zoom.start, zoom.end));
        let zooms = self.pieces(studio, ranges, ZOOMS);
        self.draw_row(ZOOMS);
        if zooms.is_empty() {
            let hint = t("No zooms yet. Add one, or let the wand find your clicks.");
            let at = NSPoint::new(SIDE + 12.0, ZOOMS.0 + 7.0);
            text(hint, at, 11.0, &grey(0.5));
        }
        for (i, area) in zooms {
            let name = format!("{:.1}×", scene.zooms[i].level);
            let is_selected = studio.selection() == Selection::Zoom(i);
            self.draw_block(area, &name, &accent(), is_selected);
        }
        if let Some(row) = Self::caption_row(&scene) {
            self.draw_row(row);
            for (i, area) in self.captions(studio, &scene, row) {
                let is_selected = studio.selection() == Selection::Caption(i);
                self.draw_block(area, &scene.captions[i].text, &orange(), is_selected);
            }
        }
        let overlays = self.overlay_areas(studio, &scene);
        let sounds_row = Self::sound_row(&scene);
        let mut row = Self::lane(&scene, 0);
        while row.0 < sounds_row.0 {
            self.draw_row(row);
            row.0 += ROW + GAP;
        }
        for (overlay, area) in overlays {
            let (name, color) = describe(&scene, overlay.selection);
            let is_selected = studio.selection() == overlay.selection;
            self.draw_block(area, &name, &color, is_selected);
        }
        if !scene.sounds.is_empty() {
            self.draw_row(sounds_row);
            for (i, area) in self.sounds(studio, &scene) {
                let is_selected = studio.selection() == Selection::Sound(i);
                let sound = &scene.sounds[i];
                let name = sound.path.file_stem().unwrap_or_default();
                self.draw_block(area, &name.to_string_lossy(), &green(), is_selected);
                let part = sound.offset / sound.whole;
                self.draw_wave(area, &sound.path, (part, sound.length / sound.whole));
            }
        }
    }

    fn draw_row(&self, (top, height): (f64, f64)) {
        let area = NSRect::new(NSPoint::new(SIDE, top), NSSize::new(self.width(), height));
        grey(0.12).setFill();
        rounded(area, 7.0).fill();
    }

    /// A zoom, a text or a sound.
    fn draw_block(&self, area: NSRect, name: &str, color: &NSColor, is_selected: bool) {
        let color = if is_selected {
            color.colorWithAlphaComponent(1.0)
        } else {
            color.colorWithAlphaComponent(0.8)
        };
        NSGraphicsContext::saveGraphicsState_class();
        color.setFill();
        let shape = rounded(area, 7.0);
        shape.fill();
        shape.addClip();
        if area.size.width > 30.0 {
            // Stays readable while the start is scrolled away.
            let x = area.origin.x.max(0.0) + 12.0;
            text(name, NSPoint::new(x, area.origin.y + 7.0), 11.0, &white());
        }
        NSGraphicsContext::restoreGraphicsState_class();
        if is_selected {
            self.draw_edge(area);
        }
    }

    fn draw_edge(&self, area: NSRect) {
        let inner = NSRect::new(
            NSPoint::new(area.origin.x + 1.0, area.origin.y + 1.0),
            NSSize::new((area.size.width - 2.0).max(1.0), area.size.height - 2.0),
        );
        accent().setStroke();
        let edge = rounded(inner, 7.0);
        edge.setLineWidth(2.0);
        edge.stroke();
    }

    /// How loud a sound is, for the part of its file that starts at `from` and is `long`.
    fn draw_wave(&self, area: NSRect, sound: &Path, (from, long): (f64, f64)) {
        const STEP: f64 = 3.0;
        let waves = self.ivars().waves.borrow();
        let Some(wave) = waves.get(sound).filter(|wave| !wave.is_empty()) else {
            return;
        };
        white().colorWithAlphaComponent(0.55).setFill();
        let first = area.origin.x.max(0.0);
        let last = right(area).min(self.bounds().size.width);
        let mut x = first;
        while x < last - 2.0 {
            let part = from + (x - area.origin.x) / area.size.width * long;
            let loud = wave[((part * wave.len() as f64) as usize).min(wave.len() - 1)];
            let height = f64::from(loud) * (area.size.height - 14.0);
            // From the bottom, below the name.
            let y = area.origin.y + area.size.height - 3.0 - height;
            NSRectFill(NSRect::new(
                NSPoint::new(x, y),
                NSSize::new(STEP - 1.0, height),
            ));
            x += STEP;
        }
    }

    fn draw_clips(&self, studio: &Studio, cuts: &Cuts) {
        let drag = self.ivars().drag.borrow().clone();
        let place = drag.as_ref().and_then(|drag| drag.place);
        let clips = self.clips(studio, cuts);
        for (number, area) in clips.iter().enumerate() {
            let part = cuts.parts()[number];
            let is_moving =
                place.is_some() && drag.as_ref().map(|d| d.grab) == Some(Grab::Move(number));
            self.draw_clip(studio, *area, (part.start, part.end));
            if is_moving {
                grey(0.07).colorWithAlphaComponent(0.6).setFill();
                rounded(*area, 8.0).fill();
            }
            if studio.selection() == Selection::Part(number) {
                self.draw_edge(*area);
            }
            for x in [area.origin.x, right(*area) - 3.0] {
                let handle = NSRect::new(
                    NSPoint::new(x, area.origin.y + 14.0),
                    NSSize::new(3.0, area.size.height - 28.0),
                );
                white().setFill();
                rounded(handle, 1.5).fill();
            }
            self.draw_badges(*area, part.speed, part.volume == 0.0);
        }
        if let (Some(place), Some(Grab::Move(number))) = (place, drag.map(|drag| drag.grab))
            && place != number
        {
            let x = clips.get(place).map(|clip| clip.origin.x);
            let x = x.or_else(|| clips.last().map(|clip| right(*clip)));
            accent().setFill();
            let mark = NSRect::new(
                NSPoint::new(x.unwrap_or(SIDE) - 2.0, VIDEO.0 - 4.0),
                NSSize::new(4.0, VIDEO.1 + 8.0),
            );
            rounded(mark, 2.0).fill();
        }
    }

    /// Shows that a clip is faster, slower or silent.
    fn draw_badges(&self, area: NSRect, speed: f64, is_silent: bool) {
        let mut name = String::new();
        if speed != 1.0 {
            name = speed_name(speed);
        }
        let width = name.chars().count() as f64 * 7.5 + if is_silent { 20.0 } else { 0.0 } + 14.0;
        if (name.is_empty() && !is_silent) || area.size.width < width + 12.0 {
            return;
        }
        let left = area.origin.x.max(0.0);
        let shown = right(area).min(self.bounds().size.width) - left;
        let badge = NSRect::new(
            NSPoint::new(
                left + (shown - width) / 2.0,
                area.origin.y + (area.size.height - 22.0) / 2.0,
            ),
            NSSize::new(width, 22.0),
        );
        NSColor::colorWithWhite_alpha(0.0, 0.7).setFill();
        rounded(badge, 7.0).fill();
        let mut x = badge.origin.x + 8.0;
        if is_silent {
            let icon = small_symbol("speaker.slash.fill");
            let icon = icon.imageWithSymbolConfiguration(
                &NSImageSymbolConfiguration::configurationWithHierarchicalColor(&white()),
            );
            if let Some(icon) = icon {
                let at = NSRect::new(
                    NSPoint::new(x, badge.origin.y + 4.0),
                    NSSize::new(16.0, 14.0),
                );
                draw_upright(&icon, at);
            }
            x += 20.0;
        }
        text(&name, NSPoint::new(x, badge.origin.y + 4.0), 12.0, &white());
    }

    fn draw_ruler(&self, studio: &Studio, length: f64) {
        // About one label for every 90 points.
        let steps = [
            0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0,
        ];
        let room = 90.0 / self.scale(studio);
        let step = steps.into_iter().find(|step| *step >= room);
        let step = step.unwrap_or(3600.0);
        // Only what can be seen, which matters when it is zoomed in.
        let mut number = (self.ivars().offset.get() / step).floor() as u64;
        loop {
            let time = number as f64 * step;
            let x = self.x(studio, time);
            if time > length || x > self.bounds().size.width - 40.0 {
                // There is no room for the label.
                break;
            }
            let label = if step < 1.0 {
                format!("{time:.1}")
            } else {
                clock(time as u64)
            };
            text(&label, NSPoint::new(x + 4.0, 5.0), 10.0, &grey(0.5));
            grey(0.3).setFill();
            NSRectFill(NSRect::new(NSPoint::new(x, 8.0), NSSize::new(1.0, 8.0)));
            number += 1;
        }
    }

    /// Pictures of a clip from `start` to `end` on the reel, next to each other.
    fn draw_clip(&self, studio: &Studio, area: NSRect, (start, end): (f64, f64)) {
        let (source, first, long) = studio.source_at(start);
        NSGraphicsContext::saveGraphicsState_class();
        // A gap to the next clip.
        let inner = NSRect::new(
            area.origin,
            NSSize::new((area.size.width - 2.0).max(1.0), area.size.height),
        );
        rounded(inner, 8.0).addClip();
        grey(0.2).setFill();
        NSRectFill(area);
        let pictures = self.ivars().pictures.borrow();
        let empty = Vec::new();
        let pictures = pictures.get(source).unwrap_or(&empty);
        let shape = pictures
            .iter()
            .flatten()
            .next()
            .map(|picture| picture.size());
        if let Some(shape) = shape {
            let height = area.size.height;
            let width = (height * shape.width / shape.height).max(8.0);
            let hidden = ((-area.origin.x).max(0.0) / width).floor();
            let mut x = area.origin.x + hidden * width;
            let last = right(area).min(self.bounds().size.width);
            while x < last {
                let part = (x + width / 2.0 - area.origin.x) / area.size.width;
                let moment = start + (end - start) * part.min(1.0) - first;
                let number = (moment / long * PICTURES as f64) as usize;
                let place = NSRect::new(NSPoint::new(x, area.origin.y), NSSize::new(width, height));
                if let Some(Some(picture)) = pictures.get(number.min(PICTURES - 1)) {
                    draw_upright(picture, place);
                }
                x += width;
            }
        }
        NSGraphicsContext::restoreGraphicsState_class();
    }

    /// Makes room for all rows. Says whether that has changed.
    pub fn fit(&self, scene: &Scene) -> bool {
        let height = Self::height_for(scene);
        let Some(constraint) = self.ivars().height.get() else {
            return false;
        };
        let is_new = constraint.constant() != height;
        constraint.setConstant(height);
        is_new
    }
}

/// Draws a picture the right way up in a view whose top is 0.
fn draw_upright(picture: &NSImage, area: NSRect) {
    // SAFETY: no hints, which are optional.
    unsafe {
        picture.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
            area,
            NSRect::ZERO,
            NSCompositingOperation::SourceOver,
            1.0,
            true,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_range_stays_where_it_may_be() {
        let range = (4.0, 6.0);
        let room = (2.0, 8.0);
        assert_eq!(pull(range, Hold::Whole(1.0), 6.0, room), (5.0, 7.0));
        assert_eq!(pull(range, Hold::Whole(0.0), 0.0, room), (2.0, 4.0));
        assert_eq!(pull(range, Hold::Whole(0.0), 99.0, room), (6.0, 8.0));
        assert_eq!(pull(range, Hold::Start, 5.9, room), (5.5, 6.0));
        assert_eq!(pull(range, Hold::End, 9.0, room), (4.0, 8.0));
        assert_eq!(pull(range, Hold::End, 0.0, room), (4.0, 4.5));
    }

    #[test]
    fn a_caption_takes_its_words_along() {
        let word = |start, end| editor::scene::Word {
            start,
            end,
            text: "a".into(),
        };
        let mut caption = Caption {
            start: 1.0,
            end: 3.0,
            text: "a a".into(),
            words: vec![word(1.0, 2.0), word(2.0, 3.0)],
        };
        move_caption(&mut caption, (2.5, 4.5), true);
        assert_eq!(caption.words, [word(2.5, 3.5), word(3.5, 4.5)]);
        move_caption(&mut caption, (2.0, 5.0), false);
        assert_eq!((caption.start, caption.end), (2.0, 5.0));
        assert_eq!(caption.words[0], word(2.5, 3.5));
    }

    #[test]
    fn overlays_at_the_same_time_get_rows_of_their_own() {
        let mark = |start, end| editor::scene::Mark {
            start,
            end,
            shape: Shape::Arrow {
                from: [0.0, 0.0],
                to: [1.0, 1.0],
                width: 1.0,
                color: [1.0; 3],
            },
        };
        let lanes = |ranges: &[(f64, f64)]| {
            let scene = Scene {
                marks: ranges.iter().map(|(a, b)| mark(*a, *b)).collect(),
                ..Scene::default()
            };
            let lanes = overlays(&scene)
                .iter()
                .map(|overlay| overlay.lane)
                .collect();
            (lanes, Tracks::height_for(&scene))
        };
        let (none, empty): (Vec<usize>, f64) = lanes(&[]);
        assert!(none.is_empty());
        assert_eq!(
            lanes(&[(0.0, 2.0), (2.0, 3.0)]),
            (vec![0, 0], empty + ROW + GAP)
        );
        let three = [(0.0, 9.0), (1.0, 2.0), (3.0, 4.0)];
        assert_eq!(lanes(&three), (vec![0, 1, 1], empty + 2.0 * (ROW + GAP)));
        assert_eq!(lanes(&[(0.0, 9.0); 6]).0, [0, 1, 2, 3, 3, 3]);
    }

    #[test]
    fn speeds_are_short() {
        assert_eq!(speed_name(2.0), "2×");
        assert_eq!(speed_name(8.75), "8.75×");
        assert_eq!(speed_name(0.5), "0.5×");
    }
}
