//! Plays a recording with its effects into a layer. It uses the same renderer as the export.

use std::path::Path;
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

use crate::cuts::{Cuts, Part};
use crate::marks::Space;
use crate::mix;
use crate::reel::Reel;
use crate::render::{self, Drawing, Pictures, Renderer, Side};
use crate::scene::{Point, Scene, Sound};

/// The longer side of the frames that are decoded for the preview. The export uses all pixels.
const MAX_SIDE: u32 = 1920;
/// Looks for a new frame this many times after a change. On a busy Mac, the player needs a while.
const PATIENCE: u32 = 180;
/// Draws this many more times once the frame is there, for the facecam and the last details.
const REST: u32 = 5;

/// Everything a player needs to know.
struct Plan<'a> {
    reel: &'a Reel,
    cuts: &'a Cuts,
    sounds: &'a [Sound],
    mtm: MainThreadMarker,
}

/// What a player plays: the pictures of the clips with their sound, or only the facecam.
fn item(
    plan: &Plan,
    pixels: &NSDictionary<NSString, AnyObject>,
    of_facecam: bool,
) -> Result<(Retained<AVPlayerItem>, Retained<AVPlayerItemVideoOutput>), Reason> {
    let Plan {
        reel, cuts, mtm, ..
    } = *plan;
    // SAFETY: plain calls, and `pixels` holds what Core Video documents.
    unsafe {
        let output = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(
            AVPlayerItemVideoOutput::alloc(),
            Some(pixels),
        );
        let first = reel.first();
        let file = if of_facecam {
            first.facecam.as_ref().map(|facecam| &facecam.path)
        } else {
            Some(&first.path)
        };
        let is_plain = cuts.is_plain() && plan.sounds.is_empty();
        let item = if let Some(file) = file.filter(|_| is_plain) {
            let url = NSURL::from_file_path(file).ok_or("the file path is not valid")?;
            AVPlayerItem::playerItemWithURL(&url, mtm)
        } else {
            let mix = AVMutableComposition::composition();
            mix::pictures(&mix, reel, cuts, of_facecam)?;
            let volumes = (!of_facecam)
                .then(|| mix::sounds(&mix, reel, cuts, plan.sounds))
                .transpose()?;
            let item = AVPlayerItem::playerItemWithAsset(&mix, mtm);
            item.setAudioMix(volumes.as_deref().map(|volumes| &**volumes));
            item
        };
        item.addOutput(&output);
        Ok((item, output))
    }
}

/// A player and its frames.
struct Track {
    is_facecam: bool,
    player: Retained<AVPlayer>,
    pixels: Retained<NSDictionary<NSString, AnyObject>>,
    output: Retained<AVPlayerItemVideoOutput>,
    /// The frame that is shown, and its place in the finished video.
    current: Option<(CFRetained<CVPixelBuffer>, f64)>,
}

impl Track {
    /// All frames get the shape of `size`, which is how the first video is stored.
    fn open(plan: &Plan, (width, height): (u32, u32), is_facecam: bool) -> Result<Self, Reason> {
        // Smaller frames than recorded save a lot of memory, and the preview is smaller anyway.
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
            let (item, output) = item(plan, &pixels, is_facecam)?;
            let player = AVPlayer::playerWithPlayerItem(Some(&item), plan.mtm);
            player.setActionAtItemEnd(AVPlayerActionAtItemEnd::Pause);
            // Two players that wait for data on their own would not stay together.
            player.setAutomaticallyWaitsToMinimizeStalling(false);
            Ok(Self {
                is_facecam,
                player,
                pixels,
                output,
                current: None,
            })
        }
    }

    /// Plays other clips from now on. The last frame stays until then.
    fn set_plan(&mut self, plan: &Plan) -> Result<(), Reason> {
        let (item, output) = item(plan, &self.pixels, self.is_facecam)?;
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
                self.current = Some((picture.into(), now.seconds()));
                return true;
            }
        }
        false
    }
}

/// A second player for the facecam, if any video has one.
fn open_facecam(plan: &Plan) -> Result<Option<Track>, Reason> {
    let mut files = plan.reel.sources().iter();
    let facecam = files.find_map(|source| source.facecam.as_ref());
    facecam
        .map(|facecam| Track::open(plan, facecam.stored.size, true))
        .transpose()
}

/// Whether nothing but volumes is different, and the player already has a mix for them.
fn is_same_but_volume(old: &Preview, cuts: &Cuts, sounds: &[Sound]) -> bool {
    let was_plain = old.cuts.is_plain() && old.sounds.is_empty();
    let plain = |part: &Part| Part {
        volume: 1.0,
        microphone: 1.0,
        system: 1.0,
        ..*part
    };
    // With another balance, the sound comes from other files.
    let is_same_part =
        |a: &Part, b: &Part| plain(a) == plain(b) && a.has_own_mix() == b.has_own_mix();
    let is_same_sound = |a: &Sound, b: &Sound| {
        (&a.path, a.start, a.length, a.offset) == (&b.path, b.start, b.length, b.offset)
    };
    let (parts, old_parts) = (cuts.parts(), old.cuts.parts());
    !was_plain
        && parts.len() == old_parts.len()
        && sounds.len() == old.sounds.len()
        && parts.iter().zip(old_parts).all(|(a, b)| is_same_part(a, b))
        && sounds
            .iter()
            .zip(&old.sounds)
            .all(|(a, b)| is_same_sound(a, b))
}

