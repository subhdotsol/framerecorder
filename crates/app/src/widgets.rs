//! Controls and layout that the editor and the settings share.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};

use crate::home::{accent, color_view, grey, label};
use crate::panel::{icon_symbol, symbol};

const BAR_HEIGHT: f64 = 16.0;
const KNOB_WIDTH: f64 = 22.0;

define_class!(
    #[unsafe(super(NSSliderCell))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderSliderCell"]
    /// A thick bar that is filled up to a white knob.
    struct BarCell;

    impl BarCell {
        #[unsafe(method(barRectFlipped:))]
        fn bar_rect(&self, _: bool) -> NSRect {
            self.bar()
        }

        #[unsafe(method(knobRectFlipped:))]
        fn knob_rect(&self, _: bool) -> NSRect {
            self.knob()
        }

        #[unsafe(method(drawBarInside:flipped:))]
        fn draw_bar(&self, _: NSRect, _: bool) {
            let bar = self.bar();
            grey(0.17).setFill();
            round(bar).fill();
            let end = self.knob();
            let width = end.origin.x + end.size.width - bar.origin.x;
            accent().setFill();
            round(NSRect::new(bar.origin, NSSize::new(width, bar.size.height))).fill();
        }

        #[unsafe(method(drawKnob:))]
        fn draw_knob(&self, _: NSRect) {
            let knob = self.knob();
            let origin = NSPoint::new(knob.origin.x + 1.5, knob.origin.y + 1.5);
            let size = NSSize::new(knob.size.width - 3.0, knob.size.height - 3.0);
            NSColor::whiteColor().setFill();
            round(NSRect::new(origin, size)).fill();
        }
    }
);

fn round(area: NSRect) -> Retained<NSBezierPath> {
    let radius = area.size.height / 2.0;
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, radius, radius)
}

impl BarCell {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        // SAFETY: `init` of NSSliderCell.
        unsafe { msg_send![Self::alloc(mtm), init] }
    }

    fn bar(&self) -> NSRect {
        // SAFETY: a slider lives longer than its cell.
        let view = unsafe { self.controlView() };
        let all = view.map_or(NSRect::ZERO, |view| view.bounds());
        let y = ((all.size.height - BAR_HEIGHT) / 2.0).round();
        NSRect::new(
            NSPoint::new(0.0, y),
            NSSize::new(all.size.width, BAR_HEIGHT),
        )
    }

    fn knob(&self) -> NSRect {
        let bar = self.bar();
        let range = self.maxValue() - self.minValue();
        let part = ((self.doubleValue() - self.minValue()) / range).clamp(0.0, 1.0);
        let x = (bar.size.width - KNOB_WIDTH) * part;
        NSRect::new(
            NSPoint::new(x, bar.origin.y),
            NSSize::new(KNOB_WIDTH, BAR_HEIGHT),
        )
    }
}

pub fn slider(
    name: &str,
    (min, max): (f64, f64),
    width: f64,
    mtm: MainThreadMarker,
) -> Retained<NSSlider> {
    let slider = NSSlider::initWithFrame(NSSlider::alloc(mtm), NSRect::ZERO);
    slider.setCell(Some(&BarCell::new(mtm)));
    slider.setMinValue(min);
    slider.setMaxValue(max);
    slider.setContinuous(true);
    slider.setAccessibilityLabel(Some(&NSString::from_str(name)));
    slider
        .widthAnchor()
        .constraintEqualToConstant(width)
        .setActive(true);
    slider
        .heightAnchor()
        .constraintEqualToConstant(BAR_HEIGHT + 2.0)
        .setActive(true);
    slider
}

pub fn stack(
    views: &[&NSView],
    is_row: bool,
    spacing: f64,
    mtm: MainThreadMarker,
) -> Retained<NSStackView> {
    let stack = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    if !is_row {
        stack.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        stack.setAlignment(NSLayoutAttribute::Leading);
    }
    stack.setSpacing(spacing);
    stack
}

/// Takes up all the space that the other views in a row leave.
pub fn spacer(mtm: MainThreadMarker) -> Retained<NSView> {
    let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
    for direction in [
        NSLayoutConstraintOrientation::Horizontal,
        NSLayoutConstraintOrientation::Vertical,
    ] {
        view.setContentHuggingPriority_forOrientation(1.0, direction);
    }
    view
}

/// `views` in rows of `columns`.
pub fn grid(
    views: &[Retained<NSButton>],
    columns: usize,
    spacing: f64,
    mtm: MainThreadMarker,
) -> Retained<NSStackView> {
    let rows: Vec<_> = views
        .chunks(columns)
        .map(|row| {
            let row: Vec<&NSView> = row.iter().map(|button| -> &NSView { button }).collect();
            stack(&row, true, spacing, mtm)
        })
        .collect();
    let rows: Vec<&NSView> = rows.iter().map(|row| -> &NSView { row }).collect();
    stack(&rows, false, spacing, mtm)
}

/// Gives a flat button its size and color.
fn flat(button: &NSButton, size: NSSize, white: f64) {
    button.setBordered(false);
    button
        .widthAnchor()
        .constraintEqualToConstant(size.width)
        .setActive(true);
    button
        .heightAnchor()
        .constraintEqualToConstant(size.height)
        .setActive(true);
    color_view(button, &grey(white), 7.0);
}

