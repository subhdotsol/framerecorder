//! Pictures that AppKit draws once and Metal then uses in every frame: pointers, captions and
//! background images.

use std::path::Path;
use std::ptr::NonNull;

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::*;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextGetBytesPerRow, CGBitmapContextGetData, CGColorSpace,
    CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo, CGLineJoin, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use objc2_metal::*;

use crate::scene::{CaptionStyle, Color, Point, PointerStyle};

pub type Device = ProtocolObject<dyn MTLDevice>;
pub type Texture = Retained<ProtocolObject<dyn MTLTexture>>;

/// The size of captions, compared with the shorter side of the canvas.
const TEXT_SIZE: f64 = 0.038;

fn rect(x: f64, y: f64, width: f64, height: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(width, height))
}

/// Runs `draw` with AppKit drawing into a picture, whose origin is at the bottom left.
fn paint(
    device: &Device,
    (width, height): (usize, usize),
    levels: usize,
    draw: impl FnOnce(),
) -> Option<Texture> {
    // SAFETY: Core Graphics allocates the pixels itself, as BGRA. They live as long as `context`,
    // which is longer than Metal needs to copy them.
    unsafe {
        let colors = CGColorSpace::with_name(Some(kCGColorSpaceSRGB))?;
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        let context = CGBitmapContextCreate(
            std::ptr::null_mut(),
            width,
            height,
            8,
            0,
            Some(&colors),
            info,
        )?;
        NSGraphicsContext::saveGraphicsState_class();
        let drawing = NSGraphicsContext::graphicsContextWithCGContext_flipped(&context, false);
        NSGraphicsContext::setCurrentContext(Some(&drawing));
        draw();
        NSGraphicsContext::restoreGraphicsState_class();

        let settings =
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                width,
                height,
                false,
            );
        settings.setMipmapLevelCount(levels);
        let texture = device.newTextureWithDescriptor(&settings)?;
        let region = MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize {
                width,
                height,
                depth: 1,
            },
        };
        let pixels = NonNull::new(CGBitmapContextGetData(Some(&context)))?;
        let row = CGBitmapContextGetBytesPerRow(Some(&context));
        texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, pixels, row);
        Some(texture)
    }
}

/// The picture at `path`, filling `size`. What does not fit is cut off evenly.
pub fn image(device: &Device, path: &Path, size: (usize, usize)) -> Option<Texture> {
    let path = NSString::from_str(path.to_str()?);
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &path)?;
    let own = image.size();
    let (width, height) = (size.0 as f64, size.1 as f64);
    let scale = (width / own.width).max(height / own.height);
    let (w, h) = (own.width * scale, own.height * scale);
    let levels = size.0.max(size.1).ilog2() as usize + 1;
    paint(device, size, levels, || {
        image.drawInRect(rect((width - w) / 2.0, (height - h) / 2.0, w, h));
    })
}

/// The whole picture at `path`, at most `side` pixels wide and high.
pub fn whole_image(device: &Device, path: &Path, side: usize) -> Option<Texture> {
    let image = crate::samples::picture(path, side as i32)?;
    let size = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
    let levels = size.0.max(size.1).max(1).ilog2() as usize + 1;
    paint(device, size, levels, || {
        if let Some(drawing) = NSGraphicsContext::currentContext() {
            let area = rect(0.0, 0.0, size.0 as f64, size.1 as f64);
            CGContext::draw_image(Some(&drawing.CGContext()), area, Some(&image));
        }
    })
}

/// A pointer, ready to be drawn.
pub struct PointerImage {
    pub texture: Texture,
    /// In points on the screen.
    pub size: [f32; 2],
    /// Where in the picture the pointer points at.
    pub tip: Point,
}

fn system_pointer(shape: &str) -> Retained<NSCursor> {
    use NSCursorFrameResizeDirections as Direction;
    use NSCursorFrameResizePosition as Edge;
    let resize = |edge| NSCursor::frameResizeCursorFromPosition_inDirections(edge, Direction::All);
    match shape {
        "text" => NSCursor::IBeamCursor(),
        "pointer" => NSCursor::pointingHandCursor(),
        "crosshair" => NSCursor::crosshairCursor(),
        "open-hand" => NSCursor::openHandCursor(),
        "closed-hand" => NSCursor::closedHandCursor(),
        "resize-horizontal" => NSCursor::columnResizeCursor(),
        "resize-vertical" => NSCursor::rowResizeCursor(),
        "resize-diagonal-down" => resize(Edge::TopLeft),
        "resize-diagonal-up" => resize(Edge::TopRight),
        "not-allowed" => NSCursor::operationNotAllowedCursor(),
        _ => NSCursor::arrowCursor(),
    }
}

