//! The timeline of the editor: the parts of the video that are kept, and the zooms. Both can be
//! dragged.

use std::cell::{Cell, RefCell};

use editor::cuts::Cuts;
use editor::scene::Zoom;
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CALayer, CATransaction};

use crate::home::{accent, grey};
use crate::panel::clock;
use crate::studio::{self, Selection, Studio};

pub const HEIGHT: f64 = 128.0;
const SIDE: f64 = 18.0;
const RULER: f64 = 22.0;
const VIDEO: (f64, f64) = (28.0, 50.0);
const ZOOMS: (f64, f64) = (88.0, 28.0);
/// How close to its end something is made longer or shorter instead of moved.
const EDGE: f64 = 8.0;
/// Seconds. A shorter zoom would only shake the picture.
const SHORTEST: f64 = 0.5;
/// Pictures of the video, over its whole length.
pub const PICTURES: usize = 40;

/// What a drag changes. Zooms and parts are meant by their number.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Time,
    /// With the distance from the start of the zoom to the pointer.
    Zoom(usize, f64),
    ZoomStart(usize),
    ZoomEnd(usize),
    /// The start or the end of a part, where it was in the recording, and where the drag began.
    Part {
        number: usize,
        is_start: bool,
        moment: f64,
        from: f64,
    },
}

pub struct Ivars {
    grab: Cell<Option<Grab>>,
    /// Parts while they are trimmed. The video only changes when the button is let go.
    trial: RefCell<Option<Cuts>>,
    playhead: Retained<CALayer>,
    /// Some are missing until they are made.
    pictures: RefCell<Vec<Option<Retained<NSImage>>>>,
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
            studio::with(|studio| {
                let (grab, selection) = self.grab_at(studio, point);
                self.ivars().grab.set(Some(grab));
                studio.select(selection);
                match grab {
                    Grab::Time => studio.go_to(self.time_at(studio, point.x)),
                    Grab::Part { .. } => *self.ivars().trial.borrow_mut() = Some(studio.cuts()),
                    _ => {}
                }
            });
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            studio::with(|studio| {
                let time = self.time_at(studio, point.x);
                match self.ivars().grab.get() {
                    Some(Grab::Time) => studio.go_to(time),
                    Some(Grab::Part {
                        number,
                        is_start,
                        moment,
                        from,
                    }) => {
                        // From the parts as they were, or the edge would run away from the pointer.
                        let mut cuts = studio.cuts();
                        let moment = moment + self.seconds(studio, point.x - from);
                        cuts.trim(number, is_start, moment, studio.recorded());
                        *self.ivars().trial.borrow_mut() = Some(cuts);
                        self.setNeedsDisplay(true);
                    }
                    Some(grab) => {
                        let mut zooms = studio.zooms();
                        let moment = studio.cuts().to_recording(time);
                        drag(&mut zooms, grab, moment, studio.recorded());
                        studio.set_zooms(zooms);
                    }
                    None => {}
                }
            });
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _: &NSEvent) {
            self.ivars().grab.set(None);
            let trial = self.ivars().trial.take();
            if let Some(cuts) = trial {
                studio::with(|studio| studio.set_cuts(&cuts));
            }
        }
    }
);

