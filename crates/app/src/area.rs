//! Selecting part of a screen: a dimmed overlay on every screen to draw, move and resize an area.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSEdgeInsets, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, ns_string,
};

use crate::lang::{fill, t};
use crate::theme;

/// Smaller areas are most likely a mistake.
const MIN_SIDE: f64 = 32.0;
/// How far from an edge or corner the pointer still takes hold of it.
const REACH: f64 = 8.0;
const HANDLE: f64 = 8.0;
const LINE: f64 = 2.0;
const DIM: f64 = 0.4;
/// Distance of the buttons from the area and from the edges of the screen.
const GAP: f64 = 12.0;
const CORNER_RADIUS: f64 = 10.0;

/// A part of a screen in whole points, from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub display: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    fn rect(self) -> NSRect {
        let [x, y, width, height] = [self.x, self.y, self.width, self.height].map(f64::from);
        NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
    }
}

/// What a drag changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grab {
    /// Draws a new area from here.
    New(NSPoint),
    /// Moves the area. This is the pointer's distance from its origin.
    Move(NSPoint),
    /// Moves the left or right edge, and the top or bottom one.
    Edges {
        left: bool,
        right: bool,
        top: bool,
        bottom: bool,
    },
}

/// What a press at `point` takes hold of.
pub fn grab_at(area: Option<NSRect>, point: NSPoint) -> Grab {
    let Some(area) = area else {
        return Grab::New(point);
    };
    let (min, max) = (area.min(), area.max());
    let is_near = |value: f64, edge: f64| (value - edge).abs() <= REACH;
    let is_within = |value: f64, from: f64, to: f64| value >= from - REACH && value <= to + REACH;
    if !is_within(point.x, min.x, max.x) || !is_within(point.y, min.y, max.y) {
        return Grab::New(point);
    }
    let (left, top) = (is_near(point.x, min.x), is_near(point.y, min.y));
    let (right, bottom) = (is_near(point.x, max.x), is_near(point.y, max.y));
    if left || right || top || bottom {
        Grab::Edges {
            left,
            right: right && !left,
            top,
            bottom: bottom && !top,
        }
    } else {
        Grab::Move(NSPoint::new(point.x - min.x, point.y - min.y))
    }
}

/// `area` after a drag to `point`. It stays on the screen, which is `size` large.
pub fn drag(grab: Grab, area: Option<NSRect>, point: NSPoint, size: NSSize) -> NSRect {
    let x = point.x.clamp(0.0, size.width);
    let y = point.y.clamp(0.0, size.height);
    let between = |a: NSPoint, b: NSPoint| {
        let origin = NSPoint::new(a.x.min(b.x), a.y.min(b.y));
        NSRect::new(origin, NSSize::new((a.x - b.x).abs(), (a.y - b.y).abs()))
    };
    let area = area.unwrap_or(NSRect::ZERO);
    let (mut min, mut max) = (area.min(), area.max());
    match grab {
        Grab::New(start) => between(start, NSPoint::new(x, y)),
        Grab::Move(offset) => {
            let limit = |value: f64, length: f64, all: f64| value.clamp(0.0, all - length);
            let x = limit(point.x - offset.x, area.size.width, size.width);
            let y = limit(point.y - offset.y, area.size.height, size.height);
            NSRect::new(NSPoint::new(x, y), area.size)
        }
        Grab::Edges {
            left,
            right,
            top,
            bottom,
        } => {
            // An edge stops before the one opposite.
            if left {
                min.x = x.min(max.x - MIN_SIDE);
            }
            if right {
                max.x = x.max(min.x + MIN_SIDE);
            }
            if top {
                min.y = y.min(max.y - MIN_SIDE);
            }
            if bottom {
                max.y = y.max(min.y + MIN_SIDE);
            }
            between(min, max)
        }
    }
}

/// Darkens `all` except for `area`, which gets an edge and handles.
pub fn draw_frame(all: NSRect, area: Option<NSRect>, dim: f64) {
    NSColor::colorWithWhite_alpha(0.0, dim).setFill();
    // Not `NSRectFill`, which would replace what is below in a view without its own window.
    NSRectFillUsingOperation(all, NSCompositingOperation::Copy);
    let Some(area) = area else {
        return;
    };
    NSRectFillUsingOperation(area, NSCompositingOperation::Clear);
    let color = NSColor::controlAccentColor();
    color.setFill();
    // Around the area, not over its edge.
    let origin = NSPoint::new(area.origin.x - LINE, area.origin.y - LINE);
    let size = NSSize::new(area.size.width + 2.0 * LINE, area.size.height + 2.0 * LINE);
    NSFrameRectWithWidth(NSRect::new(origin, size), LINE);
    let (min, max) = (area.min(), area.max());
    for x in [min.x, area.mid().x, max.x] {
        for y in [min.y, area.mid().y, max.y] {
            if (x, y) != (area.mid().x, area.mid().y) {
                let half = HANDLE / 2.0;
                let origin = NSPoint::new(x - half, y - half);
                let handle = NSRect::new(origin, NSSize::new(HANDLE, HANDLE));
                NSBezierPath::bezierPathWithOvalInRect(handle).fill();
            }
        }
    }
}

