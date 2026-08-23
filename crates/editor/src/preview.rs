//! Plays a recording with its effects into a layer. It uses the same renderer as the export.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;
use media::{Reason, settings, time};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker};
use objc2_av_foundation::*;
use objc2_core_foundation::{CFRetained, CFString, CGSize};
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
use objc2_core_video::*;
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_metal::{MTLDrawable, MTLPixelFormat};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

use crate::cuts::{Cuts, cut};
use crate::export::{FACECAM, picture_size_of};
use crate::render::{self, Drawing, Pictures, Renderer, Side};
use crate::scene::Scene;

/// The longer side of the frames that are decoded for the preview. The export uses all pixels.
const MAX_SIDE: u32 = 1920;
/// Looks for a new frame this many times after a change. On a busy Mac, the player needs a while.
const PATIENCE: u32 = 180;
/// Draws this many more times once the frame is there, for the facecam and the last details.
const REST: u32 = 5;

/// What a player needs to play the parts of a file that are kept.
fn item(
    path: &Path,
    pixels: &NSDictionary<NSString, AnyObject>,
    cuts: &Cuts,
    length: f64,
    mtm: MainThreadMarker,
) -> Result<(Retained<AVPlayerItem>, Retained<AVPlayerItemVideoOutput>), Reason> {
    // SAFETY: plain calls, and `pixels` holds what Core Video documents.
    unsafe {
        let output = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(
            AVPlayerItemVideoOutput::alloc(),
            Some(pixels),
        );
        let item = if cuts.is_cut(length) {
            AVPlayerItem::playerItemWithAsset(&*cut(path, cuts)?, mtm)
        } else {
            let url = NSURL::from_file_path(path).ok_or("the file path is not valid")?;
            AVPlayerItem::playerItemWithURL(&url, mtm)
        };
        item.addOutput(&output);
        Ok((item, output))
    }
}

/// A player and its frames.
struct Track {
    path: PathBuf,
    player: Retained<AVPlayer>,
    pixels: Retained<NSDictionary<NSString, AnyObject>>,
    output: Retained<AVPlayerItemVideoOutput>,
    current: Option<CFRetained<CVPixelBuffer>>,
}

impl Track {
    fn open(path: &Path, cuts: &Cuts, length: f64, mtm: MainThreadMarker) -> Result<Self, Reason> {
        // Smaller frames than recorded save a lot of memory, and the preview is smaller anyway.
        let (width, height) = picture_size_of(path)?;
        let scale = f64::from(MAX_SIDE.min(width.max(height))) / f64::from(width.max(height));
        let even = |side: u32| ((f64::from(side) * scale / 2.0).round() * 2.0) as u32;
        // SAFETY: the settings hold the types that Core Video documents for each key.
        unsafe {
            let name = |text: &'static CFString| -> &NSString { text.as_ref() };
            let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            let is_metal = NSNumber::new_bool(true);
            let (width, height) = (
                NSNumber::new_u32(even(width)),
                NSNumber::new_u32(even(height)),
            );
            let pixels = settings(&[
                (name(kCVPixelBufferPixelFormatTypeKey), &format),
                (name(kCVPixelBufferMetalCompatibilityKey), &is_metal),
                (name(kCVPixelBufferWidthKey), &width),
                (name(kCVPixelBufferHeightKey), &height),
            ]);
            let (item, output) = item(path, &pixels, cuts, length, mtm)?;
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            player.setActionAtItemEnd(AVPlayerActionAtItemEnd::Pause);
            // Two players that wait for data on their own would not stay together.
            player.setAutomaticallyWaitsToMinimizeStalling(false);
            Ok(Self {
                path: path.into(),
                player,
                pixels,
                output,
                current: None,
            })
        }
    }

    /// Plays other parts of the same file from now on. The last frame stays until then.
    fn set_cuts(&mut self, cuts: &Cuts, length: f64, mtm: MainThreadMarker) -> Result<(), Reason> {
        let (item, output) = item(&self.path, &self.pixels, cuts, length, mtm)?;
        // SAFETY: a plain call.
        unsafe { self.player.replaceCurrentItemWithPlayerItem(Some(&item)) };
        self.output = output;
        Ok(())
    }

    /// Whether the first frame is still to come. A file that cannot be played has none.
    fn is_loading(&self) -> bool {
        // SAFETY: plain property reads.
        let has_failed = unsafe {
            let item = self.player.currentItem();
            item.is_none_or(|item| item.status() == AVPlayerItemStatus::Failed)
        };
        self.current.is_none() && !has_failed
    }

