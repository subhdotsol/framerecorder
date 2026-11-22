//! The colors of the app, in light and in dark.
//!
//! Colors for text, icons and drawing change by themselves with the appearance of their view.
//! Layers hold plain ones, so this remembers what they show and sets it again after a change.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;

use block2::{RcBlock, StackBlock};
use objc2::rc::{Retained, Weak};
use objc2_app_kit::*;
use objc2_foundation::NSArray;
use objc2_quartz_core::{CALayer, CATransaction};

use crate::app::text_setting;

/// The setting: one of these two, or nothing to look like the rest of the Mac.
pub const APPEARANCE: &str = "appearance";
pub const LIGHT: &str = "light";
pub const DARK: &str = "dark";

/// Greys of the dark look, and what each becomes in the light one. The ones between are mixed.
/// Backgrounds stay close together, and texts stay readable on all of them.
const GREYS: [(f64, f64); 7] = [
    (0.0, 1.0),
    (0.1, 0.96),
    (0.2, 0.88),
    (0.3, 0.76),
    (0.45, 0.44),
    (0.6, 0.34),
    (1.0, 0.07),
];

/// The light counterpart of a grey of the dark look.
fn lit(white: f64) -> f64 {
    let end = GREYS.partition_point(|(dark, _)| *dark < white);
    let end = end.clamp(1, GREYS.len() - 1);
    let ((from, start), (to, stop)) = (GREYS[end - 1], GREYS[end]);
    start + (stop - start) * (white - from) / (to - from)
}

fn is_dark(appearance: &NSAppearance) -> bool {
    // SAFETY: constants.
    let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let best = appearance.bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[light, dark]));
    best.is_some_and(|best| &*best == dark)
}

/// A grey by its place in the dark look: 0 is the farthest back, and 1 is the most important text.
/// In the light look it is the other way around.
pub fn grey(white: f64) -> Retained<NSColor> {
    let light = NSColor::colorWithWhite_alpha(lit(white), 1.0);
    let dark = NSColor::colorWithWhite_alpha(white, 1.0);
    let choose = RcBlock::new(move |appearance: NonNull<NSAppearance>| {
        // SAFETY: AppKit passes a valid appearance.
        let is_dark = is_dark(unsafe { appearance.as_ref() });
        let color = if is_dark { &dark } else { &light };
        // The block keeps both colors, and lives as long as the color that it belongs to.
        NonNull::from(&**color)
    });
    // SAFETY: the block returns a valid color.
    unsafe { NSColor::colorWithName_dynamicProvider(None, &choose) }
}

/// White in both looks, for what is on the accent color or on a video.
pub fn white() -> Retained<NSColor> {
    NSColor::whiteColor()
}

pub fn accent() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.23, 0.51, 0.96, 1.0)
}

/// For what floats over the windows of other apps, and stays dark over all of them.
pub fn dark() -> Option<Retained<NSAppearance>> {
    // SAFETY: a constant.
    NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua })
}

/// Which color of a layer.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Back,
    Edge,
}

/// A color that a layer shows.
struct Paint {
    layer: Weak<CALayer>,
    /// The layer has the appearance of this view.
    view: Weak<NSView>,
    color: Retained<NSColor>,
}

/// Colors of layers that are gone are only removed when there are this many.
const FEW: usize = 256;

struct Paints {
    /// By the address of the layer.
    all: HashMap<(*const CALayer, Part), Paint>,
    /// How many there may be before the next cleanup.
    limit: usize,
}

thread_local! {
    static PAINTS: RefCell<Paints> = RefCell::new(Paints {
        all: HashMap::new(),
        limit: FEW,
    });
}

fn paint(layer: &CALayer, view: &NSView, color: &NSColor, part: Part) {
    let resolve = StackBlock::new(|| {
        let color = color.CGColor();
        match part {
            Part::Back => layer.setBackgroundColor(Some(&color)),
            Part::Edge => layer.setBorderColor(Some(&color)),
        }
    });
    view.effectiveAppearance()
        .performAsCurrentDrawingAppearance(&resolve);
}

