//! Pictures that AppKit draws once and Metal then uses in every frame: pointers, captions and
//! background images.

use std::path::Path;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, msg_send};
use objc2_app_kit::*;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextGetBytesPerRow, CGBitmapContextGetData, CGColorSpace,
    CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo, CGLineJoin, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use objc2_metal::*;

use crate::scene::{Align, CaptionStyle, Color, Point, PointerStyle};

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
    const RING: f64 = 24.0;
    const TARGET: f64 = 28.0;
    // Only the arrow is ours. A text cursor or a hand says more than the style.
    if shape == "arrow"
        && let Some(arrow) = Arrow::of(style, color)
    {
        return own_arrow(device, &arrow, scale);
    }
    let round = match style {
        PointerStyle::Touch => Some(TOUCH),
        PointerStyle::Dot => Some(DOT),
        PointerStyle::Ring => Some(RING),
        PointerStyle::Target => Some(TARGET),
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
            PointerStyle::Ring => {
                let edge = 3.0 * unit;
                let circle = rect(edge, edge, width - 2.0 * edge, height - 2.0 * edge);
                let circle = NSBezierPath::bezierPathWithOvalInRect(circle);
                NSColor::colorWithWhite_alpha(1.0, 0.95).setStroke();
                circle.setLineWidth(5.0 * unit);
                circle.stroke();
                srgb(color, 1.0).setStroke();
                circle.setLineWidth(2.6 * unit);
                circle.stroke();
            }
            PointerStyle::Target => {
                let middle = width / 2.0;
                // White around it, so that it can be seen on everything.
                for (color, thick, short) in [
                    (NSColor::colorWithWhite_alpha(1.0, 0.95), 4.0, 1.0),
                    (srgb(color, 1.0), 1.8, 2.0),
                ] {
                    color.setFill();
                    let (thick, short) = (thick * unit, short * unit);
                    let long = width - 2.0 * short;
                    NSRectFill(rect(short, middle - thick / 2.0, long, thick));
                    NSRectFill(rect(middle - thick / 2.0, short, thick, long));
                }
            }
            PointerStyle::System
            | PointerStyle::Rounded
            | PointerStyle::Colored
            | PointerStyle::Light
            | PointerStyle::Classic
            | PointerStyle::Pixel => image.drawInRect(whole),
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

/// An arrow that is drawn here: its corners in points from the top left, where it points at.
struct Arrow {
    corners: &'static [(f64, f64)],
    fill: Retained<NSColor>,
    edge: Retained<NSColor>,
    /// How thick the edge is, and how round the corners are.
    width: f64,
    is_round: bool,
}

/// Points around all arrows, for their edges and their shadow.
const ARROW_ROOM: f64 = 4.0;

impl Arrow {
    fn of(style: PointerStyle, color: Color) -> Option<Self> {
        const PLAIN: [(f64, f64); 4] = [(0.0, 0.0), (15.5, 6.4), (8.6, 8.8), (5.9, 15.8)];
        const TAIL: [(f64, f64); 7] = [
            (0.0, 0.0),
            (0.0, 17.0),
            (3.9, 13.3),
            (6.6, 19.4),
            (9.4, 18.1),
            (6.8, 12.2),
            (12.1, 12.2),
        ];
        // Steps of a point and a half, from the top and then back up along the left side.
        const SQUARES: [(f64, f64); 24] = {
            const S: f64 = 1.6;
            [
                (0.0, 0.0),
                (S, 0.0),
                (S, S),
                (2.0 * S, S),
                (2.0 * S, 2.0 * S),
                (3.0 * S, 2.0 * S),
                (3.0 * S, 3.0 * S),
                (4.0 * S, 3.0 * S),
                (4.0 * S, 4.0 * S),
                (5.0 * S, 4.0 * S),
                (5.0 * S, 5.0 * S),
                (6.0 * S, 5.0 * S),
                (6.0 * S, 6.0 * S),
                (7.0 * S, 6.0 * S),
                (7.0 * S, 7.0 * S),
                (4.0 * S, 7.0 * S),
                (4.0 * S, 8.0 * S),
                (3.0 * S, 8.0 * S),
                (3.0 * S, 9.0 * S),
                (2.0 * S, 9.0 * S),
                (2.0 * S, 10.0 * S),
                (S, 10.0 * S),
                (S, 11.0 * S),
                (0.0, 11.0 * S),
            ]
        };
        let (white, black) = (NSColor::whiteColor(), NSColor::blackColor());
        let (corners, fill, edge, width, is_round): (&'static [_], _, _, _, _) = match style {
            PointerStyle::Rounded => (&PLAIN, black, white, 3.0, true),
            PointerStyle::Colored => (&PLAIN, srgb(color, 1.0), white, 3.0, true),
            PointerStyle::Light => (&PLAIN, white, black, 2.0, true),
            PointerStyle::Classic => (&TAIL, white, black, 1.6, false),
            PointerStyle::Pixel => (&SQUARES, white, black, 2.6, false),
            _ => return None,
        };
        Some(Self {
            corners,
            fill,
            edge,
            width,
            is_round,
        })
    }
}

fn own_arrow(device: &Device, arrow: &Arrow, scale: f64) -> Option<PointerImage> {
    let longest = |side: fn(&(f64, f64)) -> f64| arrow.corners.iter().map(side).fold(0.0, f64::max);
    let size = CGSize::new(
        longest(|corner| corner.0) + 2.0 * ARROW_ROOM,
        longest(|corner| corner.1) + 2.0 * ARROW_ROOM,
    );
    let pixels = |points: f64| ((points * scale).ceil() as usize).clamp(1, 1024);
    let (width, height) = (pixels(size.width), pixels(size.height));
    let levels = width.max(height).ilog2() as usize + 1;
    let texture = paint(device, (width, height), levels, || {
        let unit = width as f64 / size.width;
        let path = NSBezierPath::bezierPath();
        for (i, (x, y)) in arrow.corners.iter().enumerate() {
            let at = CGPoint::new(
                (x + ARROW_ROOM) * unit,
                height as f64 - (y + ARROW_ROOM) * unit,
            );
            if i == 0 {
                path.moveToPoint(at);
            } else {
                path.lineToPoint(at);
            }
        }
        path.closePath();
        let join = if arrow.is_round {
            NSLineJoinStyle::Round
        } else {
            NSLineJoinStyle::Miter
        };
        path.setLineJoinStyle(join);
        NSGraphicsContext::saveGraphicsState_class();
        let shadow = NSShadow::new();
        shadow.setShadowColor(Some(&NSColor::colorWithWhite_alpha(0.0, 0.35)));
        shadow.setShadowBlurRadius(1.5 * unit);
        shadow.setShadowOffset(CGSize::new(0.0, -0.8 * unit));
        shadow.set();
        arrow.edge.setStroke();
        path.setLineWidth(arrow.width * unit);
        path.stroke();
        NSGraphicsContext::restoreGraphicsState_class();
        arrow.fill.setFill();
        path.fill();
        if arrow.is_round {
            // Rounds the corners of the inside as well.
            arrow.fill.setStroke();
            path.setLineWidth(0.8 * unit);
            path.stroke();
        }
    })?;
    Some(PointerImage {
        texture,
        size: [size.width as f32, size.height as f32],
        tip: [
            (ARROW_ROOM / size.width) as f32,
            (ARROW_ROOM / size.height) as f32,
        ],
    })
}

fn srgb([r, g, b]: Color, alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r.into(), g.into(), b.into(), alpha)
}

