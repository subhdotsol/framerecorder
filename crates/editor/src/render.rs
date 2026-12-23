//! Draws finished frames with Metal. The preview and the export use the same code.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{self, NonNull};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFRetained, CFString};
use objc2_core_video::*;
use objc2_foundation::NSString;
use objc2_metal::*;

use crate::find::{area_at, around};
use crate::log::Log;
use crate::marks::Space;
use crate::motion::{Motion, View};
use crate::paint::{self, CaptionSpace, Device, PointerImage, Text, Texture};
use crate::reel::Reel;
use crate::samples::included_folder;
use crate::scene::{
    Background, ClickEffect, Color, Cover, Entrance, Mark, Note, Point, Scene, Shape,
};

pub type Reason = String;
type Pipeline = Retained<ProtocolObject<dyn MTLRenderPipelineState>>;
type Encoder = ProtocolObject<dyn MTLRenderCommandEncoder>;

const SHADER: &str = include_str!("shader.metal");
/// Distances, compared with the shorter side of the canvas.
const SHADOW: f32 = 0.06;
const BLUR: f32 = 0.09;
/// How much smaller the facecam gets while zoomed in, and the pointer while pressed.
const FACECAM_SHRINK: f32 = 0.3;
const POINTER_PRESS: f32 = 0.5;
/// How far the pointer leans at most, in radians, and for one width per second.
const LEAN: f32 = 0.6;
const LEAN_SPEED: f32 = 0.5;
/// The size of a click in points.
const CLICK_SIZE: f32 = 60.0;
const HALO: Color = [1.0, 0.85, 0.25];
/// The longest line of a text, compared with the width of the canvas.
const NOTE_WIDTH: f64 = 0.8;
/// The longer side of the picture that masks are made from. More would show nothing else.
const SOFT: f32 = 960.0;
/// How far a mask mixes what is below it, in pixels of that picture: at least, and how much more
/// at full strength. With less than this, usual text could be guessed.
const MASK: (f32, f32) = (28.0, 62.0);
/// The sides of the tip of an arrow, compared with its thickness and at most with its length.
const TIP: (f32, f32) = (4.5, 0.5);
/// Seconds in which a caption or a text appears, and in which it moves to its place.
const FADE: f64 = 0.12;
const ENTER: f64 = 0.35;
/// Seconds that the camera is open for each frame at full motion blur. Longer than a real one, or
/// it would hardly be seen.
const SHUTTER: f64 = 1.0 / 20.0;
/// Movements of fewer pixels are not blurred, and longer ones are made of at most so many moments.
const STILL: f32 = 1.5;
const MOMENTS: f32 = 24.0;
/// The longest smear of the pointer, compared with its size. A longer one could hardly be seen.
const SMEAR: f32 = 1.2;

/// The colors of our own wallpapers, from the top to the bottom.
pub const WAVES: [[Color; 3]; 16] = [
    [[0.42, 0.55, 0.98], [0.60, 0.36, 0.93], [0.95, 0.45, 0.62]],
    [[0.98, 0.76, 0.45], [0.96, 0.47, 0.35], [0.67, 0.20, 0.47]],
    [[0.55, 0.87, 0.93], [0.20, 0.57, 0.90], [0.10, 0.22, 0.62]],
    [[0.75, 0.93, 0.62], [0.17, 0.68, 0.53], [0.04, 0.32, 0.42]],
    [[0.10, 0.12, 0.28], [0.26, 0.20, 0.62], [0.58, 0.30, 0.86]],
    [[0.99, 0.86, 0.80], [0.97, 0.62, 0.66], [0.75, 0.40, 0.72]],
    [[0.96, 0.97, 0.99], [0.80, 0.85, 0.93], [0.56, 0.65, 0.82]],
    [[0.20, 0.22, 0.27], [0.11, 0.12, 0.16], [0.04, 0.05, 0.07]],
    [[0.99, 0.60, 0.30], [0.91, 0.24, 0.37], [0.27, 0.13, 0.51]],
    [[0.36, 0.89, 0.80], [0.26, 0.54, 0.95], [0.52, 0.27, 0.88]],
    [[0.98, 0.89, 0.55], [0.60, 0.80, 0.44], [0.13, 0.50, 0.42]],
    [[0.05, 0.16, 0.33], [0.05, 0.38, 0.58], [0.28, 0.76, 0.80]],
    [[0.93, 0.78, 0.98], [0.62, 0.62, 0.98], [0.30, 0.42, 0.90]],
    [[0.40, 0.07, 0.15], [0.78, 0.15, 0.22], [0.99, 0.55, 0.36]],
    [[0.90, 0.86, 0.79], [0.75, 0.66, 0.55], [0.45, 0.38, 0.33]],
    [[0.14, 0.27, 0.22], [0.25, 0.46, 0.33], [0.66, 0.77, 0.49]],
];

/// Has to match `Quad` in the shader, also in its size.
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct Quad {
    area: [f32; 4],
    source: [f32; 4],
    color: [f32; 4],
    second: [f32; 4],
    third: [f32; 4],
    canvas: [f32; 2],
    radius: f32,
    opacity: f32,
    grow: f32,
    kind: f32,
    softness: f32,
    angle: f32,
    pivot: [f32; 2],
}

/// The side of a canvas that is given, in pixels.
#[derive(Clone, Copy)]
pub enum Side {
    Short(u32),
    Long(u32),
    /// As large as the recording.
    Recorded,
}

/// The size of a finished video with this longer side, or as large as the recording.
pub fn output_size(scene: &Scene, recorded: (u32, u32), long: Option<u32>) -> (u32, u32) {
    canvas(scene, recorded, long.map_or(Side::Recorded, Side::Long))
}

/// The size of a picture with this `side`, in the shape that `scene` asks for.
pub fn canvas(scene: &Scene, recorded: (u32, u32), side: Side) -> (u32, u32) {
    let recorded = [
        f64::from(recorded.0) * f64::from(scene.crop[2]),
        f64::from(recorded.1) * f64::from(scene.crop[3]),
    ];
    let aspect = match scene.aspect {
        Some((w, h)) => f64::from(w) / f64::from(h),
        None => recorded[0] / recorded[1],
    };
    let stretch = aspect.max(1.0 / aspect);
    let short = match side {
        Side::Short(side) => f64::from(side),
        Side::Long(side) => f64::from(side) / stretch,
        Side::Recorded => recorded[0].min(recorded[1]),
    };
    let long = short * stretch;
    let even = |side: f64| ((side / 2.0).round() as u32 * 2).max(2);
    let (short, long) = (even(short), even(long));
    if aspect >= 1.0 {
        (long, short)
    } else {
        (short, long)
    }
}

