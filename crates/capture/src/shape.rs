//! Names the shape of the pointer: arrow, text, pointer and so on.

use std::ffi::c_void;
use std::ptr;

use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{NSCursor, NSCursorFrameResizeDirections, NSCursorFrameResizePosition};
use objc2_core_foundation::{CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGContext, CGImageAlphaInfo};

/// Cursors are compared as outlines of `SIDE` by `SIDE` pixels.
const SIDE: usize = 32;
/// The largest difference that still counts as the same shape. 0 is identical.
const CLOSE: f32 = 0.12;

struct Outline {
    alpha: [u8; SIDE * SIDE],
    /// Width divided by height.
    aspect: f32,
    /// Where the pointer's tip is, from 0 to 1.
    tip: (f32, f32),
}

impl Outline {
    fn of(cursor: &NSCursor) -> Option<Self> {
        let image = cursor.image();
        let (size, tip) = (image.size(), cursor.hotSpot());
        // SAFETY: every argument is optional.
        let image =
            unsafe { image.CGImageForProposedRect_context_hints(ptr::null_mut(), None, None) }?;
        let mut alpha = [0; SIDE * SIDE];
        // SAFETY: `alpha` holds `SIDE` rows of `SIDE` bytes and outlives the context.
        let context = unsafe {
            CGBitmapContextCreate(
                alpha.as_mut_ptr().cast(),
                SIDE,
                SIDE,
                8,
                SIDE,
                None,
                CGImageAlphaInfo::Only.0,
            )
        }?;
        let side = SIDE as f64;
        let all = CGRect::new(CGPoint::ZERO, CGSize::new(side, side));
        CGContext::draw_image(Some(&context), all, Some(&image));
        drop(context);
        Some(Self {
            alpha,
            aspect: (size.width / size.height) as f32,
            tip: ((tip.x / size.width) as f32, (tip.y / size.height) as f32),
        })
    }

    fn difference(&self, other: &Self) -> f32 {
        let pairs = self.alpha.iter().zip(&other.alpha);
        let total: u32 = pairs.map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
        total as f32 / (255 * SIDE * SIDE) as f32
            + (self.aspect - other.aspect).abs()
            + (self.tip.0 - other.tip.0).abs()
            + (self.tip.1 - other.tip.1).abs()
    }
}

pub(crate) struct Shapes(Vec<(&'static str, Outline)>);

impl Shapes {
    /// Loads the system's cursors. Arrow and text only exist in a process that has an
    /// `NSApplication`.
    pub fn load() -> Self {
        use NSCursorFrameResizeDirections as Direction;
        use NSCursorFrameResizePosition as Edge;
        let resize =
            |edge| NSCursor::frameResizeCursorFromPosition_inDirections(edge, Direction::All);
        let known: [(&str, Retained<NSCursor>); 13] = [
            ("arrow", NSCursor::arrowCursor()),
            ("text", NSCursor::IBeamCursor()),
            ("pointer", NSCursor::pointingHandCursor()),
            ("crosshair", NSCursor::crosshairCursor()),
            ("open-hand", NSCursor::openHandCursor()),
            ("closed-hand", NSCursor::closedHandCursor()),
            ("resize-horizontal", NSCursor::columnResizeCursor()),
            ("resize-horizontal", resize(Edge::Left)),
            ("resize-vertical", NSCursor::rowResizeCursor()),
            ("resize-vertical", resize(Edge::Top)),
            ("resize-diagonal-down", resize(Edge::TopLeft)),
            ("resize-diagonal-up", resize(Edge::TopRight)),
            ("not-allowed", NSCursor::operationNotAllowedCursor()),
        ];
        let known = known.into_iter();
        Self(
            known
                .filter_map(|(name, c)| Some((name, Outline::of(&c)?)))
                .collect(),
        )
    }

    fn closest(&self, outline: &Outline) -> Option<(&'static str, f32)> {
        let shapes = self.0.iter();
        shapes
            .map(|(name, known)| (*name, known.difference(outline)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The shape of the pointer, which is at `position`. An unknown shape counts as an arrow.
    pub fn current(&self, position: (f64, f64)) -> &'static str {
        // Deprecated without a replacement, and will return nothing in a future macOS. The shape
        // then comes from what is under the pointer.
        #[expect(deprecated)]
        let outline = autoreleasepool(|_| Outline::of(&*NSCursor::currentSystemCursor()?));
        match outline {
            Some(outline) => self
                .closest(&outline)
                .filter(|(_, difference)| *difference < CLOSE)
                .map(|(name, _)| name),
            None => shape_under(position),
        }
        .unwrap_or("arrow")
    }
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    safe fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateSystemWide() -> *const CFType;
    fn AXUIElementSetMessagingTimeout(element: &CFType, seconds: f32) -> i32;
    fn AXUIElementCopyElementAtPosition(
        app: &CFType,
        x: f32,
        y: f32,
        element: *mut *const CFType,
    ) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: &CFType,
        name: &CFString,
        value: *mut *const CFType,
    ) -> i32;
}

/// Takes over an object from a function that returns it with its reference count raised.
///
/// # Safety
/// `object` must be null or such an object.
unsafe fn owned(object: *const c_void) -> Option<CFRetained<CFType>> {
    let object = ptr::NonNull::new(object.cast_mut().cast::<CFType>())?;
    // SAFETY: see above.
    Some(unsafe { CFRetained::from_raw(object) })
}

/// Guesses the shape from the control at `position`. Needs the Accessibility permission.
fn shape_under((x, y): (f64, f64)) -> Option<&'static str> {
    if !AXIsProcessTrusted() {
        return None;
    }
    let attribute = |element: &CFType, name: &'static str| {
        let mut value = ptr::null();
        // SAFETY: `element` is an accessibility element, and the value is ours to release.
        unsafe {
            AXUIElementCopyAttributeValue(element, &CFString::from_static_str(name), &mut value);
            owned(value.cast())
        }
    };
    let mut found = ptr::null();
    // SAFETY: both elements are ours to release.
    let mut element = unsafe {
        let screen = owned(AXUIElementCreateSystemWide().cast())?;
        // An app that hangs must not hold up the log.
        AXUIElementSetMessagingTimeout(&screen, 0.05);
        AXUIElementCopyElementAtPosition(&screen, x as f32, y as f32, &mut found);
        owned(found.cast())?
    };
    // The text of a link or button is its own element, inside the one that matters.
    for _ in 0..4 {
        let role = attribute(&element, "AXRole")?;
        match role.downcast_ref::<CFString>()?.to_string().as_str() {
            "AXTextField" | "AXTextArea" | "AXComboBox" => return Some("text"),
            "AXSplitter" => return Some("resize-horizontal"),
            "AXLink" | "AXButton" | "AXMenuItem" | "AXPopUpButton" | "AXRadioButton"
            | "AXCheckBox" => return Some("pointer"),
            _ => element = attribute(&element, "AXParent")?,
        }
    }
    None
}
