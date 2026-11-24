//! The place for the video in the editor. Texts can be dragged on it.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSEvent, NSView};
use objc2_foundation::{NSObjectProtocol, NSPoint};

use crate::studio;

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderStage"]
    /// The number of the text that is dragged, and how far its middle is from the pointer.
    #[ivars = Cell<Option<(usize, [f32; 2])>>]
    pub struct Stage;

    unsafe impl NSObjectProtocol for Stage {}

    impl Stage {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        // A drag here must not move the window.
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.point(event);
            let grab = studio::with(|studio| studio.grab_note(point));
            self.ivars().set(grab.flatten());
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if let Some((number, offset)) = self.ivars().get() {
                let point = self.point(event);
                studio::with(|studio| studio.move_note(number, point, offset));
            }
        }
    }
);

impl Stage {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Cell::default());
        // SAFETY: `init` of NSView.
        unsafe { msg_send![super(this), init] }
    }

    fn point(&self, event: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }
}
