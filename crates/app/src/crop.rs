//! The frame over the preview that chooses which part of the recording to show.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};

use crate::area::{Grab, drag, draw_frame, grab_at};

pub struct Ivars {
    /// In points of this view.
    area: Cell<NSRect>,
    grab: Cell<Option<Grab>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderCrop"]
    #[ivars = Ivars]
    pub struct Crop;

    unsafe impl NSObjectProtocol for Crop {}

    impl Crop {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            draw_frame(self.bounds(), Some(self.ivars().area.get()), 0.55);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            // Outside of the frame, a click does nothing. There always is a frame.
            let grab = grab_at(Some(self.ivars().area.get()), point);
            self.ivars().grab.set(Some(grab).filter(|grab| !matches!(grab, Grab::New(_))));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if let Some(grab) = self.ivars().grab.get() {
                let point = self.convertPoint_fromView(event.locationInWindow(), None);
                let area = &self.ivars().area;
                area.set(drag(grab, Some(area.get()), point, self.bounds().size));
                self.setNeedsDisplay(true);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _: &NSEvent) {
            self.ivars().grab.set(None);
        }
    }
);

impl Crop {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            area: Cell::new(NSRect::ZERO),
            grab: Cell::default(),
        });
        // SAFETY: `init` of NSView.
        unsafe { msg_send![super(this), init] }
    }

    /// The chosen part: left, top, width and height, from 0 to 1.
    pub fn part(&self) -> [f32; 4] {
        let (area, all) = (self.ivars().area.get(), self.bounds().size);
        if all.width < 1.0 || area.size.width < 1.0 {
            return [0.0, 0.0, 1.0, 1.0];
        }
        [
            (area.origin.x / all.width) as f32,
            (area.origin.y / all.height) as f32,
            (area.size.width / all.width) as f32,
            (area.size.height / all.height) as f32,
        ]
    }

    /// Covers `frame`, which shows the whole recording, and starts with `part` of it.
    pub fn place(&self, frame: NSRect, part: [f32; 4]) {
        self.setFrame(frame);
        let [x, y, width, height] = part.map(f64::from);
        let all = frame.size;
        self.ivars().area.set(NSRect::new(
            NSPoint::new(x * all.width, y * all.height),
            NSSize::new(width * all.width, height * all.height),
        ));
        self.setNeedsDisplay(true);
    }
}