/// A button that only shows a picture. `target` has to implement `action`, and has to live as
/// long as the app.
pub fn picture_button(
    name: &str,
    size: NSSize,
    target: &AnyObject,
    action: Sel,
    mtm: MainThreadMarker,
) -> Retained<NSButton> {
    // SAFETY: see above.
    let button = unsafe {
        NSButton::buttonWithImage_target_action(&NSImage::new(), Some(target), Some(action), mtm)
    };
    flat(&button, size, 0.15);
    button.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    button.setAccessibilityLabel(Some(&NSString::from_str(name)));
    button.setToolTip(Some(&NSString::from_str(name)));
    button
}

/// The same with an icon.
pub fn icon_button(
    icon: &str,
    name: &str,
    size: NSSize,
    target: &AnyObject,
    action: Sel,
    mtm: MainThreadMarker,
) -> Retained<NSButton> {
    let button = picture_button(name, size, target, action, mtm);
    button.setImage(Some(&icon_symbol(icon, name)));
    button.setImageScaling(NSImageScaling::ScaleNone);
    button.setContentTintColor(Some(&grey(0.85)));
    color_view(&button, &NSColor::clearColor(), 7.0);
    button
}

/// The same with a short text.
pub fn text_button(
    name: &str,
    size: NSSize,
    target: &AnyObject,
    action: Sel,
    mtm: MainThreadMarker,
) -> Retained<NSButton> {
    let title = NSString::from_str(name);
    // SAFETY: see above.
    let button =
        unsafe { NSButton::buttonWithTitle_target_action(&title, Some(target), Some(action), mtm) };
    flat(&button, size, 0.15);
    fit_text(&button, size.width);
    button
}

/// Uses the largest letters with which the title fits. Some languages need more room than others.
fn fit_text(button: &NSButton, width: f64) {
    for size in [12.0, 11.0, 10.0, 9.0] {
        button.setFont(Some(&NSFont::systemFontOfSize(size)));
        if button.attributedTitle().size().width <= width - 8.0 {
            return;
        }
    }
    // The whole title can still be read.
    button.setToolTip(Some(&button.title()));
}

/// Shows whether a button is the chosen one of its group.
pub fn mark(button: &NSButton, is_chosen: bool) {
    if let Some(layer) = button.layer() {
        layer.setBorderWidth(if is_chosen { 2.0 } else { 0.0 });
        layer.setBorderColor(Some(&accent().CGColor()));
    }
    let has_text = !button.title().is_empty();
    if has_text {
        button.setContentTintColor(Some(&grey(if is_chosen { 1.0 } else { 0.7 })));
    }
}

/// A switch with its name on the left, as wide as `width`.
pub fn switch_row(
    name: &str,
    width: f64,
    mtm: MainThreadMarker,
) -> (Retained<NSStackView>, Retained<NSSwitch>) {
    let switch = NSSwitch::initWithFrame(NSSwitch::alloc(mtm), NSRect::ZERO);
    switch.setControlSize(NSControlSize::Small);
    switch.setAccessibilityLabel(Some(&NSString::from_str(name)));
    let text = label(name, 12.0, false, 0.75, mtm);
    let row = stack(&[&text, &spacer(mtm), &switch], true, 8.0, mtm);
    row.widthAnchor()
        .constraintEqualToConstant(width)
        .setActive(true);
    (row, switch)
}

/// A control below its name.
pub fn named(name: &str, control: &NSView, mtm: MainThreadMarker) -> Retained<NSStackView> {
    stack(
        &[&label(name, 12.0, true, 0.9, mtm), control],
        false,
        7.0,
        mtm,
    )
}

pub fn small_symbol(name: &str) -> Retained<NSImage> {
    symbol(name, "")
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderPage"]
    /// Starts at the top when it is scrolled.
    pub struct Page;

    impl Page {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl Page {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        // SAFETY: `init` of NSView.
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

/// `content` in the middle of a scroll view, which is as large as its place.
pub fn scrolling(content: &NSView, margin: f64, mtm: MainThreadMarker) -> Retained<NSScrollView> {
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::ZERO);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setScrollerStyle(NSScrollerStyle::Overlay);
    let page = Page::new(mtm);
    content.setTranslatesAutoresizingMaskIntoConstraints(false);
    page.addSubview(content);
    page.setTranslatesAutoresizingMaskIntoConstraints(false);
    scroll.setDocumentView(Some(&page));
    let constraints = [
        content
            .topAnchor()
            .constraintEqualToAnchor_constant(&page.topAnchor(), margin),
        content
            .bottomAnchor()
            .constraintEqualToAnchor_constant(&page.bottomAnchor(), -margin),
        content
            .centerXAnchor()
            .constraintEqualToAnchor(&page.centerXAnchor()),
        page.widthAnchor()
            .constraintEqualToAnchor(&scroll.contentView().widthAnchor()),
    ];
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints));
    scroll
}

/// A square with two colors, from the top left to the bottom right.
pub fn swatch(from: [f32; 3], to: [f32; 3], size: NSSize) -> Retained<NSImage> {
    let color = |[r, g, b]: [f32; 3]| {
        NSColor::colorWithSRGBRed_green_blue_alpha(r.into(), g.into(), b.into(), 1.0)
    };
    let draw = block2::RcBlock::new(move |area: NSRect| {
        let shape = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, 7.0, 7.0);
        let colors = NSGradient::initWithStartingColor_endingColor(
            NSGradient::alloc(),
            &color(from),
            &color(to),
        );
        if let Some(colors) = colors {
            colors.drawInBezierPath_angle(&shape, -45.0);
        }
        objc2::runtime::Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(size, false, &draw)
}