/// How a caption style is drawn. Colors are white, gray, or the one that the user chose.
struct Look {
    /// A font of macOS, instead of its own one.
    family: Option<&'static str>,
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
    /// The same only for the spoken word.
    spark: Option<Retained<NSColor>>,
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
            family: None,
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
            spark: None,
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
            CaptionStyle::Bubble => Self {
                design: Some(rounded),
                page: Some(chosen),
                ..plain
            },
            CaptionStyle::Ribbon => Self {
                weight: black,
                text: dark(0.9),
                spoken: dark(0.9),
                page: Some(chosen),
                ..plain
            },
            CaptionStyle::Headline => Self {
                weight: black,
                is_upper: true,
                size: 1.25,
                spoken: chosen,
                page: Some(dark(1.0)),
                ..plain
            },
            CaptionStyle::Shout => Self {
                weight: black,
                is_upper: true,
                size: 1.4,
                marker: Some(chosen),
                edge: 0.09,
                ..plain
            },
            CaptionStyle::Poster => Self {
                family: Some("Impact"),
                is_upper: true,
                size: 1.9,
                spoken: chosen,
                edge: 0.06,
                ..plain
            },
            CaptionStyle::Duo => Self {
                weight: black,
                size: 1.15,
                later: Some(NSColor::colorWithWhite_alpha(0.75, 0.55)),
                glow: Some(dark(0.85)),
                ..plain
            },
            CaptionStyle::Big => Self {
                design: Some(rounded),
                weight: black,
                size: 2.1,
                spoken: chosen,
                later: Some(NSColor::clearColor()),
                edge: 0.07,
                ..plain
            },
            CaptionStyle::Spark => Self {
                weight: black,
                size: 1.15,
                text: NSColor::colorWithWhite_alpha(1.0, 0.9),
                spoken: chosen.clone(),
                spark: Some(chosen),
                glow: Some(dark(0.85)),
                ..plain
            },
            CaptionStyle::Handwritten => Self {
                family: Some("Bradley Hand"),
                size: 1.45,
                spoken: chosen,
                glow: Some(dark(0.9)),
                ..plain
            },
            CaptionStyle::Chalk => Self {
                family: Some("Chalkduster"),
                size: 1.1,
                page: Some(NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.13, 0.25, 0.2, 0.95,
                )),
                ..plain
            },
            CaptionStyle::Comic => Self {
                family: Some("Chalkboard SE"),
                weight: black,
                size: 1.2,
                spoken: chosen,
                edge: 0.08,
                ..plain
            },
            CaptionStyle::Retro => {
                let brown = NSColor::colorWithSRGBRed_green_blue_alpha(0.25, 0.15, 0.08, 1.0);
                Self {
                    family: Some("American Typewriter"),
                    text: brown.clone(),
                    spoken: brown,
                    page: Some(NSColor::colorWithSRGBRed_green_blue_alpha(
                        0.96, 0.9, 0.77, 0.96,
                    )),
                    ..plain
                }
            }
            CaptionStyle::Elegant => Self {
                family: Some("Didot"),
                weight: medium,
                size: 1.25,
                glow: Some(dark(0.85)),
                ..plain
            },
            CaptionStyle::Terminal => {
                let green =
                    |alpha| NSColor::colorWithSRGBRed_green_blue_alpha(0.3, 1.0, 0.45, alpha);
                Self {
                    design: Some(mono),
                    text: green(1.0),
                    spoken: green(1.0),
                    later: Some(green(0.3)),
                    page: Some(dark(0.88)),
                    ..plain
                }
            }
            CaptionStyle::Quiet => Self {
                weight: medium,
                size: 0.8,
                page: Some(dark(0.5)),
                ..plain
            },
        }
    }

    fn font(&self, size: f64, text: &Text) -> Retained<NSFont> {
        let own = text.font.or(self.family);
        // SAFETY: a constant.
        let is_bold = self.weight > unsafe { NSFontWeightMedium };
        let font = own.and_then(|family| font_of(family, size, is_bold));
        let font = font.unwrap_or_else(|| {
            // SAFETY: a constant.
            let weight = if text.bold {
                self.weight.max(unsafe { NSFontWeightHeavy })
            } else {
                self.weight
            };
            let font = NSFont::systemFontOfSize_weight(size, weight);
            let design = self.design.and_then(|design| {
                let descriptor = font.fontDescriptor().fontDescriptorWithDesign(design)?;
                NSFont::fontWithDescriptor_size(&descriptor, size)
            });
            design.unwrap_or(font)
        });
        if !(text.bold || text.italic) {
            return font;
        }
        let mut wanted = font.fontDescriptor().symbolicTraits();
        if text.bold {
            wanted |= NSFontDescriptorSymbolicTraits::TraitBold;
        }
        if text.italic {
            wanted |= NSFontDescriptorSymbolicTraits::TraitItalic;
        }
        with_traits(&font.fontDescriptor(), wanted, size).unwrap_or(font)
    }

    fn attributes(
        &self,
        font: &NSFont,
        color: &NSColor,
        edge: bool,
        glow: Option<&NSColor>,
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
            if let Some(glow) = glow {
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

/// A font of this family. Nothing if this Mac does not have it.
fn font_of(family: &str, size: f64, is_bold: bool) -> Option<Retained<NSFont>> {
    let family = NSString::from_str(family);
    // SAFETY: a constant, with the type that AppKit documents for it.
    let attributes = unsafe {
        let family: &AnyObject = &family;
        NSDictionary::from_slices(&[NSFontFamilyAttribute], &[family])
    };
    // SAFETY: see above.
    let descriptor =
        unsafe { NSFontDescriptor::fontDescriptorWithFontAttributes(Some(&attributes)) };
    let descriptor = descriptor.matchingFontDescriptorWithMandatoryKeys(Some(
        // SAFETY: a constant.
        &objc2_foundation::NSSet::from_slice(&[unsafe { NSFontFamilyAttribute }]),
    ))?;
    let font = NSFont::fontWithDescriptor_size(&descriptor, size)?;
    if !is_bold {
        return Some(font);
    }
    let bold = with_traits(&descriptor, NSFontDescriptorSymbolicTraits::TraitBold, size);
    // Only if the family has one, because macOS would take another family instead.
    let is_same = |other: &NSFont| other.familyName() == font.familyName();
    Some(bold.filter(|bold| is_same(bold)).unwrap_or(font))
}

/// A bold or italic version of a font. Nothing if there is none.
fn with_traits(
    descriptor: &NSFontDescriptor,
    traits: NSFontDescriptorSymbolicTraits,
    size: f64,
) -> Option<Retained<NSFont>> {
    // Unlike its header says, this returns nothing for a font without them.
    // SAFETY: the method takes these traits and returns a descriptor or nothing.
    let descriptor: Option<Retained<NSFontDescriptor>> =
        unsafe { msg_send![descriptor, fontDescriptorWithSymbolicTraits: traits] };
    NSFont::fontWithDescriptor_size(&*descriptor?, size)
}

/// What to write, and how.
#[derive(Clone, Copy)]
pub struct Text<'a> {
    pub text: &'a str,
    /// The number of the word that is spoken now.
    pub spoken: Option<usize>,
    pub style: CaptionStyle,
    /// For what a style marks.
    pub color: Color,
    /// For all other words, if the style should not decide.
    pub plain: Option<Color>,
    /// The family of the font, if the style should not decide.
    pub font: Option<&'a str>,
    pub bold: bool,
    pub italic: bool,
    pub underlined: bool,
    pub align: Align,
}

impl<'a> Text<'a> {
    pub fn new(text: &'a str, style: CaptionStyle, color: Color) -> Self {
        Self {
            text,
            spoken: None,
            style,
            color,
            plain: None,
            font: None,
            bold: false,
            italic: false,
            underlined: false,
            align: Align::Center,
        }
    }
}

/// Some words next to each other.
struct Line {
    words: std::ops::Range<usize>,
    width: f64,
}

/// Draws a text in as many lines as it needs.
pub fn caption(device: &Device, text: &Text, space: &CaptionSpace) -> Option<(Texture, [f32; 2])> {
    let mut look = Look::of(text.style, text.color);
    if let Some(plain) = text.plain {
        look.text = srgb(plain, 1.0);
    }
    let size = (space.side * TEXT_SIZE * space.scale * look.size).max(4.0);
    let font = look.font(size, text);
    let glow = look.glow.as_deref();
    let plain = look.attributes(&font, &look.text, false, glow);
    let gap = size * if look.marker.is_some() { 0.34 } else { 0.27 };
    let mut words: Vec<(Retained<NSString>, f64)> = Vec::new();
    let mut lines: Vec<Line> = Vec::new();
    for row in text.text.lines() {
        // Every row of the text is on a line of its own, also an empty one between two others.
        let mut is_new = true;
        for word in row.split_whitespace() {
            let word = if look.is_upper {
                NSString::from_str(&word.to_uppercase())
            } else {
                NSString::from_str(word)
            };
            // SAFETY: attributes with the types that AppKit documents for them.
            let width = unsafe { word.sizeWithAttributes(Some(&plain)) }.width;
            let number = words.len();
            words.push((word, width));
            match lines.last_mut() {
                Some(line) if !is_new && line.width + gap + width <= space.width => {
                    line.words.end = number + 1;
                    line.width += gap + width;
                }
                _ => lines.push(Line {
                    words: number..number + 1,
                    width,
                }),
            }
            is_new = false;
        }
        if is_new && !lines.is_empty() {
            let end = words.len();
            lines.push(Line {
                words: end..end,
                width: 0.0,
            });
        }
    }
    if words.is_empty() {
        return None;
    }
    let longest = lines.iter().map(|line| line.width).fold(0.0, f64::max);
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
        for (number, row) in lines.iter().enumerate() {
            let mut x = match text.align {
                Align::Left => side,
                Align::Center => (width - row.width) / 2.0,
                Align::Right => width - side - row.width,
            };
            // The origin is at the bottom.
            let y = height - top - line * (number + 1) as f64;
            if text.underlined && row.width > 0.0 {
                let thick = font.underlineThickness().max(size * 0.05);
                let middle = y + size * 0.06 - font.descender() + font.underlinePosition();
                let under = rect(x, middle - thick / 2.0, row.width, thick);
                if look.edge > 0.0 {
                    let more = look.edge * size;
                    round(
                        rect(
                            under.origin.x - more,
                            under.origin.y - more,
                            row.width + 2.0 * more,
                            thick + 2.0 * more,
                        ),
                        more,
                        &NSColor::blackColor(),
                    );
                }
                round(under, 0.0, &look.text);
            }
            for i in row.words.clone() {
                let (word, long) = &words[i];
                let is_spoken = text.spoken == Some(i);
                let is_later = text.spoken.is_some_and(|spoken| i > spoken);
                let color = match (&look.later, is_spoken) {
                    (_, true) => &look.spoken,
                    (Some(later), false) if is_later => later,
                    _ => &look.text,
                };
                if let Some(marker) = look.marker.as_ref().filter(|_| is_spoken) {
                    let more = size * 0.16;
                    round(
                        rect(x - more, y, long + 2.0 * more, line),
                        size * 0.24,
                        marker,
                    );
                }
                let at = CGPoint::new(x, y + size * 0.06);
                let spark = look.spark.as_deref().filter(|_| is_spoken);
                let glow = spark.or(glow);
                // SAFETY: attributes with the types that AppKit documents for them.
                unsafe {
                    // A word that is still to come has no edge either.
                    let is_seen = color.alphaComponent() > 0.0;
                    if look.edge > 0.0 && is_seen {
                        let edge = look.attributes(&font, color, true, glow);
                        word.drawAtPoint_withAttributes(at, Some(&edge));
                    }
                    let fill = look.attributes(&font, color, false, glow);
                    word.drawAtPoint_withAttributes(at, Some(&fill));
                }
                x += long + gap;
            }
        }
    })?;
    Some((texture, [width as f32, height as f32]))
}