fn keep_painted(layer: &CALayer, view: &NSView, color: &NSColor, part: Part) {
    paint(layer, view, color, part);
    let new = Paint {
        layer: Weak::new(layer),
        view: Weak::new(view),
        color: color.into(),
    };
    PAINTS.with_borrow_mut(|paints| {
        if paints.all.len() >= paints.limit {
            paints.all.retain(|_, paint| paint.layer.load().is_some());
            paints.limit = FEW.max(2 * paints.all.len());
        }
        paints.all.insert((std::ptr::from_ref(layer), part), new);
    });
}

pub fn color_view(view: &NSView, color: &NSColor, radius: f64) {
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        color_layer(&layer, view, color);
        layer.setCornerRadius(radius);
    }
}

/// Colors a layer inside of `view`.
pub fn color_layer(layer: &CALayer, view: &NSView, color: &NSColor) {
    keep_painted(layer, view, color, Part::Back);
}

/// Colors the border of a view that has a layer.
pub fn color_edge(view: &NSView, color: &NSColor) {
    if let Some(layer) = view.layer() {
        keep_painted(&layer, view, color, Part::Edge);
    }
}

/// Colors all layers for the appearance that their views have now.
pub fn refresh() {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    PAINTS.with_borrow_mut(|paints| {
        paints.all.retain(|(_, part), kept| {
            let (Some(layer), Some(view)) = (kept.layer.load(), kept.view.load()) else {
                return false;
            };
            paint(&layer, &view, &kept.color, *part);
            true
        });
    });
    CATransaction::commit();
}

/// Applies the setting. Does nothing if it has not changed.
pub fn apply(app: &NSApplication) {
    // SAFETY: constants.
    let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let wanted = match text_setting(APPEARANCE).as_deref() {
        Some(LIGHT) => Some(light),
        Some(DARK) => Some(dark),
        _ => None,
    };
    let current = app.appearance().map(|appearance| appearance.name());
    if current.as_deref() != wanted {
        app.setAppearance(wanted.and_then(NSAppearance::appearanceNamed).as_deref());
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn a_lighter_grey_becomes_a_darker_one() {
        let greys: Vec<f64> = (0..=100).map(|i| lit(f64::from(i) / 100.0)).collect();
        assert!(greys.windows(2).all(|pair| pair[0] > pair[1]), "{greys:?}");
        assert!(greys.iter().all(|grey| (0.0..=1.0).contains(grey)));
    }

    /// As the accessibility guidelines measure it. 4.5 is enough for small text.
    fn contrast(a: f64, b: f64) -> f64 {
        let light = |white: f64| white.powf(2.2) + 0.05;
        (light(a) / light(b)).max(light(b) / light(a))
    }

    #[test]
    fn secondary_text_is_readable_on_every_background() {
        for back in [0.03, 0.1, 0.145] {
            for text in [0.5, 0.6, 0.9] {
                assert!(contrast(lit(back), lit(text)) >= 4.5, "{text} on {back}");
            }
        }
    }

    #[test]
    fn colors_follow_the_appearance() {
        // SAFETY: constants.
        let names = unsafe { [NSAppearanceNameAqua, NSAppearanceNameDarkAqua] };
        let color = grey(0.145);
        let brightness = names.map(|name| {
            let shown = Cell::new(0.0);
            let look = StackBlock::new(|| {
                let grey =
                    color.colorUsingColorSpace(&NSColorSpace::genericGamma22GrayColorSpace());
                shown.set(grey.expect("a grey").whiteComponent());
            });
            let appearance = NSAppearance::appearanceNamed(name).expect("a standard one");
            appearance.performAsCurrentDrawingAppearance(&look);
            shown.get()
        });
        assert!((brightness[0] - lit(0.145)).abs() < 0.01);
        assert!((brightness[1] - 0.145).abs() < 0.01);
    }
}