pub struct Renderer {
    device: Retained<Device>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    cache: CFRetained<CVMetalTextureCache>,
    waves: Pipeline,
    blurred: Pipeline,
    click: Pipeline,
    shadow: Pipeline,
    video: Pipeline,
    video_moving: Pipeline,
    sprite: Pipeline,
    sprite_moving: Pipeline,
    mask_color: Pipeline,
    mask_picture: Pipeline,
    arrow: Pipeline,
    size: (u32, u32),
    scene: Scene,
    motion: Motion,
    log: Log,
    /// The movement still is that of another log.
    has_new_log: bool,
    /// The finished background. It is drawn once, and again after a change.
    backdrop: Option<Texture>,
    pointers: HashMap<String, Option<PointerImage>>,
    /// The caption on screen, by its number and that of the spoken word.
    caption: Option<(usize, Option<usize>, Texture, [f32; 2])>,
    /// Texts that were on screen, by their number.
    notes: HashMap<usize, (Note, Texture, [f32; 2])>,
    /// Pictures on the video. Nothing for a file that cannot be opened.
    images: HashMap<PathBuf, Option<Texture>>,
    /// A small version of the recording, for masks.
    soft: Option<Texture>,
    /// Where the recording was in the last frame.
    space: Space,
}

/// What a camera would see of a movement in one frame.
#[derive(Clone, Copy)]
struct Shutter {
    /// The moments when it opens and closes, and where the recording is then.
    open: (f64, [f32; 4]),
    close: (f64, [f32; 4]),
}

/// How a text is drawn while it comes and goes.
struct Pose {
    /// Compared with the height of the canvas.
    offset: [f32; 2],
    scale: f32,
    opacity: f32,
}

impl Pose {
    /// `edge` is how many seconds it has been there, or how many are left if that is less.
    fn of(entrance: Entrance, edge: f64) -> Self {
        let done = (edge / ENTER).clamp(0.0, 1.0) as f32;
        // Quick at first, and then slower and slower.
        let rest = (1.0 - done).powi(3);
        let plain = Self {
            offset: [0.0, 0.0],
            scale: 1.0,
            opacity: (edge / FADE).clamp(0.0, 1.0) as f32,
        };
        match entrance {
            Entrance::None => Self {
                opacity: 1.0,
                ..plain
            },
            Entrance::Fade => plain,
            Entrance::Rise => Self {
                offset: [0.0, 0.06 * rest],
                ..plain
            },
            Entrance::Drop => Self {
                offset: [0.0, -0.06 * rest],
                ..plain
            },
            Entrance::Slide => Self {
                offset: [-0.12 * rest, 0.0],
                ..plain
            },
            Entrance::Pop => {
                // Goes past its size once, and comes back.
                let swing = (done * std::f32::consts::PI * 1.5).cos();
                Self {
                    scale: 1.0 - 0.45 * swing * (1.0 - done).powi(2),
                    ..plain
                }
            }
        }
    }

    /// Moves a picture that is `size` large and belongs to `at`, the place of its corner.
    fn area(&self, at: [f32; 2], size: [f32; 2], canvas: [f32; 2]) -> [f32; 4] {
        let new = size.map(|side| side * self.scale);
        let place = [0, 1].map(|i| {
            // On whole pixels, which keeps the text sharp.
            at[i].round() + (size[i] - new[i]) / 2.0 + (self.offset[i] * canvas[1]).round()
        });
        [place[0], place[1], new[0], new[1]]
    }
}

/// The pictures that belong to one moment of the video.
pub struct Pictures<'a> {
    pub screen: &'a CVPixelBuffer,
    /// The size it was recorded in. The picture may have been made smaller, in another shape.
    pub size: (u32, u32),
    /// Quarter turns to the right that the picture needs. `size` is that of the turned one.
    pub turns: u8,
    /// Only the recording itself is cropped, and not what was added.
    pub is_cropped: bool,
    /// The moment of the reel that the picture is from. While a video plays, that can be a little
    /// earlier than the moment that is drawn.
    pub moment: f64,
    /// The picture of the camera, and the quarter turns that it needs.
    pub facecam: Option<(&'a CVPixelBuffer, u8)>,
}