/// The pointer that the recorder calls `shape`, sharp up to `scale` times its normal size.
pub fn pointer(
    device: &Device,
    style: PointerStyle,
    color: Color,
    shape: &str,
    scale: f64,
) -> Option<PointerImage> {
    /// Room for the edge around a bold pointer, in points.
    const EDGE: f64 = 2.0;
    const TOUCH: f64 = 30.0;
    const DOT: f64 = 16.0;
    let round = match style {
        PointerStyle::Touch => Some(TOUCH),
        PointerStyle::Dot => Some(DOT),
        _ => None,
    };
    let cursor = system_pointer(shape);
    let (image, tip) = (cursor.image(), cursor.hotSpot());
    let own = image.size();
    let edge = if style == PointerStyle::Bold {
        EDGE
    } else {
        0.0
    };
    let (size, tip) = match round {
        Some(side) => (
            CGSize::new(side, side),
            CGPoint::new(side / 2.0, side / 2.0),
        ),
        None => (
            CGSize::new(own.width + 2.0 * edge, own.height + 2.0 * edge),
            CGPoint::new(tip.x + edge, tip.y + edge),
        ),
    };
    let pixels = |points: f64| ((points * scale).ceil() as usize).clamp(1, 1024);
    let (width, height) = (pixels(size.width), pixels(size.height));
    let levels = width.max(height).ilog2() as usize + 1;
    let texture = paint(device, (width, height), levels, || {
        let (width, height) = (width as f64, height as f64);
        // Pixels for each point.
        let unit = width / size.width;
        let whole = rect(0.0, 0.0, width, height);
        let inner = rect(
            edge * unit,
            edge * unit,
            width - 2.0 * edge * unit,
            height - 2.0 * edge * unit,
        );
        match style {
            PointerStyle::System => image.drawInRect(whole),
            PointerStyle::Bold => {
                // White copies all around, and the pointer itself on top.
                for step in 0..24 {
                    let (y, x) = (f64::from(step) / 24.0 * std::f64::consts::TAU).sin_cos();
                    let away = edge * unit * 0.9;
                    let origin = CGPoint::new(inner.origin.x + x * away, inner.origin.y + y * away);
                    image.drawInRect(CGRect::new(origin, inner.size));
                }
                NSColor::whiteColor().setFill();
                NSRectFillUsingOperation(whole, NSCompositingOperation::SourceAtop);
                image.drawInRect(inner);
            }
            PointerStyle::Inverted => {
                image.drawInRect(whole);
                NSColor::whiteColor().setFill();
                NSRectFillUsingOperation(whole, NSCompositingOperation::Difference);
                // The difference also filled what was empty.
                image.drawInRect_fromRect_operation_fraction(
                    whole,
                    CGRect::ZERO,
                    NSCompositingOperation::DestinationIn,
                    1.0,
                );
            }
            PointerStyle::Touch => {
                let ring = 2.0 * unit;
                let disc = rect(ring, ring, width - 2.0 * ring, height - 2.0 * ring);
                let disc = NSBezierPath::bezierPathWithOvalInRect(disc);
                NSColor::colorWithWhite_alpha(0.35, 0.45).setFill();
                disc.fill();
                NSColor::colorWithWhite_alpha(1.0, 0.95).setStroke();
                disc.setLineWidth(ring);
                disc.stroke();
            }
            PointerStyle::Dot => {
                let ring = 2.0 * unit;
                let disc = rect(ring, ring, width - 2.0 * ring, height - 2.0 * ring);
                let disc = NSBezierPath::bezierPathWithOvalInRect(disc);
                srgb(color, 1.0).setFill();
                disc.fill();
                NSColor::whiteColor().setStroke();
                disc.setLineWidth(ring);
                disc.stroke();
            }
        }
    })?;
    Some(PointerImage {
        texture,
        size: [size.width as f32, size.height as f32],
        tip: [(tip.x / size.width) as f32, (tip.y / size.height) as f32],
    })
}

fn srgb([r, g, b]: Color, alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r.into(), g.into(), b.into(), alpha)
}