pub struct Preview {
    pub layer: Retained<CAMetalLayer>,
    screen: Track,
    facecam: Option<Track>,
    renderer: Renderer,
    reel: Reel,
    cuts: Cuts,
    /// What else there is to hear.
    sounds: Vec<Sound>,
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
    pub fn open(video: &Path, scene: Scene, mtm: MainThreadMarker) -> Result<Self, Reason> {
        let reel = Reel::open(video, &scene.extras, scene.facecam.file.as_deref())?;
        let cuts = Cuts::new(&scene.parts, &reel.lengths());
        let sounds = scene.sounds.clone();
        let plan = Plan {
            reel: &reel,
            cuts: &cuts,
            sounds: &sounds,
            mtm,
        };
        let screen = Track::open(&plan, reel.first().stored.size, false)?;
        let facecam = open_facecam(&plan)?;
        let size = render::canvas(&scene, reel.first().size(), Side::Short(720));
        let renderer = render::open(&reel, scene, size)?;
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
            reel,
            cuts,
            sounds,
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
        render::output_size(self.renderer.scene(), self.reel.first().size(), long)
    }

    /// Draws in the size at which the layer is shown, in pixels on its shorter side.
    pub fn fit(&mut self, short_side: u32) {
        let size = render::canvas(
            self.renderer.scene(),
            self.reel.first().size(),
            Side::Short(short_side.max(2)),
        );
        if size != self.renderer.size() {
            self.set_size(size);
        }
        self.redraw();
    }

    /// Fails if the clips cannot be played. The look is changed either way.
    pub fn set_scene(&mut self, scene: Scene) -> Result<(), Reason> {
        let (has_new_facecam, has_new_reel) = {
            let old = self.renderer.scene();
            let has_new_facecam = old.facecam.file != scene.facecam.file;
            (
                has_new_facecam,
                has_new_facecam || old.extras != scene.extras,
            )
        };
        if has_new_reel {
            let video = self.reel.first().path.clone();
            self.reel = Reel::open(&video, &scene.extras, scene.facecam.file.as_deref())?;
            if has_new_facecam {
                // It can have another size.
                self.facecam = None;
            }
            self.renderer.set_log(render::log(&self.reel)?);
        }
        let (width, height) = self.renderer.size();
        let size = render::canvas(
            &scene,
            self.reel.first().size(),
            Side::Short(width.min(height)),
        );
        let cuts = Cuts::new(&scene.parts, &self.reel.lengths());
        let sounds = scene.sounds.clone();
        self.renderer.set_scene(scene, self.reel.length());
        self.set_size(size);
        let result = self.set_plan(cuts, sounds, has_new_reel);
        self.redraw();
        result
    }

    fn set_plan(&mut self, cuts: Cuts, sounds: Vec<Sound>, is_new: bool) -> Result<(), Reason> {
        // Stays at the same moment of the reel.
        let time = self.time();
        let moment = self.cuts.to_recording(time);
        let is_moved = self.cuts.parts() != cuts.parts() && self.cuts.joined() != cuts.joined();
        let has_changed = is_new || is_moved || self.sounds != sounds;
        let only_louder = has_changed && !is_new && is_same_but_volume(self, &cuts, &sounds);
        self.cuts = cuts;
        self.sounds = sounds;
        // A split alone changes nothing that can be seen or heard.
        if !has_changed {
            return Ok(());
        }
        let plan = Plan {
            reel: &self.reel,
            cuts: &self.cuts,
            sounds: &self.sounds,
            mtm: self.mtm,
        };
        if only_louder {
            // The volume of what plays can change without a break.
            // SAFETY: plain calls.
            unsafe {
                let mix = AVMutableComposition::composition();
                mix::pictures(&mix, &self.reel, &self.cuts, false)?;
                let volumes = mix::sounds(&mix, &self.reel, &self.cuts, &self.sounds)?;
                if let Some(item) = self.screen.player.currentItem() {
                    item.setAudioMix(Some(&volumes));
                }
            }
            return Ok(());
        }
        self.screen.set_plan(&plan)?;
        match &mut self.facecam {
            Some(facecam) => facecam.set_plan(&plan)?,
            None => self.facecam = open_facecam(&plan)?,
        }
        // The player for the old clips no longer answers.
        self.is_seeking = Arc::default();
        let place = if is_moved || is_new {
            self.cuts.to_video(moment)
        } else {
            time
        };
        self.seek(place);
        Ok(())
    }

    /// The length of the finished video.
    pub fn length(&self) -> f64 {
        self.cuts.length()
    }

    pub fn cuts(&self) -> &Cuts {
        &self.cuts
    }

    /// The text at a point of the picture, both from 0 to 1.
    pub fn note_at(&self, point: Point) -> Option<usize> {
        let now = self.cuts.to_recording(self.time());
        self.renderer.note_at(now, point)
    }

    /// Where the recording is in the picture on screen.
    pub fn space(&self) -> Space {
        self.renderer.space()
    }

    pub fn reel(&self) -> &Reel {
        &self.reel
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
        let Some((screen, shown)) = &self.screen.current else {
            return Ok(());
        };
        // Right after a cut, the last frame can still be that of another video.
        let (part, moment) = self.cuts.at(*shown);
        let source = self.reel.at(self.cuts.parts()[part].start);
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
            let facecam = source.facecam.as_ref().and_then(|own| {
                let (picture, _) = self.facecam.as_ref()?.current.as_ref()?;
                Some((&**picture, own.stored.turns))
            });
            let pictures = Pictures {
                screen,
                size: source.size(),
                turns: source.stored.turns,
                is_cropped: source.start == 0.0,
                moment,
                facecam,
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