impl Renderer {
    pub fn new(scene: Scene, log: Log, length: f64, size: (u32, u32)) -> Result<Self, Reason> {
        let device = MTLCreateSystemDefaultDevice().ok_or("this Mac has no graphics support")?;
        let queue = device.newCommandQueue().ok_or("Metal is not available")?;
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(SHADER), None)
            .map_err(|error| error.localizedDescription().to_string())?;
        let pipeline = |name| pipeline(&device, &library, name);
        let motion = Motion::new(&log, &scene, length);
        Ok(Self {
            cache: texture_cache(&device)?,
            waves: pipeline("waves")?,
            blurred: pipeline("blurred")?,
            click: pipeline("click")?,
            shadow: pipeline("shadow")?,
            video: pipeline("video")?,
            video_moving: pipeline("video_moving")?,
            sprite: pipeline("sprite")?,
            sprite_moving: pipeline("sprite_moving")?,
            mask_color: pipeline("mask_color")?,
            mask_picture: pipeline("mask_picture")?,
            arrow: pipeline("arrow")?,
            queue,
            size,
            motion,
            log,
            has_new_log: false,
            backdrop: None,
            pointers: HashMap::new(),
            caption: None,
            notes: HashMap::new(),
            images: HashMap::new(),
            soft: None,
            space: Space::default(),
            scene,
            device,
        })
    }

    pub(crate) fn device(&self) -> &Device {
        &self.device
    }

    pub(crate) fn scene(&self) -> &Scene {
        &self.scene
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    pub(crate) fn space(&self) -> Space {
        self.space
    }

    /// Uses the pointer of another reel. The movement follows with the next scene.
    pub(crate) fn set_log(&mut self, log: Log) {
        self.log = log;
        self.has_new_log = true;
    }

    /// Changes the look.
    pub(crate) fn set_scene(&mut self, scene: Scene, length: f64) {
        let old = std::mem::replace(&mut self.scene, scene);
        let scene = &self.scene;
        let has_moved = std::mem::take(&mut self.has_new_log)
            || old.zooms != scene.zooms
            || old.crop != scene.crop
            || old.pace != scene.pace
            || old.connects_zooms != scene.connects_zooms;
        // Working out all movement again is quick, but not needed for a new color.
        let has_moved = has_moved || scene.pointer.returns && old.parts != scene.parts;
        if has_moved || old.pointer != scene.pointer {
            self.motion = Motion::new(&self.log, scene, length);
            self.pointers.clear();
        }
        self.caption = None;
        if old.marks != scene.marks {
            let is_used = |path: &PathBuf| {
                let mut marks = scene.marks.iter();
                marks.any(
                    |mark| matches!(&mark.shape, Shape::Picture { path: own, .. } if own == path),
                )
            };
            self.images.retain(|path, _| is_used(path));
        }
        if old.background != scene.background || old.blur != scene.blur {
            self.backdrop = None;
        }
    }

    pub(crate) fn set_size(&mut self, size: (u32, u32)) {
        if size != self.size {
            self.size = size;
            self.caption = None;
            self.notes.clear();
            self.images.clear();
            self.pointers.clear();
            self.backdrop = None;
        }
    }

    /// Starts to draw the moment `time` into `target`, which holds BGRA pixels.
    pub fn draw(
        &mut self,
        time: f64,
        pictures: &Pictures,
        target: &CVPixelBuffer,
    ) -> Result<Drawing, Reason> {
        let target = self.texture(target, 0, MTLPixelFormat::BGRA8Unorm)?;
        let texture = CVMetalTextureGetTexture(&target).ok_or("no texture")?;
        let mut drawing = self.draw_texture(time, pictures, &texture, None)?;
        drawing.textures.push(target);
        Ok(drawing)
    }

    /// The same for any texture. `show` is what it belongs to, if it is on screen.
    pub(crate) fn draw_texture(
        &mut self,
        time: f64,
        pictures: &Pictures,
        target: &ProtocolObject<dyn MTLTexture>,
        show: Option<&ProtocolObject<dyn MTLDrawable>>,
    ) -> Result<Drawing, Reason> {
        let commands = self.queue.commandBuffer().ok_or("Metal is out of memory")?;
        self.prepare(time, &commands)?;
        let canvas = [self.size.0 as f32, self.size.1 as f32];
        let view = self.motion.view(time);
        let screen = self.planes(pictures.screen, pictures.turns)?;
        let size = [pictures.size.0 as f32, pictures.size.1 as f32];
        let crop = if pictures.is_cropped {
            self.scene.crop
        } else {
            [0.0, 0.0, 1.0, 1.0]
        };
        let shown = [size[0] * crop[2], size[1] * crop[3]];
        let area = self.screen_area(canvas, shown, view);
        let strength = self.scene.motion_blur;
        let shutter = self.shutter(time, strength, canvas, shown);
        let strength = self.scene.pointer.motion_blur;
        let pointer_shutter = self.shutter(time, strength, canvas, shown);
        self.space = Space {
            canvas,
            area,
            crop,
            zoom: view.scale,
        };
        let moment = pictures.moment;
        self.soften(moment, &commands, &screen, size)?;

        let encoder = commands
            .renderCommandEncoderWithDescriptor(&pass(target))
            .ok_or("Metal is out of memory")?;
        if let Some(backdrop) = &self.backdrop {
            draw(&encoder, &self.sprite, &whole(canvas), &[backdrop]);
        }
        self.draw_screen(&encoder, canvas, (area, crop), view, &screen, shutter);
        self.draw_masks(&encoder, moment, shutter);
        self.draw_pointer(&encoder, canvas, area, view, time, pointer_shutter);
        let facecam = pictures.facecam.filter(|_| self.scene.facecam.is_shown);
        let facecam = match facecam {
            Some((picture, turns)) => {
                let [width, height] = picture_size(picture);
                let size = if turns.is_multiple_of(2) {
                    [width, height]
                } else {
                    [height, width]
                };
                Some((self.planes(picture, turns)?, size))
            }
            None => None,
        };
        if let Some((planes, size)) = &facecam {
            self.draw_facecam(&encoder, canvas, view, planes, *size);
        }
        self.draw_marks(&encoder, time);
        self.draw_notes(&encoder, canvas, time);
        self.draw_caption(&encoder, canvas, time);
        encoder.endEncoding();
        if let Some(show) = show {
            commands.presentDrawable(show);
        }
        commands.commit();
        CVMetalTextureCache::flush(&self.cache, 0);
        let mut textures = vec![screen.luma, screen.chroma];
        textures.extend(facecam.into_iter().flat_map(|(p, _)| [p.luma, p.chroma]));
        Ok(Drawing { commands, textures })
    }

    /// Makes pictures that this frame needs and an earlier one did not.
    fn prepare(
        &mut self,
        time: f64,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
    ) -> Result<(), Reason> {
        if self.backdrop.is_none() {
            self.backdrop = Some(self.make_backdrop(commands)?);
        }
        let shape = self.shape(time).to_owned();
        if self.shows_pointer(time) && !self.pointers.contains_key(&shape) {
            let pointer = &self.scene.pointer;
            let level = self.scene.zooms.iter().map(|z| z.level).fold(1.0, f32::max);
            let scale =
                f64::from(self.size.0) / self.points(time) * f64::from(pointer.size * level);
            let image = paint::pointer(
                &self.device,
                pointer.style,
                pointer.click_color,
                &shape,
                scale,
            );
            if let Some(image) = &image {
                make_smaller_versions(commands, &image.texture);
            }
            self.pointers.insert(shape, image);
        }
        self.prepare_caption(time);
        self.prepare_notes(time);
        self.prepare_images(time, commands);
        Ok(())
    }

    fn marks_at(&self, time: f64) -> impl Iterator<Item = &Mark> {
        let marks = self.scene.marks.iter();
        marks.filter(move |mark| mark.is_shown(time))
    }

    fn prepare_images(&mut self, time: f64, commands: &ProtocolObject<dyn MTLCommandBuffer>) {
        let mut made = Vec::new();
        for mark in self.marks_at(time) {
            if let Shape::Picture { path, .. } = &mark.shape
                && !self.images.contains_key(path)
            {
                let side = self.size.0.max(self.size.1) as usize;
                let image = paint::whole_image(&self.device, path, side);
                if let Some(image) = &image {
                    make_smaller_versions(commands, image);
                }
                made.push((path.clone(), image));
            }
        }
        self.images.extend(made);
    }

    /// Makes a small version of the whole recording if a mask is made from it.
    fn soften(
        &mut self,
        time: f64,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        planes: &Planes,
        recorded: [f32; 2],
    ) -> Result<(), Reason> {
        let needs = |mark: &Mark| matches!(&mark.shape, Shape::Mask { cover, .. } if *cover != Cover::Color);
        if !self.marks_at(time).any(needs) {
            return Ok(());
        }
        let scale = SOFT / recorded[0].max(recorded[1]);
        let size = recorded.map(|side| (side * scale).round().max(1.0));
        let pixels = (size[0] as usize, size[1] as usize);
        let fits = |soft: &Texture| (soft.width(), soft.height()) == pixels;
        let soft = match self.soft.take().filter(fits) {
            Some(soft) => soft,
            None => {
                let levels = pixels.0.max(pixels.1).ilog2() as usize + 1;
                new_texture(&self.device, pixels, levels, MTLStorageMode::Private)?
            }
        };
        let quad = Quad {
            kind: planes.matrix,
            third: [planes.turns, 0.0, 0.0, 0.0],
            ..whole(size)
        };
        let textures = planes.textures();
        draw_into(commands, &soft, &self.video, &quad, &textures.each_ref())?;
        make_smaller_versions(commands, &soft);
        self.soft = Some(soft);
        Ok(())
    }

    fn prepare_caption(&mut self, time: f64) {
        let look = &self.scene.caption_look;
        let mut captions = self.scene.captions.iter();
        let now = captions.position(|c| c.start <= time && time < c.end);
        let now = now.filter(|_| look.are_shown).map(|i| {
            let words = &self.scene.captions[i].words;
            // The last word that has begun. Without times, no word is special.
            let spoken = words.iter().rposition(|word| word.start <= time);
            (i, spoken.or((!words.is_empty()).then_some(0)))
        });
        if now == self.caption.as_ref().map(|(i, spoken, ..)| (*i, *spoken)) {
            return;
        }
        let side = self.size.0.min(self.size.1).into();
        let space = CaptionSpace {
            side,
            width: f64::from(self.size.0) * f64::from(look.width),
            scale: look.size.into(),
        };
        self.caption = now.and_then(|(i, spoken)| {
            let caption = &self.scene.captions[i];
            // The text counts, because it may have been corrected.
            let has_times = caption.text.split_whitespace().count() == caption.words.len();
            let text = Text {
                spoken: spoken.filter(|_| has_times),
                font: look.font.as_deref(),
                ..Text::new(&caption.text, look.style, look.color)
            };
            let (texture, size) = paint::caption(&self.device, &text, &space)?;
            Some((i, now.and_then(|(_, spoken)| spoken), texture, size))
        });
    }

    /// The texts at `time`, with their number.
    fn notes_at(&self, time: f64) -> impl Iterator<Item = (usize, &Note)> {
        let notes = self.scene.notes.iter().enumerate();
        notes.filter(move |(_, note)| note.start <= time && time < note.end)
    }

    /// The text at a point of the canvas, both from 0 to 1. Only for texts that were just drawn.
    pub(crate) fn note_at(&self, time: f64, [x, y]: Point) -> Option<usize> {
        let canvas = [self.size.0 as f32, self.size.1 as f32];
        let is_hit = |(i, note): &(usize, &Note)| {
            self.notes.get(i).is_some_and(|(_, _, [w, h])| {
                (x - note.place[0]).abs() * canvas[0] <= w / 2.0
                    && (y - note.place[1]).abs() * canvas[1] <= h / 2.0
            })
        };
        // The last one is on top.
        self.notes_at(time)
            .filter(is_hit)
            .last()
            .map(|(number, _)| number)
    }

    fn prepare_notes(&mut self, time: f64) {
        // Where and when it is seen makes no difference for its picture.
        let looks_same = |a: &Note, b: &Note| {
            let moved = Note {
                start: b.start,
                end: b.end,
                place: b.place,
                entrance: b.entrance,
                ..a.clone()
            };
            moved == *b
        };
        let mut made = Vec::new();
        for (i, note) in self.notes_at(time) {
            let old = self.notes.get(&i);
            if old.is_some_and(|(old, ..)| looks_same(old, note)) {
                continue;
            }
            let space = CaptionSpace {
                side: self.size.0.min(self.size.1).into(),
                width: f64::from(self.size.0) * NOTE_WIDTH,
                scale: note.size.into(),
            };
            let text = Text {
                plain: Some(note.color),
                font: note.font.as_deref(),
                bold: note.bold,
                italic: note.italic,
                underlined: note.underlined,
                align: note.align,
                ..Text::new(&note.text, note.style, note.color)
            };
            let picture = paint::caption(&self.device, &text, &space);
            made.extend(picture.map(|(texture, size)| (i, (note.clone(), texture, size))));
        }
        self.notes.extend(made);
    }

    /// One of our wallpapers, for choosing it.
    pub(crate) fn wallpaper(&self, number: usize, size: (usize, usize)) -> Option<Texture> {
        let commands = self.queue.commandBuffer()?;
        let quad = waves(number, [size.0 as f32, size.1 as f32]);
        let target = new_texture(&self.device, size, 1, MTLStorageMode::Shared).ok()?;
        draw_into(&commands, &target, &self.waves, &quad, &[]).ok()?;
        commands.commit();
        commands.waitUntilCompleted();
        Some(target)
    }

    /// Draws the background into a picture of its own.
    fn make_backdrop(
        &self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
    ) -> Result<Texture, Reason> {
        let canvas = [self.size.0 as f32, self.size.1 as f32];
        let size = (self.size.0 as usize, self.size.1 as usize);
        let open = |path: &Path| {
            let image = paint::image(&self.device, path, size);
            image.ok_or_else(|| format!("the background {} cannot be opened", path.display()))
        };
        let sharp = match &self.scene.background {
            Background::Image(path) => open(path)?,
            Background::Included(name) => open(&included_folder().join(name))?,
            Background::Waves(number) => {
                let levels = size.0.max(size.1).ilog2() as usize + 1;
                let target = new_texture(&self.device, size, levels, MTLStorageMode::Private)?;
                draw_into(commands, &target, &self.waves, &waves(*number, canvas), &[])?;
                target
            }
        };
        let blur = self.scene.blur.clamp(0.0, 1.0);
        if blur == 0.0 {
            return Ok(sharp);
        }
        make_smaller_versions(commands, &sharp);
        let target = new_texture(&self.device, size, 1, MTLStorageMode::Private)?;
        let quad = Quad {
            softness: blur * BLUR * canvas[0].min(canvas[1]),
            ..whole(canvas)
        };
        draw_into(commands, &target, &self.blurred, &quad, &[&sharp])?;
        Ok(target)
    }

    /// How many points of the screen the picture is wide.
    fn points(&self, time: f64) -> f64 {
        let is_cropped = self.log.starts.get(1).is_none_or(|next| time < *next);
        let part = if is_cropped { self.scene.crop[2] } else { 1.0 };
        (self.log.width(time) * f64::from(part)).max(1.0)
    }

    fn shape(&self, time: f64) -> &str {
        if self.scene.pointer.is_always_arrow {
            "arrow"
        } else {
            self.log.shape(time)
        }
    }

    /// Where the screen is on the canvas. It gets larger than the canvas while zoomed in.
    fn screen_area(&self, canvas: [f32; 2], size: [f32; 2], view: View) -> [f32; 4] {
        let space = self.scene.padding.clamp(0.0, 0.45) * canvas[0].min(canvas[1]);
        let room = canvas.map(|side| side - 2.0 * space);
        let scale = (room[0] / size[0]).min(room[1] / size[1]) * view.scale;
        let [w, h] = size.map(|side| side * scale);
        [
            canvas[0] / 2.0 - view.center[0] * w,
            canvas[1] / 2.0 - view.center[1] * h,
            w,
            h,
        ]
    }

    /// Nothing while hardly anything moves.
    fn shutter(
        &self,
        time: f64,
        strength: f32,
        canvas: [f32; 2],
        shown: [f32; 2],
    ) -> Option<Shutter> {
        let strength = f64::from(strength.clamp(0.0, 1.0));
        if strength == 0.0 {
            return None;
        }
        let (open, close) = self.motion.shutter(time, SHUTTER * strength);
        let place = |time| self.screen_area(canvas, shown, self.motion.view(time));
        Some(Shutter {
            open: (open, place(open)),
            close: (close, place(close)),
        })
    }

    fn draw_screen(
        &self,
        encoder: &Encoder,
        canvas: [f32; 2],
        (area, source): ([f32; 4], [f32; 4]),
        view: View,
        planes: &Planes,
        shutter: Option<Shutter>,
    ) {
        let quad = Quad {
            area,
            source,
            canvas,
            radius: self.screen_radius(area),
            opacity: 1.0,
            kind: planes.matrix,
            third: [planes.turns, 0.0, 0.0, 0.0],
            grow: 1.0,
            ..Quad::default()
        };
        self.draw_shadow(encoder, &quad, self.scene.shadow, view.scale);
        if let Some(shutter) = shutter {
            let (from, to) = (shutter.open.1, shutter.close.1);
            let way = longest_way(from, to);
            if way >= STILL {
                let moving = Quad {
                    area: around(from, to),
                    second: from,
                    color: to,
                    third: [
                        planes.turns,
                        self.scene.corner_radius.clamp(0.0, 0.5),
                        0.0,
                        0.0,
                    ],
                    softness: (way / 2.0).clamp(6.0, MOMENTS).round(),
                    ..quad
                };
                let textures = planes.textures();
                return draw(encoder, &self.video_moving, &moving, &textures.each_ref());
            }
        }
        draw(encoder, &self.video, &quad, &planes.textures().each_ref());
    }

    fn draw_shadow(&self, encoder: &Encoder, quad: &Quad, strength: f32, scale: f32) {
        if strength > 0.0 {
            let grow = SHADOW * quad.canvas[0].min(quad.canvas[1]) * scale;
            let mut shadow = Quad {
                grow,
                opacity: strength,
                ..*quad
            };
            // Light comes from above.
            shadow.area[1] += grow / 4.0;
            draw(encoder, &self.shadow, &shadow, &[]);
        }
    }

    fn shows_pointer(&self, time: f64) -> bool {
        self.scene.pointer.is_shown && !self.log.is_hidden(time)
    }

    fn draw_pointer(
        &self,
        encoder: &Encoder,
        canvas: [f32; 2],
        area: [f32; 4],
        view: View,
        time: f64,
        shutter: Option<Shutter>,
    ) {
        let pointer = &self.scene.pointer;
        if !self.shows_pointer(time) {
            return;
        }
        let is_inside = |at: [f32; 2]| at.iter().all(|at| (0.0..=1.0).contains(at));
        let place = |at: [f32; 2]| [area[0] + at[0] * area[2], area[1] + at[1] * area[3]];
        let mut unit = area[2] / self.points(time) as f32;
        if pointer.keeps_size {
            unit /= view.scale;
        }
        let circle = |at: [f32; 2], side: f32, kind: f32, color: Color, opacity: f32, radius| {
            let [r, g, b] = color;
            let [x, y] = place(at);
            let quad = Quad {
                area: [x - side / 2.0, y - side / 2.0, side, side],
                color: [r, g, b, 1.0],
                canvas,
                radius,
                opacity,
                kind,
                ..Quad::default()
            };
            draw(encoder, &self.click, &quad, &[]);
        };
        let click = self.motion.click(time);
        let look = click.map(|click| (click, pointer.click_of(click.button)));
        if let Some((click, look)) = look.filter(|(click, _)| is_inside(click.point)) {
            let kind = match look.effect {
                ClickEffect::None => None,
                ClickEffect::Ripple => Some(0.0),
                ClickEffect::Pulse => Some(1.0),
                ClickEffect::Burst => Some(2.0),
                ClickEffect::Echo => Some(4.0),
                ClickEffect::Glow => Some(5.0),
            };
            let done = click.age as f32 / look.seconds.max(0.05);
            if let Some(kind) = kind.filter(|_| done < 1.0) {
                let side = CLICK_SIZE * look.size * unit;
                circle(click.point, side, kind, look.color, look.opacity, done);
            }
        }
        let spot = self.motion.spot(time);
        let Some(spot) = spot.filter(|spot| spot.opacity > 0.0 && is_inside(spot.point)) else {
            return;
        };
        if pointer.has_halo {
            let side = CLICK_SIZE * unit;
            circle(spot.point, side, 3.0, HALO, spot.opacity, 0.0);
        }
        let Some(Some(image)) = self.pointers.get(self.shape(time)) else {
            return;
        };
        let press = look.map_or(0.0, |(_, look)| look.press);
        let press = 1.0 - POINTER_PRESS * press * self.motion.press(time);
        let size = image.size.map(|side| side * unit * pointer.size * press);
        let pivot = place(spot.point);
        let angle = (spot.speed * LEAN_SPEED).clamp(-LEAN, LEAN) * pointer.sway;
        let quad = Quad {
            area: [
                pivot[0] - image.tip[0] * size[0],
                pivot[1] - image.tip[1] * size[1],
                size[0],
                size[1],
            ],
            canvas,
            opacity: spot.opacity,
            angle,
            pivot,
            ..whole(canvas)
        };
        if let Some(shutter) = shutter {
            // From where it is now, in pixels.
            let way = [shutter.open, shutter.close].map(|(time, area)| {
                let point = self.motion.spot(time).map_or(spot.point, |spot| spot.point);
                [0, 1].map(|i| area[i] + point[i] * area[i + 2] - pivot[i])
            });
            let length = |[from, to]: [[f32; 2]; 2]| (to[0] - from[0]).hypot(to[1] - from[1]);
            let short = (SMEAR * size[0].max(size[1]) / length(way).max(STILL)).min(1.0);
            let way = way.map(|at| at.map(|side| side * short));
            let long = length(way);
            if long >= STILL {
                // The picture itself may lean, and the way does not lean with it.
                let (sin, cos) = angle.sin_cos();
                let own = way
                    .map(|[x, y]| [(x * cos + y * sin) / size[0], (y * cos - x * sin) / size[1]]);
                let reach = way
                    .iter()
                    .flatten()
                    .fold(0.0, |far: f32, side| far.max(side.abs()));
                let moving = Quad {
                    second: [own[0][0], own[0][1], own[1][0], own[1][1]],
                    softness: (long / 2.0).clamp(6.0, MOMENTS).round(),
                    // Which of its smaller versions has the right size.
                    kind: (image.texture.width() as f32 / size[0]).log2().max(0.0),
                    grow: reach.ceil(),
                    ..quad
                };
                return draw(encoder, &self.sprite_moving, &moving, &[&image.texture]);
            }
        }
        draw(encoder, &self.sprite, &quad, &[&image.texture]);
    }

    fn draw_facecam(
        &self,
        encoder: &Encoder,
        canvas: [f32; 2],
        view: View,
        planes: &Planes,
        picture: [f32; 2],
    ) {
        let facecam = &self.scene.facecam;
        let short = canvas[0].min(canvas[1]);
        let mut width = facecam.size.clamp(0.05, 1.0) * short;
        if facecam.shrinks_with_zoom {
            width *= 1.0 - FACECAM_SHRINK * (view.scale - 1.0).clamp(0.0, 1.0);
        }
        let ratio = facecam.ratio.clamp(0.3, 2.0);
        let size = [width, width * ratio];
        let margin = facecam.margin.clamp(0.0, 0.3) * short;
        let place = |i: usize| {
            let room = canvas[i] - size[i] - 2.0 * margin;
            margin + room * facecam.place[i].clamp(0.0, 1.0)
        };
        // As much as possible of the middle of the picture, in the shape of the area.
        let fit = (picture[0] / size[0]).min(picture[1] / size[1]) / facecam.closer.clamp(1.0, 8.0);
        let part = [size[0] * fit / picture[0], size[1] * fit / picture[1]];
        let from = [0, 1].map(|i| (1.0 - part[i]) * facecam.focus[i].clamp(0.0, 1.0));
        let mut source = [from[0], from[1], part[0], part[1]];
        if facecam.is_mirrored {
            source[0] += source[2];
            source[2] = -source[2];
        }
        let shorter = size[0].min(size[1]);
        let softness = facecam.softness.clamp(0.0, 1.0);
        let quad = Quad {
            area: [place(0), place(1), size[0], size[1]],
            source,
            canvas,
            radius: facecam.roundness.clamp(0.0, 1.0) * shorter / 2.0,
            opacity: 1.0,
            kind: planes.matrix,
            third: [planes.turns, 0.0, 0.0, 0.0],
            grow: 1.0,
            softness: softness * shorter / 3.0,
            ..Quad::default()
        };
        // A soft edge has nothing that could throw a shadow.
        self.draw_shadow(
            encoder,
            &quad,
            facecam.shadow * (1.0 - 4.0 * softness).max(0.0),
            0.5,
        );
        draw(encoder, &self.video, &quad, &planes.textures().each_ref());
    }

    fn screen_radius(&self, area: [f32; 4]) -> f32 {
        self.scene.corner_radius.clamp(0.0, 0.5) * area[2].min(area[3])
    }

    /// Masks come and go at once. While one fades, what it hides could be seen.
    ///
    /// What moves is smeared over all places where it was while the shutter was open, so a mask
    /// covers all of them.
    fn draw_masks(&self, encoder: &Encoder, time: f64, shutter: Option<Shutter>) {
        let space = &self.space;
        for mark in self.marks_at(time) {
            let Shape::Mask {
                area,
                cover,
                strength,
                color,
                roundness,
                track,
            } = &mark.shape
            else {
                continue;
            };
            let area = area_at(track, time).unwrap_or(*area);
            let place = |space: &Space| {
                let from = space.pixels([area[0], area[1]]);
                let to = space.pixels([area[0] + area[2], area[1] + area[3]]);
                [from[0], from[1], to[0] - from[0], to[1] - from[1]]
            };
            let mut shown = place(space);
            let shorter = shown[2].min(shown[3]);
            let mut source = area;
            // Where the recording itself can be seen.
            let mut screen = space.area;
            if let Some(shutter) = shutter {
                for (_, area) in [shutter.open, shutter.close] {
                    shown = around(shown, place(&Space { area, ..*space }));
                    screen = around(screen, area);
                }
                let part = |x: f32, y: f32| [x / space.canvas[0], y / space.canvas[1]];
                let from = space.to_recording(part(shown[0], shown[1]));
                let to = space.to_recording(part(shown[0] + shown[2], shown[1] + shown[3]));
                source = [from[0], from[1], to[0] - from[0], to[1] - from[1]];
            }
            let [r, g, b] = *color;
            let quad = Quad {
                area: shown,
                source,
                color: [r, g, b, 1.0],
                second: screen,
                third: [self.screen_radius(space.area), 0.0, 0.0, 0.0],
                canvas: space.canvas,
                radius: roundness.clamp(0.0, 1.0) * shorter / 2.0,
                grow: 1.0,
                kind: if *cover == Cover::Pixels { 1.0 } else { 0.0 },
                softness: MASK.0 + MASK.1 * strength.clamp(0.0, 1.0),
                ..Quad::default()
            };
            match (cover, &self.soft) {
                (Cover::Blur | Cover::Pixels, Some(soft)) => {
                    draw(encoder, &self.mask_picture, &quad, &[soft]);
                }
                _ => draw(encoder, &self.mask_color, &quad, &[]),
            }
        }
    }

    /// Arrows, and pictures in front of them.
    fn draw_marks(&self, encoder: &Encoder, time: f64) {
        let space = &self.space;
        let fade = |mark: &Mark| {
            let edge = (time - mark.start).min(mark.end - time);
            (edge / FADE).clamp(0.0, 1.0) as f32
        };
        for mark in self.marks_at(time) {
            let Shape::Arrow {
                from,
                to,
                width,
                color,
            } = &mark.shape
            else {
                continue;
            };
            let (from, to) = (space.pixels(*from), space.pixels(*to));
            let size = [(to[0] - from[0]).abs(), (to[1] - from[1]).abs()];
            let length = size[0].hypot(size[1]);
            // Without a length, it has no direction either.
            if length < 1.0 {
                continue;
            }
            let stroke = space.stroke(*width).max(1.0);
            let tip = (stroke * TIP.0).min(length * TIP.1);
            let [r, g, b] = *color;
            let quad = Quad {
                area: [
                    from[0].min(to[0]),
                    from[1].min(to[1]),
                    size[0].max(1.0),
                    size[1].max(1.0),
                ],
                source: [from[0], from[1], to[0], to[1]],
                color: [r, g, b, 1.0],
                canvas: space.canvas,
                radius: stroke / 2.0,
                opacity: fade(mark),
                grow: tip + 2.0 * stroke + 3.0,
                softness: tip,
                ..Quad::default()
            };
            draw(encoder, &self.arrow, &quad, &[]);
        }
        for mark in self.marks_at(time) {
            let Shape::Picture {
                path,
                place,
                size,
                ratio,
                opacity,
                roundness,
            } = &mark.shape
            else {
                continue;
            };
            let Some(Some(image)) = self.images.get(path) else {
                continue;
            };
            let [w, h] = space.picture(*size, *ratio);
            let quad = Quad {
                area: [
                    space.canvas[0] * place[0] - w / 2.0,
                    space.canvas[1] * place[1] - h / 2.0,
                    w,
                    h,
                ],
                opacity: fade(mark) * opacity.clamp(0.0, 1.0),
                radius: roundness.clamp(0.0, 1.0) * w.min(h) / 2.0,
                ..whole(space.canvas)
            };
            draw(encoder, &self.sprite, &quad, &[image]);
        }
    }

    fn draw_notes(&self, encoder: &Encoder, canvas: [f32; 2], time: f64) {
        for (i, note) in self.notes_at(time) {
            let Some((_, texture, [w, h])) = self.notes.get(&i) else {
                continue;
            };
            let pose = Pose::of(note.entrance, (time - note.start).min(note.end - time));
            let at = [
                canvas[0] * note.place[0] - w / 2.0,
                canvas[1] * note.place[1] - h / 2.0,
            ];
            let quad = Quad {
                area: pose.area(at, [*w, *h], canvas),
                opacity: pose.opacity,
                ..whole(canvas)
            };
            draw(encoder, &self.sprite, &quad, &[texture]);
        }
    }

    fn draw_caption(&self, encoder: &Encoder, canvas: [f32; 2], time: f64) {
        let Some((number, _, texture, [w, h])) = &self.caption else {
            return;
        };
        let start = self.scene.captions.get(*number).map_or(0.0, |c| c.start);
        let look = &self.scene.caption_look;
        // The next one follows at once, so only its start moves.
        let pose = Pose::of(look.entrance, time - start);
        let at = [
            (canvas[0] - w) / 2.0,
            (canvas[1] - h) * look.place.clamp(0.0, 1.0),
        ];
        let quad = Quad {
            area: pose.area(at, [*w, *h], canvas),
            opacity: pose.opacity,
            ..whole(canvas)
        };
        draw(encoder, &self.sprite, &quad, &[texture]);
    }

    /// The brightness and color of a video frame, without copying them.
    fn planes(&self, picture: &CVPixelBuffer, turns: u8) -> Result<Planes, Reason> {
        Ok(Planes {
            luma: self.texture(picture, 0, MTLPixelFormat::R8Unorm)?,
            chroma: self.texture(picture, 1, MTLPixelFormat::RG8Unorm)?,
            matrix: if is_rec_601(picture) { 1.0 } else { 0.0 },
            turns: turns.into(),
        })
    }

    fn texture(
        &self,
        picture: &CVPixelBuffer,
        plane: usize,
        format: MTLPixelFormat,
    ) -> Result<CFRetained<CVMetalTexture>, Reason> {
        let (width, height) = if CVPixelBufferIsPlanar(picture) {
            (
                CVPixelBufferGetWidthOfPlane(picture, plane),
                CVPixelBufferGetHeightOfPlane(picture, plane),
            )
        } else {
            (
                CVPixelBufferGetWidth(picture),
                CVPixelBufferGetHeight(picture),
            )
        };
        let mut texture = ptr::null_mut();
        // SAFETY: the size and format are those of the plane, and the result is ours to release.
        unsafe {
            CVMetalTextureCache::create_texture_from_image(
                None,
                &self.cache,
                picture,
                None,
                format,
                width,
                height,
                plane,
                NonNull::from(&mut texture),
            );
            let texture = NonNull::new(texture).ok_or("a video frame cannot be drawn")?;
            Ok(CFRetained::from_raw(texture))
        }
    }
}

