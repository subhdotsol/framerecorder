//! The icon bar of the editor. A light follows the mouse from icon to icon, and another one glides
//! to the chosen icon.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect};
use objc2_quartz_core::{CALayer, CAMediaTimingFunction, CATransaction};

use crate::home::{accent, grey};
use crate::widgets::stack;

const GLIDE: f64 = 0.24;
const FADE: f64 = 0.16;
const RADIUS: f64 = 9.0;
/// Between two icons. The light moves on in the middle of it.
const GAP: f64 = 8.0;

pub struct Ivars {
    buttons: Vec<Retained<NSButton>>,
    hover: Retained<CALayer>,
    chosen: Retained<CALayer>,
    hovered: Cell<Option<usize>>,
    choice: Cell<Option<usize>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderRail"]
    #[ivars = Ivars]
    pub struct Rail;

    unsafe impl NSObjectProtocol for Rail {}

    impl Rail {
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.hover(Some(self.convertPoint_fromView(event.locationInWindow(), None)));
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.hover(Some(self.convertPoint_fromView(event.locationInWindow(), None)));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.hover(None);
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            // SAFETY: `layout` of NSView.
            unsafe { let _: () = msg_send![super(self), layout]; }
            // The icons have new places, and the lights are there at once.
            still(|| self.place());
        }
    }
);

/// Changes layers without an animation.
fn still(change: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    change();
    CATransaction::commit();
}

impl Rail {
    /// `buttons` from top to bottom. The ones after `space` other views stay at the bottom.
    pub fn new(
        buttons: Vec<Retained<NSButton>>,
        at_top: usize,
        space: &NSView,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let light = |white| {
            let layer = CALayer::new();
            layer.setBackgroundColor(Some(&grey(white).CGColor()));
            layer.setCornerRadius(RADIUS);
            layer.setOpacity(0.0);
            // Below the icons.
            layer.setZPosition(-1.0);
            layer
        };
        let mut views: Vec<&NSView> = buttons.iter().map(|button| -> &NSView { button }).collect();
        views.insert(at_top, space);
        let list = stack(&views, false, GAP, mtm);
        let this = Self::alloc(mtm).set_ivars(Ivars {
            hover: light(0.13),
            chosen: light(0.17),
            buttons,
            hovered: Cell::default(),
            choice: Cell::default(),
        });
        // SAFETY: `init` of NSView.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setWantsLayer(true);
        if let Some(layer) = this.layer() {
            layer.addSublayer(&this.ivars().hover);
            layer.addSublayer(&this.ivars().chosen);
        }
        crate::home::pin(&list, &this, [0.0; 4]);
        let options = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::ActiveInKeyWindow
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the view outlives its own tracking area.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(&this),
                None,
            )
        };
        this.addTrackingArea(&area);
        this
    }

    /// Glides to an icon, or shows that none is chosen.
    pub fn choose(&self, number: Option<usize>) {
        if self.ivars().choice.replace(number) != number {
            self.glide();
        }
        self.color();
    }

    fn hover(&self, mouse: Option<NSPoint>) {
        let number = mouse.and_then(|mouse| {
            let near = |button: &Retained<NSButton>| {
                let area = self.area(button);
                (area.min().y - GAP / 2.0..area.max().y + GAP / 2.0).contains(&mouse.y)
            };
            self.ivars().buttons.iter().position(near)
        });
        if self.ivars().hovered.replace(number) != number {
            self.glide();
            self.color();
        }
    }

    fn area(&self, button: &NSButton) -> NSRect {
        self.convertRect_fromView(button.bounds(), Some(button))
    }

    fn glide(&self) {
        if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
            return still(|| self.place());
        }
        CATransaction::begin();
        CATransaction::setAnimationDuration(GLIDE);
        // Starts fast and comes to rest softly.
        let curve = CAMediaTimingFunction::functionWithControlPoints(0.2, 0.9, 0.25, 1.0);
        CATransaction::setAnimationTimingFunction(Some(&curve));
        self.place();
        CATransaction::commit();
    }

    /// Puts both lights where they belong. A light that was off comes on in its place instead of
    /// gliding there.
    fn place(&self) {
        let ivars = self.ivars();
        // The chosen icon has its own light already.
        let hovered = ivars
            .hovered
            .get()
            .filter(|_| ivars.hovered != ivars.choice);
        for (light, number) in [(&ivars.hover, hovered), (&ivars.chosen, ivars.choice.get())] {
            if let Some(button) = number.and_then(|number| ivars.buttons.get(number)) {
                let area = self.area(button);
                if light.opacity() == 0.0 {
                    still(|| light.setFrame(area));
                } else {
                    light.setFrame(area);
                }
            }
            CATransaction::begin();
            CATransaction::setAnimationDuration(FADE);
            light.setOpacity(if number.is_some() { 1.0 } else { 0.0 });
            CATransaction::commit();
        }
    }

    fn color(&self) {
        let ivars = self.ivars();
        for (i, button) in ivars.buttons.iter().enumerate() {
            let color = if ivars.choice.get() == Some(i) {
                accent()
            } else if ivars.hovered.get() == Some(i) {
                grey(1.0)
            } else {
                grey(0.7)
            };
            button.setContentTintColor(Some(&color));
        }
    }
}