/// How a caption style is drawn. Colors are white, gray, or the one that the user chose.
struct Look {
    design: Option<&'static NSFontDescriptorSystemDesign>,
    weight: f64,
    is_upper: bool,
    /// Compared with the usual size.
    size: f64,
    text: Retained<NSColor>,
    /// The spoken word, and the words that come after it.
    spoken: Retained<NSColor>,
    later: Option<Retained<NSColor>>,
    /// Behind the spoken word.
    marker: Option<Retained<NSColor>>,
    /// Behind everything.
    page: Option<Retained<NSColor>>,
    /// Around each letter, compared with the size of the text.
    edge: f64,
    glow: Option<Retained<NSColor>>,
}

impl Look {
    fn of(style: CaptionStyle, color: Color) -> Self {
        let white = NSColor::whiteColor;
        let dark = |alpha| NSColor::colorWithWhite_alpha(0.0, alpha);
        let chosen = srgb(color, 1.0);
        // SAFETY: constants.
        let (medium, semibold, black, rounded, serif, mono) = unsafe {
            (
                NSFontWeightMedium,
                NSFontWeightSemibold,
                NSFontWeightBlack,
                NSFontDescriptorSystemDesignRounded,
                NSFontDescriptorSystemDesignSerif,
                NSFontDescriptorSystemDesignMonospaced,
            )
        };
        let plain = Self {
            design: None,
            weight: semibold,
            is_upper: false,
            size: 1.0,
            text: white(),
            spoken: white(),
            later: None,
            marker: None,
            page: None,
            edge: 0.0,
            glow: None,
        };
        match style {
            CaptionStyle::Classic => Self {
                page: Some(dark(0.75)),
                ..plain
            },
            CaptionStyle::Karaoke => Self {
                spoken: chosen,
                page: Some(dark(0.75)),
                ..plain
            },
            CaptionStyle::Marker => Self {
                design: Some(rounded),
                weight: black,
                size: 1.15,
                spoken: dark(0.9),
                marker: Some(chosen),
                glow: Some(dark(0.7)),
                ..plain
            },
            CaptionStyle::Loud => Self {
                weight: black,
                is_upper: true,
                size: 1.5,
                spoken: chosen,
                edge: 0.09,
                ..plain
            },
            CaptionStyle::Reveal => Self {
                later: Some(NSColor::clearColor()),
                page: Some(dark(0.75)),
                ..plain
            },
            CaptionStyle::Neon => Self {
                design: Some(rounded),
                size: 1.15,
                glow: Some(chosen),
                ..plain
            },
            CaptionStyle::Paper => Self {
                text: dark(0.88),
                spoken: dark(0.88),
                page: Some(NSColor::colorWithWhite_alpha(1.0, 0.95)),
                ..plain
            },
            CaptionStyle::Minimal => Self {
                weight: medium,
                glow: Some(dark(0.85)),
                ..plain
            },
            CaptionStyle::Cinema => Self {
                design: Some(serif),
                weight: medium,
                size: 1.1,
                glow: Some(dark(0.85)),
                ..plain
            },
            CaptionStyle::Typewriter => Self {
                design: Some(mono),
                weight: medium,
                later: Some(NSColor::colorWithWhite_alpha(1.0, 0.35)),
                page: Some(dark(0.8)),
                ..plain
            },
        }
    }

    fn font(&self, size: f64) -> Retained<NSFont> {
        let font = NSFont::systemFontOfSize_weight(size, self.weight);
        let design = self.design.and_then(|design| {
            let descriptor = font.fontDescriptor().fontDescriptorWithDesign(design)?;
            NSFont::fontWithDescriptor_size(&descriptor, size)
        });
        design.unwrap_or(font)
    }

    fn attributes(
        &self,
        font: &NSFont,
        color: &NSColor,
        edge: bool,
    ) -> Retained<NSDictionary<NSString, AnyObject>> {
        let mut keys: Vec<&NSString> = Vec::new();
        let mut values: Vec<&AnyObject> = Vec::new();
        let size = font.pointSize();
        // A negative width fills the letters as well. It is a percentage of the size.
        let width = NSNumber::new_f64(-self.edge * 200.0);
        let black = NSColor::blackColor();
        let shadow = NSShadow::new();
        // SAFETY: constants, with the types that AppKit documents for them.
        unsafe {
            keys.push(NSFontAttributeName);
            values.push(font);
            keys.push(NSForegroundColorAttributeName);
            values.push(if edge { &black } else { color });
            if edge {
                keys.extend([NSStrokeWidthAttributeName, NSStrokeColorAttributeName]);
                values.extend([&*width as &AnyObject, &*black]);
            }
            if let Some(glow) = &self.glow {
                shadow.setShadowColor(Some(glow));
                shadow.setShadowBlurRadius(size * 0.35);
                shadow.setShadowOffset(CGSize::ZERO);
                keys.push(NSShadowAttributeName);
                values.push(&shadow);
            }
        }
        NSDictionary::from_slices(&keys, &values)
    }
}

