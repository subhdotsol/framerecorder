//! A bar of buttons, like the icons of the editor and the sections of the settings. A light follows
//! the mouse from button to button, and another one glides to the chosen one.

use std::cell::Cell;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect};
use objc2_quartz_core::{CALayer, CAMediaTimingFunction, CATransaction};

use crate::theme::{self, accent, grey};
use crate::widgets::stack;

const GLIDE: f64 = 0.24;
const FADE: f64 = 0.16;
const RADIUS: f64 = 9.0;
/// Between two buttons. The light moves on in the middle of it.
pub const GAP: f64 = 8.0;

pub struct Ivars {
    buttons: Vec<Retained<NSButton>>,
    /// Next to each other, instead of below each other.
    is_row: bool,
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
            // The icons only get their new places after this view.
            for view in self.subviews() {
                view.layoutSubtreeIfNeeded();
            }
            // The lights are there at once.
            still(|| self.place());
        }

        // Every window with colored layers has one of these.
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn did_change_appearance(&self) {
            // SAFETY: the same method of NSView.
            unsafe { let _: () = msg_send![super(self), viewDidChangeEffectiveAppearance]; }
            // Later, because the views next to this one do not know the new appearance yet.
            DispatchQueue::main().exec_async(theme::refresh);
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
        let mut views: Vec<&NSView> = buttons.iter().map(|button| -> &NSView { button }).collect();
        views.insert(at_top, space);
        let list = stack(&views, false, GAP, mtm);
        Self::around(&list, buttons, false, mtm)
    }

    /// `buttons` from left to right.
    pub fn row(buttons: Vec<Retained<NSButton>>, mtm: MainThreadMarker) -> Retained<Self> {
        let views: Vec<&NSView> = buttons.iter().map(|button| -> &NSView { button }).collect();
        let list = stack(&views, true, GAP, mtm);
        Self::around(&list, buttons, true, mtm)
    }

    /// `list` contains the buttons.
    fn around(
        list: &NSView,
        buttons: Vec<Retained<NSButton>>,
        is_row: bool,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            buttons,
            is_row,
            hover: CALayer::new(),
            chosen: CALayer::new(),
            hovered: Cell::default(),
            choice: Cell::default(),
        });
        // SAFETY: `init` of NSView.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setWantsLayer(true);
        for (light, white) in [(&this.ivars().hover, 0.13), (&this.ivars().chosen, 0.17)] {
            theme::color_layer(light, &this, &grey(white));
            light.setCornerRadius(RADIUS);
            light.setOpacity(0.0);
            // Below the icons.
            light.setZPosition(-1.0);
            if let Some(layer) = this.layer() {
                layer.addSublayer(light);
            }
        }
        crate::home::pin(list, &this, [0.0; 4]);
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

    pub fn choice(&self) -> Option<usize> {
        self.ivars().choice.get()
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
                let (min, max) = (self.area(button).min(), self.area(button).max());
                let (min, max, mouse) = if self.ivars().is_row {
                    (min.x, max.x, mouse.x)
                } else {
                    (min.y, max.y, mouse.y)
                };
                (min - GAP / 2.0..max + GAP / 2.0).contains(&mouse)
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