    /// Takes the frame of this moment, if it is a new one.
    fn update(&mut self) -> bool {
        // SAFETY: plain calls.
        unsafe {
            let now = self.player.currentTime();
            if !self.output.hasNewPixelBufferForItemTime(now) {
                return false;
            }
            let picture = self
                .output
                .copyPixelBufferForItemTime_itemTimeForDisplay(now, std::ptr::null_mut());
            if let Some(picture) = picture {
                self.current = Some(picture.into());
                return true;
            }
        }
        false
    }
}

pub struct Preview {
    pub layer: Retained<CAMetalLayer>,
    screen: Track,
    facecam: Option<Track>,
    renderer: Renderer,
    recorded: (u32, u32),
    /// The length of the recording, and what is kept of it.
    length: f64,
    cuts: Cuts,
    mtm: MainThreadMarker,
    /// The frame that the graphics processor may still be working on.
    previous: Option<Drawing>,
    /// A place to go to once the player has reached the last one.
    wanted: Option<f64>,
    is_seeking: Arc<AtomicBool>,
    /// How many more times to look for a new frame while nothing plays.
    patience: u32,
}

impl Preview {
    pub fn open(
        video: &Path,
        scene: Scene,
        length: f64,
        mtm: MainThreadMarker,
    ) -> Result<Self, Reason> {
        let recorded = picture_size_of(video)?;
        let cuts = Cuts::new(&scene.parts, length);
        let screen = Track::open(video, &cuts, length, mtm)?;
        let facecam = video.with_extension(FACECAM);
        let facecam = facecam
            .exists()
            .then(|| Track::open(&facecam, &cuts, length, mtm))
            .transpose()?;
        let size = render::canvas(&scene, recorded, Side::Short(720));
        let renderer = render::open(video, scene, length, size)?;
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(renderer.device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        // What the export has as well. Without it, a screen with more colors shows them too strong.
        // SAFETY: a constant.
        layer.setColorspace(CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).as_deref());
        layer.setFramebufferOnly(true);
        layer.setOpaque(true);
        // Two are enough for a picture of this size, and save a third of the memory.
        layer.setMaximumDrawableCount(2);
        let mut preview = Self {
            layer,
            screen,
            facecam,
            renderer,
            recorded,
            length,
            cuts,
            mtm,
            previous: None,
            wanted: None,
            is_seeking: Arc::default(),
            patience: PATIENCE,
        };
        preview.set_size(size);
        Ok(preview)
    }

    pub fn has_facecam(&self) -> bool {
        self.facecam.is_some()
    }

    fn set_size(&mut self, size: (u32, u32)) {
        self.renderer.set_size(size);
        self.layer
            .setDrawableSize(CGSize::new(size.0.into(), size.1.into()));
    }

    /// The shape of the finished video, as width divided by height.
    pub fn aspect(&self) -> f64 {
        let (width, height) = self.renderer.size();
        f64::from(width) / f64::from(height)
    }

    /// The size of an export with this longer side, or as large as the recording.
    pub fn output_size(&self, long: Option<u32>) -> (u32, u32) {
        render::output_size(self.renderer.scene(), self.recorded, long)
    }

    /// Draws in the size at which the layer is shown, in pixels on its shorter side.
    pub fn fit(&mut self, short_side: u32) {
        let size = render::canvas(
            self.renderer.scene(),
            self.recorded,
            Side::Short(short_side.max(2)),
        );
        if size != self.renderer.size() {
            self.set_size(size);
        }
        self.redraw();
    }

    /// Fails if the parts of the recording cannot be played. The look is changed either way.
    pub fn set_scene(&mut self, scene: Scene) -> Result<(), Reason> {
        let (width, height) = self.renderer.size();
        let size = render::canvas(&scene, self.recorded, Side::Short(width.min(height)));
        let cuts = Cuts::new(&scene.parts, self.length);
        self.renderer.set_scene(scene, self.length);
        self.set_size(size);
        let result = if cuts == self.cuts {
            Ok(())
        } else {
            self.set_cuts(cuts)
        };
        self.redraw();
        result
    }

    fn set_cuts(&mut self, cuts: Cuts) -> Result<(), Reason> {
        // Stays at the same moment of the recording.
        let moment = self.cuts.to_recording(self.time());
        let has_changed = cuts.is_cut(self.length) || self.cuts.is_cut(self.length);
        self.cuts = cuts;
        // A split alone changes nothing that can be seen or heard.
        if has_changed {
            self.screen.set_cuts(&self.cuts, self.length, self.mtm)?;
            if let Some(facecam) = &mut self.facecam {
                facecam.set_cuts(&self.cuts, self.length, self.mtm)?;
            }
            // The player for the old parts no longer answers.
            self.is_seeking = Arc::default();
            self.seek(self.cuts.to_video(moment));
        }
        Ok(())
    }