/// A frame that the graphics processor is still working on.
pub struct Drawing {
    commands: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    /// Core Video may reuse the memory of a video frame as soon as its texture is gone.
    textures: Vec<CFRetained<CVMetalTexture>>,
}

impl Drawing {
    /// Waits until the frame is complete.
    pub fn finish(self) -> Result<(), Reason> {
        self.commands.waitUntilCompleted();
        drop(self.textures);
        match self.commands.error() {
            Some(error) => Err(error.localizedDescription().to_string()),
            None => Ok(()),
        }
    }
}

struct Planes {
    luma: CFRetained<CVMetalTexture>,
    chroma: CFRetained<CVMetalTexture>,
    matrix: f32,
    turns: f32,
}

impl Planes {
    fn textures(&self) -> [Texture; 2] {
        [&self.luma, &self.chroma]
            .map(|plane| CVMetalTextureGetTexture(plane).expect("just created from a texture"))
    }
}

/// How far the corner that moves most gets from one place to another.
fn longest_way(from: [f32; 4], to: [f32; 4]) -> f32 {
    let corners = |[x, y, w, h]: [f32; 4]| [[x, y], [x + w, y + h], [x + w, y], [x, y + h]];
    let pairs = corners(from).into_iter().zip(corners(to));
    let ways = pairs.map(|(a, b)| (b[0] - a[0]).hypot(b[1] - a[1]));
    ways.fold(0.0, f32::max)
}