type Done = Box<dyn Fn(Option<Area>)>;

struct Shared {
    /// Called once, with the area or with nothing after a cancel.
    done: RefCell<Option<Done>>,
    /// All overlays, which also hold this. Emptied at the end.
    overlays: RefCell<Vec<Retained<Overlay>>>,
}

struct Ivars {
    shared: Rc<Shared>,
    display: u32,
    /// Pixels per point.
    scale: f64,
    area: Cell<Option<NSRect>>,
    grab: Cell<Option<Grab>>,
    controls: OnceCell<Controls>,
}

struct Controls {
    bar: Retained<NSStackView>,
    label: Retained<NSTextField>,
    cancel: Retained<NSButton>,
    confirm: Retained<NSButton>,
}

define_class!(
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderAreaPanel"]
    struct KeyPanel;

    impl KeyPanel {
        // Borderless panels do not get the keyboard otherwise, and Escape has to work.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
    }
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderAreaOverlay"]
    #[ivars = Ivars]
    struct Overlay;

    unsafe impl NSObjectProtocol for Overlay {}

    impl Overlay {
        // From the top left corner, as ScreenCaptureKit counts.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            self.addCursorRect_cursor(self.bounds(), &NSCursor::crosshairCursor());
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            draw_frame(self.bounds(), self.ivars().area.get(), DIM);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            // There is only one area, on one screen.
            for other in self.ivars().shared.overlays.borrow().iter() {
                if !std::ptr::eq(&**other, self) {
                    other.set_area(None);
                }
            }
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let grab = grab_at(self.ivars().area.get(), point);
            self.ivars().grab.set(Some(grab));
            if matches!(grab, Grab::New(_)) {
                self.set_area(None);
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if let Some(grab) = self.ivars().grab.get() {
                let point = self.convertPoint_fromView(event.locationInWindow(), None);
                let area = self.ivars().area.get();
                self.set_area(Some(drag(grab, area, point, self.bounds().size)));
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _: &NSEvent) {
            self.ivars().grab.set(None);
            let is_too_small = |area: &NSRect| {
                area.size.width < MIN_SIDE || area.size.height < MIN_SIDE
            };
            if self.ivars().area.get().is_some_and(|area| is_too_small(&area)) {
                self.set_area(None);
            } else {
                self.update_controls();
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _: &NSEvent) {
            self.finish(None);
        }

        #[unsafe(method(cancelArea:))]
        fn cancel(&self, _: Option<&AnyObject>) {
            self.finish(None);
        }

        #[unsafe(method(useArea:))]
        fn use_area(&self, _: Option<&AnyObject>) {
            let Some(area) = self.ivars().area.get() else {
                return;
            };
            let (min, max) = (area.min(), area.max());
            let [x, y, right, bottom] = [min.x, min.y, max.x, max.y].map(|v| v.round() as u32);
            self.finish(Some(Area {
                display: self.ivars().display,
                x,
                y,
                width: right - x,
                height: bottom - y,
            }));
        }
    }
);

impl Overlay {
    fn new(
        shared: Rc<Shared>,
        display: u32,
        screen: &NSScreen,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            shared,
            display,
            scale: screen.backingScaleFactor(),
            area: Cell::default(),
            grab: Cell::default(),
            controls: OnceCell::new(),
        });
        let frame = NSRect::new(NSPoint::ZERO, screen.frame().size);
        // SAFETY: `initWithFrame:` of NSView.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        // Its buttons are dark over every background, like the floating controls.
        this.setAppearance(theme::dark().as_deref());
        this.add_controls();
        this
    }

    fn add_controls(&self) {
        let mtm = self.mtm();
        let label = NSTextField::labelWithString(ns_string!(""), mtm);
        // SAFETY: `self` implements both actions, and the buttons are inside of it.
        let (confirm, cancel) = unsafe {
            let confirm = NSButton::buttonWithTitle_target_action(
                &NSString::from_str(t("Use Area")),
                Some(self),
                Some(sel!(useArea:)),
                mtm,
            );
            let cancel = NSButton::buttonWithTitle_target_action(
                &NSString::from_str(t("Cancel")),
                Some(self),
                Some(sel!(cancelArea:)),
                mtm,
            );
            (confirm, cancel)
        };
        confirm.setKeyEquivalent(ns_string!("\r"));
        cancel.setKeyEquivalent(ns_string!("\u{1b}"));
        let views: [&NSView; 3] = [&label, &cancel, &confirm];
        let bar = NSStackView::stackViewWithViews(&NSArray::from_slice(&views), mtm);
        bar.setEdgeInsets(NSEdgeInsets {
            top: GAP,
            left: GAP,
            bottom: GAP,
            right: GAP,
        });
        bar.setTranslatesAutoresizingMaskIntoConstraints(true);
        self.addSubview(&bar);
        theme::color_view(&bar, &NSColor::windowBackgroundColor(), CORNER_RADIUS);
        let _ = self.ivars().controls.set(Controls {
            bar,
            label,
            cancel,
            confirm,
        });
        self.update_controls();
    }

    fn set_area(&self, area: Option<NSRect>) {
        if self.ivars().area.replace(area) != area {
            self.setNeedsDisplay(true);
            self.update_controls();
        }
    }

    /// Shows the size of the area and puts the buttons next to it.
    fn update_controls(&self) {
        let Some(controls) = self.ivars().controls.get() else {
            return;
        };
        let area = self.ivars().area.get();
        let text = match area {
            None => t("Drag to select an area").into(),
            Some(area) => {
                let pixels = |points: f64| (points * self.ivars().scale).round().to_string();
                fill(
                    t("{} × {} pixels"),
                    &[&pixels(area.size.width), &pixels(area.size.height)],
                )
            }
        };
        controls.label.setStringValue(&NSString::from_str(&text));
        // Not in the way while drawing.
        let is_dragging = area.is_some() && self.ivars().grab.get().is_some();
        controls.cancel.setHidden(is_dragging);
        controls.confirm.setHidden(is_dragging || area.is_none());

        controls.bar.layoutSubtreeIfNeeded();
        let size = controls.bar.fittingSize();
        let all = self.bounds().size;
        let origin = match area {
            None => NSPoint::new(
                (all.width - size.width) / 2.0,
                (all.height - size.height) / 2.0,
            ),
            Some(area) => {
                let (min, max) = (area.min(), area.max());
                let x = (min.x + max.x - size.width) / 2.0;
                let x = x.clamp(GAP, (all.width - size.width - GAP).max(GAP));
                // Below the area, or above it, or inside if there is no room.
                let below = max.y + GAP;
                let above = min.y - GAP - size.height;
                let y = if below + size.height + GAP <= all.height {
                    below
                } else if above >= GAP {
                    above
                } else {
                    max.y - GAP - size.height
                };
                NSPoint::new(x, y)
            }
        };
        controls.bar.setFrame(NSRect::new(origin, size));
    }

    fn finish(&self, area: Option<Area>) {
        let done = self.ivars().shared.done.borrow_mut().take();
        if let Some(done) = done {
            done(area);
        }
    }
}

