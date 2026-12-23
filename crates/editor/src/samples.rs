//! Small pictures of wallpapers, pointers and caption styles, to choose from.

use std::path::{Path, PathBuf};
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2_app_kit::NSImage;
use objc2_core_foundation::{
    CFDictionary, CFNumber, CFRetained, CFString, CFType, CGSize, kCFBooleanFalse, kCFBooleanTrue,
};
use objc2_core_graphics::*;
use objc2_foundation::NSURL;
use objc2_image_io::*;
use objc2_metal::*;

use crate::paint::{self, CaptionSpace, Text, Texture};
use crate::render::Renderer;
use crate::scene::{CaptionStyle, Color, PointerStyle};

/// Draws the samples. Small and quick to create, and not needed afterwards.
pub struct Samples {
    renderer: Renderer,
}

impl Samples {
    pub fn new() -> Option<Self> {
        let renderer = Renderer::new(Default::default(), Default::default(), 0.0, (2, 2)).ok()?;
        Some(Self { renderer })
    }

    pub fn wallpaper(&self, number: usize, size: (usize, usize)) -> Option<Retained<NSImage>> {
        image(&self.renderer.wallpaper(number, size)?)
    }

    pub fn pointer(&self, style: PointerStyle, color: Color) -> Option<Retained<NSImage>> {
        let device = self.renderer.device();
        image(&paint::pointer(device, style, color, "arrow", 3.0)?.texture)
    }

    pub fn caption(
        &self,
        style: CaptionStyle,
        color: Color,
        side: f64,
    ) -> Option<Retained<NSImage>> {
        let space = CaptionSpace {
            side,
            width: f64::MAX,
            scale: 1.0,
        };
        let text = Text {
            spoken: Some(1),
            ..Text::new("Say it well", style, color)
        };
        let (texture, _) = paint::caption(self.renderer.device(), &text, &space)?;
        image(&texture)
    }
}

/// The pixels of a texture as a picture for AppKit.
fn image(texture: &Texture) -> Option<Retained<NSImage>> {
    let (width, height) = (texture.width(), texture.height());
    // SAFETY: Core Graphics allocates the pixels itself, in the format of the texture.
    unsafe {
        let colors = CGColorSpace::with_name(Some(kCGColorSpaceSRGB))?;
        let format = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        let context = CGBitmapContextCreate(
            std::ptr::null_mut(),
            width,
            height,
            8,
            0,
            Some(&colors),
            format,
        )?;
        let pixels = NonNull::new(CGBitmapContextGetData(Some(&context)))?;
        let row = CGBitmapContextGetBytesPerRow(Some(&context));
        let region = MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize {
                width,
                height,
                depth: 1,
            },
        };
        texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(pixels, row, region, 0);
        let picture = CGBitmapContextCreateImage(Some(&context))?;
        Some(NSImage::initWithCGImage_size(
            <NSImage as objc2::AnyThread>::alloc(),
            &picture,
            CGSize::new(width as f64, height as f64),
        ))
    }
}

/// Writes `picture` to a JPEG file. Says whether it worked.
pub fn save(picture: &CGImage, path: &Path) -> bool {
    let Some(url) = NSURL::from_file_path(path) else {
        return false;
    };
    let kind = CFString::from_static_str("public.jpeg");
    // SAFETY: one picture is announced, and one is added.
    unsafe {
        let Some(file) = CGImageDestination::with_url(url.as_ref(), &kind, 1, None) else {
            return false;
        };
        file.add_image(picture, None);
        file.finalize()
    }
}

/// The pictures that come with the app. There are none if it does not run from its bundle.
pub fn included_folder() -> PathBuf {
    let app = std::env::current_exe().unwrap_or_default();
    let contents = app.parent().and_then(Path::parent);
    contents.map_or_else(PathBuf::new, |folder| folder.join("Resources/Wallpapers"))
}

/// The height of the picture at `path`, compared with its width.
pub fn shape_of(path: &Path) -> Option<f32> {
    // Large enough that rounding does not change its shape.
    let small = picture(path, 1000)?;
    let small = Some(&*small);
    Some(CGImage::height(small) as f32 / CGImage::width(small) as f32)
}

/// Previews inside of picture files are about this large.
const PREVIEW: i32 = 160;

/// A small version of the picture at `path`, at most `side` pixels wide and high. It does not
/// load the whole picture if the file has a preview.
pub fn picture(path: &Path, side: i32) -> Option<CFRetained<CGImage>> {
    let url = NSURL::from_file_path(path)?;
    // SAFETY: constants, with the types that Image I/O documents for them.
    unsafe {
        let source = CGImageSource::with_url(url.as_ref(), None)?;
        // Decoding a whole picture takes long, but anything larger would be blurred.
        let create = if side <= PREVIEW {
            kCGImageSourceCreateThumbnailFromImageIfAbsent
        } else {
            kCGImageSourceCreateThumbnailFromImageAlways
        };
        let side = CFNumber::new_i32(side);
        let yes: &CFType = kCFBooleanTrue?.as_ref();
        let options = CFDictionary::<CFString, CFType>::from_slices(
            &[
                create,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceThumbnailMaxPixelSize,
                kCGImageSourceShouldCache,
            ],
            &[yes, yes, side.as_ref(), kCFBooleanFalse?.as_ref()],
        );
        source.thumbnail_at_index(0, Some(options.as_opaque()))
    }
}