/// Changes one zoom. It stays in the video and never overlaps its neighbors.
fn drag(zooms: &mut [Zoom], grab: Grab, time: f64, length: f64) {
    let (Grab::Zoom(i, _) | Grab::ZoomStart(i) | Grab::ZoomEnd(i)) = grab else {
        return;
    };
    let from = i.checked_sub(1).map_or(0.0, |i| zooms[i].end);
    let to = zooms.get(i + 1).map_or(length, |next| next.start);
    let Some(zoom) = zooms.get_mut(i) else {
        return;
    };
    match grab {
        Grab::Zoom(_, offset) => {
            let long = zoom.end - zoom.start;
            zoom.start = (time - offset).min(to - long).max(from);
            zoom.end = zoom.start + long;
        }
        Grab::ZoomStart(_) => zoom.start = time.min(zoom.end - SHORTEST).max(from),
        Grab::ZoomEnd(_) => zoom.end = time.max(zoom.start + SHORTEST).min(to),
        Grab::Time | Grab::Part { .. } => {}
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

impl Tracks {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            grab: Cell::default(),
            trial: RefCell::default(),
            playhead: CALayer::new(),
            pictures: RefCell::new(vec![None; PICTURES]),
        });
        // SAFETY: `init` of NSView.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setWantsLayer(true);
        if let Some(layer) = this.layer() {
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

    pub fn set_picture(&self, number: usize, picture: Retained<NSImage>) {
        if let Some(place) = self.ivars().pictures.borrow_mut().get_mut(number) {
            *place = Some(picture);
            self.setNeedsDisplay(true);
        }
    }

    /// Moves the line that shows the current moment. Nothing is drawn again for that.
    pub fn show_time(&self, time: f64, length: f64) {
        let x = SIDE + time / length.max(0.001) * self.width();
        // Without this, the line would glide after the video.
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.ivars().playhead.setFrame(NSRect::new(
            NSPoint::new(x - 0.75, RULER - 8.0),
            NSSize::new(1.5, HEIGHT - RULER + 4.0),
        ));
        CATransaction::commit();
    }

    fn width(&self) -> f64 {
        (self.bounds().size.width - 2.0 * SIDE).max(1.0)
    }

    /// The parts to show, which may just be dragged.
    fn cuts(&self, studio: &Studio) -> Cuts {
        let trial = self.ivars().trial.borrow().clone();
        trial.unwrap_or_else(|| studio.cuts())
    }

    /// How many seconds of the video `width` stands for.
    fn seconds(&self, studio: &Studio, width: f64) -> f64 {
        width / self.width() * studio.length()
    }

    fn time_at(&self, studio: &Studio, x: f64) -> f64 {
        self.seconds(studio, x - SIDE).clamp(0.0, studio.length())
    }

    fn area(&self, start: f64, end: f64, (top, height): (f64, f64), length: f64) -> NSRect {
        let place = |time: f64| SIDE + time / length * self.width();
        NSRect::new(
            NSPoint::new(place(start), top),
            NSSize::new((place(end) - place(start)).max(2.0), height),
        )
    }

    /// The zooms that can be seen, with their number and place.
    fn zooms(&self, studio: &Studio) -> Vec<(usize, Zoom, NSRect)> {
        let cuts = self.cuts(studio);
        let zooms = studio.zooms().into_iter().enumerate();
        let zooms = zooms.filter_map(|(i, zoom)| {
            let (start, end) = (cuts.to_video(zoom.start), cuts.to_video(zoom.end));
            // Everything of it may have been cut out.
            (end - start > 0.01).then(|| (i, zoom, self.area(start, end, ZOOMS, cuts.length())))
        });
        zooms.collect()
    }

    /// The parts with their place.
    fn parts(&self, cuts: &Cuts) -> Vec<NSRect> {
        let mut before = 0.0;
        let parts = cuts.parts().iter().map(|part| {
            let area = self.area(before, before + part.length(), VIDEO, cuts.length());
            before += part.length();
            area
        });
        parts.collect()
    }

    fn grab_at(&self, studio: &Studio, point: NSPoint) -> (Grab, Selection) {
        let edges = |area: NSRect| (area.origin.x, area.origin.x + area.size.width);
        if point.y >= ZOOMS.0 {
            let time = studio.cuts().to_recording(self.time_at(studio, point.x));
            for (i, zoom, area) in self.zooms(studio) {
                let (left, right) = edges(area);
                if point.x >= left && point.x <= right {
                    let grab = if point.x - left < EDGE {
                        Grab::ZoomStart(i)
                    } else if right - point.x < EDGE {
                        Grab::ZoomEnd(i)
                    } else {
                        Grab::Zoom(i, time - zoom.start)
                    };
                    return (grab, Selection::Zoom(i));
                }
            }
        } else if point.y >= VIDEO.0 {
            let cuts = studio.cuts();
            for (number, area) in self.parts(&cuts).into_iter().enumerate() {
                let (left, right) = edges(area);
                // The handles reach a bit over the ends of the video.
                if point.x < left - EDGE || point.x > right + EDGE {
                    continue;
                }
                let part = cuts.parts()[number];
                let near = |x: f64| (point.x - x).abs() < EDGE;
                let selection = Selection::Part(number);
                let grab = |is_start, moment| Grab::Part {
                    number,
                    is_start,
                    moment,
                    from: point.x,
                };
                if near(left) {
                    return (grab(true, part.start), selection);
                }
                if near(right) {
                    return (grab(false, part.end), selection);
                }
                if point.x > left && point.x < right {
                    return (Grab::Time, selection);
                }
            }
        }
        (Grab::Time, Selection::Nothing)
    }

    fn draw_tracks(&self, studio: &Studio) {
        let cuts = self.cuts(studio);
        self.draw_ruler(cuts.length());
        let recorded = studio.recorded();
        let parts = self.parts(&cuts);
        for (number, area) in parts.iter().enumerate() {
            let part = cuts.parts()[number];
            self.draw_part(*area, (part.start, part.end), recorded);
            let is_selected = studio.selection() == Selection::Part(number);
            if is_selected {
                let inner = NSRect::new(
                    NSPoint::new(area.origin.x + 1.0, area.origin.y + 1.0),
                    NSSize::new((area.size.width - 2.0).max(1.0), area.size.height - 2.0),
                );
                accent().setStroke();
                let edge = rounded(inner, 7.0);
                edge.setLineWidth(2.0);
                edge.stroke();
            }
            for x in [area.origin.x, area.origin.x + area.size.width - 3.0] {
                let handle = NSRect::new(
                    NSPoint::new(x, area.origin.y + 14.0),
                    NSSize::new(3.0, area.size.height - 28.0),
                );
                grey(1.0).setFill();
                rounded(handle, 1.5).fill();
            }
        }
        let zooms = self.zooms(studio);
        let row = self.area(0.0, 1.0, ZOOMS, 1.0);
        NSColor::colorWithWhite_alpha(1.0, 0.04).setFill();
        rounded(row, 7.0).fill();
        if zooms.is_empty() {
            let hint = "No zooms yet. Add one, or let the wand find your clicks.";
            let at = NSPoint::new(SIDE + 12.0, ZOOMS.0 + 7.0);
            text(hint, at, 11.0, &grey(0.45));
        }
        for (i, zoom, area) in zooms {
            let is_selected = studio.selection() == Selection::Zoom(i);
            let color = accent();
            let color = if is_selected {
                color
            } else {
                color.colorWithAlphaComponent(0.55)
            };
            color.setFill();
            rounded(area, 7.0).fill();
            if area.size.width > 52.0 {
                let at = NSPoint::new(area.origin.x + 12.0, ZOOMS.0 + 7.0);
                text(&format!("{:.1}×", zoom.level), at, 11.0, &grey(1.0));
            }
        }
    }

    fn draw_ruler(&self, length: f64) {
        // About one label for every 90 points.
        let steps = [
            0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0,
        ];
        let room = length * 90.0 / self.width();
        let step = steps.into_iter().find(|step| *step >= room);
        let step = step.unwrap_or(3600.0);
        let mut time = 0.0;
        while time <= length {
            let x = self.area(time, time, VIDEO, length).origin.x;
            if x > self.bounds().size.width - 40.0 {
                // There is no room for the label.
                break;
            }
            let label = if step < 1.0 {
                format!("{time:.1}")
            } else {
                clock(time as u64)
            };
            text(&label, NSPoint::new(x + 4.0, 5.0), 10.0, &grey(0.45));
            grey(0.25).setFill();
            NSRectFill(NSRect::new(NSPoint::new(x, 8.0), NSSize::new(1.0, 8.0)));
            time += step;
        }
    }

    /// Pictures of the video from `start` to `end`, next to each other.
    fn draw_part(&self, area: NSRect, (start, end): (f64, f64), recorded: f64) {
        NSGraphicsContext::saveGraphicsState_class();
        // A gap to the next part.
        let inner = NSRect::new(
            area.origin,
            NSSize::new((area.size.width - 2.0).max(1.0), area.size.height),
        );
        rounded(inner, 8.0).addClip();
        grey(0.16).setFill();
        NSRectFill(area);
        let pictures = self.ivars().pictures.borrow();
        let shape = pictures
            .iter()
            .flatten()
            .next()
            .map(|picture| picture.size());
        if let Some(shape) = shape {
            let height = area.size.height;
            let width = (height * shape.width / shape.height).max(8.0);
            let mut x = area.origin.x;
            while x < area.origin.x + area.size.width {
                let part = (x + width / 2.0 - area.origin.x) / area.size.width;
                let moment = start + (end - start) * part.min(1.0);
                let number = (moment / recorded * PICTURES as f64) as usize;
                let place = NSRect::new(NSPoint::new(x, area.origin.y), NSSize::new(width, height));
                if let Some(Some(picture)) = pictures.get(number.min(PICTURES - 1)) {
                    // SAFETY: no hints, which are optional.
                    unsafe {
                        picture.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                            place,
                            NSRect::ZERO,
                            NSCompositingOperation::SourceOver,
                            1.0,
                            true,
                            None,
                        );
                    }
                }
                x += width;
            }
        }
        NSGraphicsContext::restoreGraphicsState_class();
    }
}

