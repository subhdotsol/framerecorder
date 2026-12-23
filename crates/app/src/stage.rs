//! The place for the video in the editor. Texts, arrows, pictures and masks can be dragged on it.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSBezierPath, NSColor, NSEvent, NSView};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CAShapeLayer, CATransaction};

use crate::studio::{self, Drag};
use crate::theme::accent;

/// How large a handle is, in points.
const HANDLE: f64 = 11.0;

pub struct Ivars {
    drag: RefCell<Option<Drag>>,
    /// The frame around what is selected, and its handles.
    frame: Retained<CAShapeLayer>,
    handles: Retained<CAShapeLayer>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderStage"]
    #[ivars = Ivars]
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
            let drag = studio::with(|studio| studio.grab(point));
            *self.ivars().drag.borrow_mut() = drag.flatten();
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if let Some(drag) = &*self.ivars().drag.borrow() {
                let point = self.point(event);
                studio::with(|studio| studio.drag(drag, point));
            }
        }
    }
);

impl Stage {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            drag: RefCell::default(),
            frame: CAShapeLayer::new(),
            handles: CAShapeLayer::new(),
        });
        // SAFETY: `init` of NSView.
        unsafe { msg_send![super(this), init] }
    }

    /// Shows the video, and the handles in front of it.
    pub fn show_video(&self, video: &CALayer) {
        let Some(layer) = self.layer() else {
            return;
        };
        let Ivars { frame, handles, .. } = self.ivars();
        let color = accent().CGColor();
        frame.setFillColor(None);
        frame.setStrokeColor(Some(&color));
        frame.setLineWidth(1.5);
        handles.setFillColor(Some(&NSColor::whiteColor().CGColor()));
        handles.setStrokeColor(Some(&color));
        handles.setLineWidth(2.0);
        layer.addSublayer(video);
        layer.addSublayer(frame);
        layer.addSublayer(handles);
    }

    /// Shows a frame through the corners, and a handle at each of the points.
    pub fn show_handles(&self, corners: &[NSPoint], points: &[NSPoint]) {
        let Ivars { frame, handles, .. } = self.ivars();
        let is_empty = points.is_empty();
        if is_empty && handles.isHidden() {
            return;
        }
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        frame.setHidden(is_empty);
        handles.setHidden(is_empty);
        let outline = NSBezierPath::bezierPath();
        for (i, corner) in corners.iter().enumerate() {
            if i == 0 {
                outline.moveToPoint(*corner);
            } else {
                outline.lineToPoint(*corner);
            }
        }
        if !corners.is_empty() {
            outline.closePath();
        }
        frame.setPath(Some(&outline.CGPath()));
        let circles = NSBezierPath::bezierPath();
        for point in points {
            let origin = NSPoint::new(point.x - HANDLE / 2.0, point.y - HANDLE / 2.0);
            let size = NSSize::new(HANDLE, HANDLE);
            circles.appendBezierPathWithOvalInRect(NSRect::new(origin, size));
        }
        handles.setPath(Some(&circles.CGPath()));
        CATransaction::commit();
    }

    fn point(&self, event: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }
}