/// A rectangle that covers the whole canvas and shows a whole picture.
fn whole(canvas: [f32; 2]) -> Quad {
    Quad {
        area: [0.0, 0.0, canvas[0], canvas[1]],
        source: [0.0, 0.0, 1.0, 1.0],
        canvas,
        opacity: 1.0,
        ..Quad::default()
    }
}

/// Our wallpaper with this number.
fn waves(number: usize, canvas: [f32; 2]) -> Quad {
    let number = number % WAVES.len();
    let [color, second, third] = WAVES[number].map(|[r, g, b]| [r, g, b, 1.0]);
    Quad {
        color,
        second,
        third,
        kind: number as f32,
        ..whole(canvas)
    }
}

/// A picture to draw into, with room for `levels` smaller versions.
fn new_texture(
    device: &Device,
    (width, height): (usize, usize),
    levels: usize,
    storage: MTLStorageMode,
) -> Result<Texture, Reason> {
    // SAFETY: a size that is not zero.
    let settings = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            MTLPixelFormat::BGRA8Unorm,
            width,
            height,
            false,
        )
    };
    // SAFETY: no more levels than the size allows.
    unsafe { settings.setMipmapLevelCount(levels) };
    settings.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
    settings.setStorageMode(storage);
    let texture = device.newTextureWithDescriptor(&settings);
    texture.ok_or_else(|| "Metal is out of memory".into())
}