#[cfg(test)]
mod tests {
    use editor::scene::Focus;

    use super::*;

    #[test]
    fn a_dragged_zoom_stays_between_its_neighbors() {
        let zoom = |start, end| Zoom {
            start,
            end,
            level: 2.0,
            focus: Focus::Pointer,
        };
        let after = |grab, time| {
            let mut zooms = [zoom(1.0, 2.0), zoom(4.0, 6.0), zoom(8.0, 9.0)];
            drag(&mut zooms, grab, time, 10.0);
            (zooms[1].start, zooms[1].end, zooms[2].start, zooms[2].end)
        };
        assert_eq!(after(Grab::Zoom(1, 1.0), 6.0), (5.0, 7.0, 8.0, 9.0));
        assert_eq!(after(Grab::Zoom(1, 0.0), 0.0), (2.0, 4.0, 8.0, 9.0));
        assert_eq!(after(Grab::Zoom(1, 0.0), 99.0), (6.0, 8.0, 8.0, 9.0));
        assert_eq!(after(Grab::Zoom(2, 0.0), 99.0), (4.0, 6.0, 9.0, 10.0));
        assert_eq!(after(Grab::ZoomStart(1), 5.9), (5.5, 6.0, 8.0, 9.0));
        assert_eq!(after(Grab::ZoomEnd(1), 9.0), (4.0, 8.0, 8.0, 9.0));
        assert_eq!(after(Grab::ZoomEnd(1), 0.0), (4.0, 4.5, 8.0, 9.0));
    }
}