/// Size and place of captions, in pixels of the canvas.
pub struct CaptionSpace {
    /// The shorter side of the canvas.
    pub side: f64,
    pub width: f64,
    /// 1 is the usual size of text.
    pub scale: f64,
}

/// Draws `words` in as many lines as they need. `spoken` is the number of the current one, `color`
/// is for marking it, and `text` for all others if the style should not decide.
pub fn caption(
    device: &Device,
    words: &[&str],
    spoken: Option<usize>,
    style: CaptionStyle,
    color: Color,
    text: Option<Color>,
    space: &CaptionSpace,
) -> Option<(Texture, [f32; 2])> {
    let mut look = Look::of(style, color);
    if let Some(text) = text {
        look.text = srgb(text, 1.0);
    }
    let size = (space.side * TEXT_SIZE * space.scale * look.size).max(4.0);
    let font = look.font(size);
    let plain = look.attributes(&font, &look.text, false);
    let words: Vec<_> = words
        .iter()
        .map(|word| {
            let word = if look.is_upper {
                word.to_uppercase()
            } else {
                (*word).into()
            };
            let word = NSString::from_str(&word);
            // SAFETY: attributes with the types that AppKit documents for them.
            let width = unsafe { word.sizeWithAttributes(Some(&plain)) }.width;
            (word, width)
        })
        .collect();
    let gap = size * if look.marker.is_some() { 0.34 } else { 0.27 };
    // Each line is a range of words and its width.
    let mut lines: Vec<(std::ops::Range<usize>, f64)> = Vec::new();
    for (i, (_, width)) in words.iter().enumerate() {
        match lines.last_mut() {
            Some((range, long)) if *long + gap + width <= space.width => {
                range.end = i + 1;
                *long += gap + width;
            }
            _ => lines.push((i..i + 1, *width)),
        }
    }
    let longest = lines.iter().map(|(_, long)| *long).fold(0.0, f64::max);
    let line = (font.ascender() - font.descender()).ceil() + size * 0.12;
    // Also has to hold the glow and the marker.
    let (side, top) = (size * 0.7, size * 0.42);
    let width = (longest + 2.0 * side).ceil();
    let height = (line * lines.len() as f64 + 2.0 * top).ceil();
    let texture = paint(device, (width as usize, height as usize), 1, || {
        let round = |area: CGRect, radius: f64, color: &NSColor| {
            color.setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, radius, radius).fill();
        };
        // Sharp letters like V would get long spikes otherwise.
        NSBezierPath::setDefaultLineJoinStyle(NSLineJoinStyle::Round);
        if let Some(drawing) = NSGraphicsContext::currentContext() {
            CGContext::set_line_join(Some(&drawing.CGContext()), CGLineJoin::Round);
        }
        if let Some(page) = &look.page {
            round(rect(0.0, 0.0, width, height), size * 0.45, page);
        }
        for (number, (range, long)) in lines.iter().enumerate() {
            let mut x = (width - long) / 2.0;
            // The origin is at the bottom.
            let y = height - top - line * (number + 1) as f64;
            for i in range.clone() {
                let (word, long) = &words[i];
                let is_later = spoken.is_some_and(|spoken| i > spoken);
                let color = match (&look.later, spoken == Some(i)) {
                    (_, true) => &look.spoken,
                    (Some(later), false) if is_later => later,
                    _ => &look.text,
                };
                if let Some(marker) = look.marker.as_ref().filter(|_| spoken == Some(i)) {
                    let more = size * 0.16;
                    round(
                        rect(x - more, y, long + 2.0 * more, line),
                        size * 0.24,
                        marker,
                    );
                }
                let at = CGPoint::new(x, y + size * 0.06);
                // SAFETY: attributes with the types that AppKit documents for them.
                unsafe {
                    if look.edge > 0.0 {
                        let edge = look.attributes(&font, color, true);
                        word.drawAtPoint_withAttributes(at, Some(&edge));
                    }
                    let fill = look.attributes(&font, color, false);
                    word.drawAtPoint_withAttributes(at, Some(&fill));
                }
                x += long + gap;
            }
        }
    })?;
    Some((texture, [width as f32, height as f32]))
}