    /// The length of the finished video.
    pub fn length(&self) -> f64 {
        self.cuts.length()
    }

    pub fn cuts(&self) -> &Cuts {
        &self.cuts
    }

    fn redraw(&mut self) {
        self.patience = PATIENCE;
    }

    pub fn is_playing(&self) -> bool {
        // SAFETY: a plain property read.
        unsafe { self.screen.player.rate() != 0.0 }
    }

    pub fn play(&mut self) {
        if self.time() >= self.length() - 0.05 {
            self.seek(0.0);
        }
        // SAFETY: plain calls.
        unsafe {
            self.screen.player.play();
            if let Some(facecam) = &self.facecam {
                facecam.player.play();
            }
        }
    }

    pub fn pause(&mut self) {
        // SAFETY: plain calls.
        unsafe {
            self.screen.player.pause();
            if let Some(facecam) = &self.facecam {
                facecam.player.pause();
            }
        }
        // Brings the two back to exactly the same moment.
        self.seek(self.time());
    }

    /// The current moment of the finished video.
    pub fn time(&self) -> f64 {
        // SAFETY: a plain property read.
        let now = unsafe { self.screen.player.currentTime() };
        self.wanted
            .unwrap_or(if now.timescale > 0 {
                now.value as f64 / f64::from(now.timescale)
            } else {
                0.0
            })
            .clamp(0.0, self.length())
    }

    pub fn seek(&mut self, to: f64) {
        self.wanted = Some(to.clamp(0.0, self.length()));
        self.redraw();
        self.go();
    }

    /// Goes to the wanted place, unless the player is still on its way to another one. Dragging
    /// asks for many places, and only the last one matters.
    fn go(&mut self) {
        if self.is_seeking.load(Ordering::Acquire) {
            return;
        }
        let Some(to) = self.wanted.take() else {
            return;
        };
        self.is_seeking.store(true, Ordering::Release);
        let is_seeking = self.is_seeking.clone();
        let done = RcBlock::new(move |_: Bool| is_seeking.store(false, Ordering::Release));
        // SAFETY: plain calls.
        unsafe {
            let (to, exact) = (time((to * 600.0).round() as i64, 600), time(0, 1));
            if let Some(facecam) = &self.facecam {
                facecam
                    .player
                    .seekToTime_toleranceBefore_toleranceAfter(to, exact, exact);
            }
            self.screen
                .player
                .seekToTime_toleranceBefore_toleranceAfter_completionHandler(
                    to, exact, exact, &done,
                );
        }
    }

    /// Whether there is anything to draw soon. If not, nothing has to run at all.
    pub fn is_busy(&self) -> bool {
        // However long the first frame takes, the preview must not stay empty.
        self.screen.is_loading()
            || self.is_playing()
            || self.patience > 0
            || self.wanted.is_some()
            || self.is_seeking.load(Ordering::Acquire)
    }

    /// Draws the current moment. To be called for each refresh of the screen while busy.
    pub fn tick(&mut self) -> Result<(), Reason> {
        self.go();
        self.patience = self.patience.saturating_sub(1);
        // A frame that comes on the way to another place is not the one to wait for.
        let is_there = self.wanted.is_none() && !self.is_seeking.load(Ordering::Acquire);
        if self.screen.update() && is_there {
            self.patience = self.patience.min(REST);
        }
        if let Some(facecam) = &mut self.facecam {
            facecam.update();
        }
        let Some(screen) = &self.screen.current else {
            return Ok(());
        };
        if let Some(previous) = self.previous.take() {
            previous.finish()?;
        }
        // Zooms, captions and the pointer are in the time of the recording.
        let now = self.cuts.to_recording(self.time());
        autoreleasepool(|_| {
            // There is none while the window is hidden.
            let Some(drawable) = self.layer.nextDrawable() else {
                return Ok(());
            };
            let pictures = Pictures {
                screen,
                facecam: self.facecam.as_ref().and_then(|f| f.current.as_deref()),
            };
            let show: &ProtocolObject<dyn MTLDrawable> = ProtocolObject::from_ref(&*drawable);
            let drawing =
                self.renderer
                    .draw_texture(now, &pictures, &drawable.texture(), Some(show))?;
            self.previous = Some(drawing);
            Ok(())
        })
    }
}