fn make_smaller_versions(commands: &ProtocolObject<dyn MTLCommandBuffer>, texture: &Texture) {
    if texture.mipmapLevelCount() > 1
        && let Some(encoder) = commands.blitCommandEncoder()
    {
        encoder.generateMipmapsForTexture(texture);
        encoder.endEncoding();
    }
}

/// Fills `target` with a single rectangle.
fn draw_into(
    commands: &ProtocolObject<dyn MTLCommandBuffer>,
    target: &ProtocolObject<dyn MTLTexture>,
    pipeline: &Pipeline,
    quad: &Quad,
    textures: &[&Texture],
) -> Result<(), Reason> {
    let encoder = commands
        .renderCommandEncoderWithDescriptor(&pass(target))
        .ok_or("Metal is out of memory")?;
    draw(&encoder, pipeline, quad, textures);
    encoder.endEncoding();
    Ok(())
}

/// Draws over all of `target`.
fn pass(target: &ProtocolObject<dyn MTLTexture>) -> Retained<MTLRenderPassDescriptor> {
    let pass = MTLRenderPassDescriptor::new();
    // SAFETY: the first attachment always exists.
    let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
    attachment.setTexture(Some(target));
    attachment.setLoadAction(MTLLoadAction::DontCare);
    attachment.setStoreAction(MTLStoreAction::Store);
    pass
}

