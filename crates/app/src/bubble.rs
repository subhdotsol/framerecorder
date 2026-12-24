//! The floating picture of the camera. It can be dragged anywhere, and is never in a recording:
//! the camera has its own file, so that it can still be moved and resized afterwards.

use capture::Camera;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_core_foundation::CGAffineTransform;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use crate::lang::t;
use crate::theme;

const SIDE: f64 = 200.0;
/// Distance from the corner of the screen.
const MARGIN: f64 = 40.0;

/// The camera is on for as long as this exists.
pub struct Bubble {
    pub camera: Camera,
    window: Retained<NSPanel>,
}

impl Bubble {
    pub fn new(camera: Camera, mtm: MainThreadMarker) -> Self {
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(SIDE, SIDE));
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setTitle(&NSString::from_str(t("Camera")));
        window.setAppearance(theme::dark().as_deref());
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setLevel(NSFloatingWindowLevel);
        window.setHidesOnDeactivate(false);
        window.setMovableByWindowBackground(true);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        // SAFETY: we own the window, so closing it must not free it.
        unsafe { window.setReleasedWhenClosed(false) };

        let view = NSView::initWithFrame(NSView::alloc(mtm), frame);
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(SIDE / 2.0);
            layer.setMasksToBounds(true);
            // Until the first picture is there.
            layer.setBackgroundColor(Some(&NSColor::blackColor().CGColor()));
            let picture = camera.preview();
            // Like a mirror.
            picture.setAffineTransform(CGAffineTransform {
                a: -1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                tx: 0.0,
                ty: 0.0,
            });
            picture.setFrame(frame);
            layer.addSublayer(&picture);
        }
        window.setContentView(Some(&view));
        if let Some(screen) = NSScreen::mainScreen(mtm) {
            let area = screen.visibleFrame();
            let origin = NSPoint::new(area.origin.x + MARGIN, area.origin.y + MARGIN);
            window.setFrameOrigin(origin);
        }
        window.orderFrontRegardless();
        Self { camera, window }
    }
}

impl Drop for Bubble {
    fn drop(&mut self) {
        self.window.orderOut(None);
    }
}