/// An area selection in progress. Dropping it removes the overlays.
pub struct Selection {
    shared: Rc<Shared>,
    panels: Vec<Retained<KeyPanel>>,
}

impl Selection {
    /// Starts with `current`, which can then be changed. `done` gets the result, and should drop
    /// this selection.
    pub fn start(
        current: Option<Area>,
        screens: &[(u32, Retained<NSScreen>)],
        done: impl Fn(Option<Area>) + 'static,
        mtm: MainThreadMarker,
    ) -> Self {
        let shared = Rc::new(Shared {
            done: RefCell::new(Some(Box::new(done))),
            overlays: RefCell::default(),
        });
        let mut overlays = Vec::new();
        let mut panels = Vec::new();
        for (display, screen) in screens {
            let overlay = Overlay::new(shared.clone(), *display, screen, mtm);
            if let Some(area) = current.filter(|area| area.display == *display) {
                overlay.set_area(Some(area.rect()));
            }
            let panel = panel(screen, &overlay, mtm);
            panel.orderFrontRegardless();
            overlays.push(overlay);
            panels.push(panel);
        }
        *shared.overlays.borrow_mut() = overlays;
        // The keyboard goes to the screen with the pointer. The user's app stays active.
        let pointer = NSEvent::mouseLocation();
        let is_under_pointer = |panel: &&Retained<KeyPanel>| {
            let (min, max) = (panel.frame().min(), panel.frame().max());
            (min.x..max.x).contains(&pointer.x) && (min.y..max.y).contains(&pointer.y)
        };
        if let Some(panel) = panels.iter().find(is_under_pointer).or(panels.first()) {
            panel.makeKeyWindow();
        }
        Self { shared, panels }
    }
}

impl Drop for Selection {
    fn drop(&mut self) {
        for panel in &self.panels {
            panel.orderOut(None);
        }
        self.shared.overlays.borrow_mut().clear();
    }
}

fn panel(screen: &NSScreen, overlay: &Overlay, mtm: MainThreadMarker) -> Retained<KeyPanel> {
    let panel = KeyPanel::alloc(mtm).set_ivars(());
    // SAFETY: the initializer of NSPanel.
    let panel: Retained<KeyPanel> = unsafe {
        msg_send![
            super(panel),
            initWithContentRect: screen.frame(),
            styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered,
            defer: false,
        ]
    };
    panel.setLevel(NSPopUpMenuWindowLevel);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    // Clicks would otherwise go through the clear part.
    panel.setIgnoresMouseEvents(false);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    // SAFETY: we own the window, so closing it must not free it.
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setContentView(Some(overlay));
    panel.setFrame_display(screen.frame(), true);
    panel
}