fn picture_size(picture: &CVPixelBuffer) -> [f32; 2] {
    [
        CVPixelBufferGetWidth(picture) as f32,
        CVPixelBufferGetHeight(picture) as f32,
    ]
}

fn is_rec_601(picture: &CVPixelBuffer) -> bool {
    // SAFETY: both keys are constants, and a missing value is fine.
    unsafe {
        let matrix = picture.attachment(kCVImageBufferYCbCrMatrixKey, ptr::null_mut());
        let matrix = matrix.and_then(|matrix| matrix.downcast::<CFString>().ok());
        matrix.is_some_and(|matrix| *matrix == *kCVImageBufferYCbCrMatrix_ITU_R_601_4)
    }
}

fn texture_cache(device: &Device) -> Result<CFRetained<CVMetalTextureCache>, Reason> {
    let mut cache = ptr::null_mut();
    // SAFETY: the result is ours to release.
    unsafe {
        CVMetalTextureCache::create(None, None, device, None, NonNull::from(&mut cache));
        let cache = NonNull::new(cache).ok_or("Metal is out of memory")?;
        Ok(CFRetained::from_raw(cache))
    }
}

fn pipeline(
    device: &Device,
    library: &ProtocolObject<dyn MTLLibrary>,
    name: &str,
) -> Result<Pipeline, Reason> {
    let function = |name: &str| library.newFunctionWithName(&NSString::from_str(name));
    let settings = MTLRenderPipelineDescriptor::new();
    settings.setVertexFunction(function("corner_of").as_deref());
    settings.setFragmentFunction(function(name).as_deref());
    // SAFETY: the first attachment always exists.
    let target = unsafe { settings.colorAttachments().objectAtIndexedSubscript(0) };
    target.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
    target.setBlendingEnabled(true);
    target.setSourceRGBBlendFactor(MTLBlendFactor::One);
    target.setSourceAlphaBlendFactor(MTLBlendFactor::One);
    target.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
    target.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
    device
        .newRenderPipelineStateWithDescriptor_error(&settings)
        .map_err(|error| error.localizedDescription().to_string())
}

fn draw(encoder: &Encoder, pipeline: &Pipeline, quad: &Quad, textures: &[&Texture]) {
    let bytes = NonNull::from(quad).cast::<c_void>();
    let length = size_of::<Quad>();
    encoder.setRenderPipelineState(pipeline);
    // SAFETY: `Quad` is what the shader expects, and Metal copies it right away.
    unsafe {
        encoder.setVertexBytes_length_atIndex(bytes, length, 0);
        encoder.setFragmentBytes_length_atIndex(bytes, length, 0);
        for (i, texture) in textures.iter().enumerate() {
            encoder.setFragmentTexture_atIndex(Some(texture), i);
        }
        encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::TriangleStrip, 0, 4);
    }
}

/// Loads the pointer of the whole reel.
pub(crate) fn log(reel: &Reel) -> Result<Log, Reason> {
    Log::of(reel).map_err(|error| format!("the pointer log cannot be read: {error}"))
}

/// Gets everything ready to draw the clips of `reel`.
pub fn open(reel: &Reel, scene: Scene, size: (u32, u32)) -> Result<Renderer, Reason> {
    Renderer::new(scene, log(reel)?, reel.length(), size)
}
