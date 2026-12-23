//! The panels of the editor: what can be set, and the controls for it.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use block2::RcBlock;
use editor::samples::{Samples, included_folder};
use editor::scene::*;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, Message, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use crate::home::label;
use crate::lang::{later, t};
use crate::library;
use crate::settings::MOTIONS;
use crate::studio::{Selection, Studio};
use crate::theme::{grey, white};
use crate::tracks::speed_name;
use crate::widgets::*;

pub const WIDTH: f64 = 272.0;
const MARGIN: f64 = 16.0;
const INNER: f64 = WIDTH - 2.0 * MARGIN;
const TILE: NSSize = NSSize::new(43.0, 32.0);

const MARKS: [Color; 6] = [
    [0.23, 0.51, 0.96],
    [0.99, 0.83, 0.20],
    [0.96, 0.30, 0.30],
    [0.20, 0.80, 0.45],
    [0.70, 0.40, 0.98],
    [1.0, 1.0, 1.0],
];

const LOOKS: [(CaptionStyle, &str); 25] = [
    (CaptionStyle::Classic, later("Classic")),
    (CaptionStyle::Karaoke, later("Karaoke")),
    (CaptionStyle::Marker, later("Marker")),
    (CaptionStyle::Loud, later("Loud")),
    (CaptionStyle::Reveal, later("Reveal")),
    (CaptionStyle::Typewriter, later("Typewriter")),
    (CaptionStyle::Neon, later("Neon")),
    (CaptionStyle::Paper, later("Paper")),
    (CaptionStyle::Minimal, later("Minimal")),
    (CaptionStyle::Cinema, later("Cinema")),
    (CaptionStyle::Headline, later("Headline")),
    (CaptionStyle::Shout, later("Shout")),
    (CaptionStyle::Poster, later("Poster")),
    (CaptionStyle::Big, later("Big")),
    (CaptionStyle::Bubble, later("Bubble")),
    (CaptionStyle::Ribbon, later("Ribbon")),
    (CaptionStyle::Duo, later("Duo")),
    (CaptionStyle::Spark, later("Spark")),
    (CaptionStyle::Comic, later("Comic")),
    (CaptionStyle::Handwritten, later("Handwritten")),
    (CaptionStyle::Chalk, later("Chalk")),
    (CaptionStyle::Retro, later("Retro")),
    (CaptionStyle::Elegant, later("Elegant")),
    (CaptionStyle::Terminal, later("Terminal")),
    (CaptionStyle::Quiet, later("Quiet")),
];
const ENTRANCES: [(Entrance, &str); 6] = [
    (Entrance::None, later("None")),
    (Entrance::Fade, later("Fade")),
    (Entrance::Rise, later("Rise")),
    (Entrance::Drop, later("Drop")),
    (Entrance::Slide, later("Slide")),
    (Entrance::Pop, later("Pop")),
];
const BUTTONS: [(Button, &str); 3] = [
    (Button::Left, later("Left button")),
    (Button::Right, later("Right button")),
    (Button::Other, later("Wheel")),
];
const SPEEDS: [f64; 8] = [0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 8.0, 16.0];

/// A number or a switch, by the tag of its control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Padding,
    Blur,
    Shadow,
    Radius,
    ZoomBlur,
    ShowPointer,
    PointerSize,
    Smoothing,
    Sway,
    PointerBlur,
    /// The clicks of a button look like those of the left one.
    LikeLeft(Button),
    Press(Button),
    ClickSize(Button),
    ClickOpacity(Button),
    ClickSeconds(Button),
    Returns,
    AlwaysArrow,
    HideIdle,
    KeepSize,
    Halo,
    ShowFacecam,
    FacecamSize,
    Roundness,
    Softness,
    FacecamMargin,
    FacecamShadow,
    Mirror,
    Shrink,
    Closer,
    /// Which part of the camera picture is shown.
    Across,
    Down,
    ShowCaptions,
    CaptionSize,
    CaptionPlace,
    CaptionWidth,
    Level,
    FollowPointer,
    /// Where a zoom looks at if it does not follow.
    ZoomAcross,
    ZoomDown,
    /// Of a clip, in doublings.
    Speed,
    ClipVolume,
    /// Of the two sounds of a clip.
    Microphone,
    System,
    SoundVolume,
    NoteSize,
    ArrowWidth,
    PictureSize,
    PictureOpacity,
    PictureRoundness,
    MaskStrength,
    MaskRoundness,
}

/// Something in the look that a number or a switch changes.
enum Place<'a> {
    Number(&'a mut f32),
    Precise(&'a mut f64),
    Switch(&'a mut bool),
}

impl Value {
    fn place(self, scene: &mut Scene, selection: Selection) -> Option<Place<'_>> {
        use Place::{Number, Precise, Switch};
        let (pointer, facecam) = (&mut scene.pointer, &mut scene.facecam);
        let captions = &mut scene.caption_look;
        Some(match self {
            Self::Padding => Number(&mut scene.padding),
            Self::Blur => Number(&mut scene.blur),
            Self::Shadow => Number(&mut scene.shadow),
            Self::Radius => Number(&mut scene.corner_radius),
            Self::ShowPointer => Switch(&mut pointer.is_shown),
            Self::PointerSize => Number(&mut pointer.size),
            Self::Smoothing => Number(&mut pointer.smoothing),
            Self::Sway => Number(&mut pointer.sway),
            Self::ZoomBlur => Number(&mut scene.motion_blur),
            Self::PointerBlur => Number(&mut pointer.motion_blur),
            Self::Press(Button::Left) => Number(&mut pointer.press),
            Self::ClickSize(Button::Left) => Number(&mut pointer.click_size),
            Self::ClickOpacity(Button::Left) => Number(&mut pointer.click_opacity),
            Self::ClickSeconds(Button::Left) => Number(&mut pointer.click_seconds),
            Self::Press(button) => Number(&mut own_click(pointer, button)?.press),
            Self::ClickSize(button) => Number(&mut own_click(pointer, button)?.size),
            Self::ClickOpacity(button) => Number(&mut own_click(pointer, button)?.opacity),
            Self::ClickSeconds(button) => Number(&mut own_click(pointer, button)?.seconds),
            Self::Returns => Switch(&mut pointer.returns),
            Self::AlwaysArrow => Switch(&mut pointer.is_always_arrow),
            Self::HideIdle => Switch(&mut pointer.hides_when_idle),
            Self::KeepSize => Switch(&mut pointer.keeps_size),
            Self::Halo => Switch(&mut pointer.has_halo),
            Self::ShowFacecam => Switch(&mut facecam.is_shown),
            Self::FacecamSize => Number(&mut facecam.size),
            Self::Roundness => Number(&mut facecam.roundness),
            Self::Softness => Number(&mut facecam.softness),
            Self::FacecamMargin => Number(&mut facecam.margin),
            Self::FacecamShadow => Number(&mut facecam.shadow),
            Self::Mirror => Switch(&mut facecam.is_mirrored),
            Self::Shrink => Switch(&mut facecam.shrinks_with_zoom),
            Self::Closer => Number(&mut facecam.closer),
            Self::Across => Number(&mut facecam.focus[0]),
            Self::Down => Number(&mut facecam.focus[1]),
            Self::ShowCaptions => Switch(&mut captions.are_shown),
            Self::CaptionSize => Number(&mut captions.size),
            Self::CaptionPlace => Number(&mut captions.place),
            Self::CaptionWidth => Number(&mut captions.width),
            Self::Level => match selection {
                Selection::Zoom(i) => Number(&mut scene.zooms.get_mut(i)?.level),
                _ => return None,
            },
            Self::ZoomAcross | Self::ZoomDown => match selection {
                Selection::Zoom(i) => match &mut scene.zooms.get_mut(i)?.focus {
                    Focus::Point([x, _]) if self == Self::ZoomAcross => Number(x),
                    Focus::Point([_, y]) => Number(y),
                    Focus::Pointer => return None,
                },
                _ => return None,
            },
            Self::ClipVolume | Self::Microphone | Self::System => match selection {
                Selection::Part(i) => {
                    let part = scene.parts.get_mut(i)?;
                    Precise(match self {
                        Self::Microphone => &mut part.microphone,
                        Self::System => &mut part.system,
                        _ => &mut part.volume,
                    })
                }
                _ => return None,
            },
            Self::SoundVolume => match selection {
                Selection::Sound(i) => Precise(&mut scene.sounds.get_mut(i)?.volume),
                _ => return None,
            },
            Self::NoteSize => match selection {
                Selection::Note(i) => Number(&mut scene.notes.get_mut(i)?.size),
                _ => return None,
            },
            Self::ArrowWidth => match shape_of(&mut scene.marks, selection)? {
                Shape::Arrow { width, .. } => Number(width),
                _ => return None,
            },
            Self::PictureSize => match shape_of(&mut scene.marks, selection)? {
                Shape::Picture { size, .. } => Number(size),
                _ => return None,
            },
            Self::PictureOpacity => match shape_of(&mut scene.marks, selection)? {
                Shape::Picture { opacity, .. } => Number(opacity),
                _ => return None,
            },
            Self::PictureRoundness => match shape_of(&mut scene.marks, selection)? {
                Shape::Picture { roundness, .. } => Number(roundness),
                _ => return None,
            },
            Self::MaskStrength => match shape_of(&mut scene.marks, selection)? {
                Shape::Mask { strength, .. } => Number(strength),
                _ => return None,
            },
            Self::MaskRoundness => match shape_of(&mut scene.marks, selection)? {
                Shape::Mask { roundness, .. } => Number(roundness),
                _ => return None,
            },
            // Changed by `write`, because they are not plain numbers.
            Self::FollowPointer | Self::Speed | Self::LikeLeft(_) => return None,
        })
    }

    pub fn read(self, scene: &Scene, selection: Selection) -> f64 {
        match (self, selection) {
            (Self::FollowPointer, Selection::Zoom(i)) => {
                let zoom = scene.zooms.get(i);
                return zoom.is_none_or(|zoom| zoom.focus == Focus::Pointer).into();
            }
            (Self::Speed, Selection::Part(i)) => {
                return scene.parts.get(i).map_or(0.0, |part| part.speed.log2());
            }
            // Without any clips, there is one that plays as it was recorded.
            (Self::ClipVolume | Self::Microphone | Self::System, _) if scene.parts.is_empty() => {
                return 1.0;
            }
            (Self::LikeLeft(button), _) => {
                let own = own_click(&mut scene.pointer.clone(), button).is_some();
                return (!own).into();
            }
            _ => {}
        }
        match self.place(&mut scene.clone(), selection) {
            Some(Place::Number(number)) => (*number).into(),
            Some(Place::Precise(number)) => *number,
            Some(Place::Switch(is_on)) => (*is_on).into(),
            None => 0.0,
        }
    }

    /// The clips of `scene` have to be listed, even if there is only one.
    pub fn write(self, scene: &mut Scene, selection: Selection, value: f64) {
        match (self, selection) {
            (Self::FollowPointer, Selection::Zoom(i)) => {
                if let Some(zoom) = scene.zooms.get_mut(i) {
                    zoom.focus = if value != 0.0 {
                        Focus::Pointer
                    } else {
                        Focus::Point([0.5, 0.5])
                    };
                }
                return;
            }
            (Self::Speed, Selection::Part(i)) => {
                if let Some(part) = scene.parts.get_mut(i) {
                    // Steps of 0.05, which can be read.
                    part.speed = (value.exp2() * 20.0).round() / 20.0;
                }
                return;
            }
            (Self::LikeLeft(button), _) => {
                // Its own look starts as that of the left button.
                let own = (value == 0.0).then(|| scene.pointer.click_of(Button::Left));
                match button {
                    Button::Left => {}
                    Button::Right => scene.pointer.right = own,
                    Button::Other => scene.pointer.other = own,
                }
                return;
            }
            _ => {}
        }
        match self.place(scene, selection) {
            Some(Place::Number(number)) => *number = value as f32,
            Some(Place::Precise(number)) => *number = value,
            Some(Place::Switch(is_on)) => *is_on = value != 0.0,
            None => {}
        }
    }
}

/// One of several things to choose, by the tag of its button.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Background(Background),
    Pace(Pace),
    Style(PointerStyle),
    Click(Button, ClickEffect),
    ClickColor(Button, Color),
    /// Roundness and ratio of the camera.
    Shape(f32, f32),
    Place(Point),
    Caption(CaptionStyle),
    CaptionColor(Color),
    CaptionEntrance(Entrance),
    /// Of a text.
    NoteStyle(CaptionStyle),
    NoteColor(Color),
    NoteEntrance(Entrance),
    NoteAlign(Align),
    /// These three can be on together.
    Bold,
    Italic,
    Underlined,
    /// Of an arrow or a mask.
    MarkColor(Color),
    Cover(Cover),
    /// Of a clip.
    Speed(f64),
}

/// The look of the clicks of a button that has its own one.
fn own_click(pointer: &mut Pointer, button: Button) -> Option<&mut ClickLook> {
    match button {
        Button::Left => None,
        Button::Right => pointer.right.as_mut(),
        Button::Other => pointer.other.as_mut(),
    }
}

fn shape_of(marks: &mut [Mark], selection: Selection) -> Option<&mut Shape> {
    match selection {
        Selection::Mark(i) => marks.get_mut(i).map(|mark| &mut mark.shape),
        _ => None,
    }
}

/// How the selected mask hides something, and whether it follows it.
fn cover_of(scene: &Scene, selection: Selection) -> Option<(Cover, bool)> {
    match selection {
        Selection::Mark(i) => match &scene.marks.get(i)?.shape {
            Shape::Mask { cover, track, .. } => Some((*cover, !track.is_empty())),
            _ => None,
        },
        _ => None,
    }
}

fn note_of(scene: &Scene, selection: Selection) -> Option<&Note> {
    match selection {
        Selection::Note(i) => scene.notes.get(i),
        _ => None,
    }
}

impl Choice {
    pub fn is_chosen(&self, scene: &Scene, selection: Selection) -> bool {
        match self {
            Self::Background(background) => scene.background == *background,
            Self::Pace(pace) => scene.pace == *pace,
            Self::Style(style) => scene.pointer.style == *style,
            Self::Click(button, click) => scene.pointer.click_of(*button).effect == *click,
            Self::ClickColor(button, color) => scene.pointer.click_of(*button).color == *color,
            Self::Shape(roundness, ratio) => {
                let facecam = &scene.facecam;
                facecam.ratio == *ratio && facecam.roundness == *roundness
            }
            Self::Place(place) => scene.facecam.place == *place,
            Self::Caption(style) => scene.caption_look.style == *style,
            Self::CaptionColor(color) => scene.caption_look.color == *color,
            Self::CaptionEntrance(entrance) => scene.caption_look.entrance == *entrance,
            Self::NoteStyle(_)
            | Self::NoteColor(_)
            | Self::NoteEntrance(_)
            | Self::NoteAlign(_)
            | Self::Bold
            | Self::Italic
            | Self::Underlined => {
                note_of(scene, selection).is_some_and(|note| self.is_chosen_in(note))
            }
            Self::MarkColor(color) => match selection {
                Selection::Mark(i) => match scene.marks.get(i).map(|mark| &mark.shape) {
                    Some(Shape::Arrow { color: own, .. } | Shape::Mask { color: own, .. }) => {
                        own == color
                    }
                    _ => false,
                },
                _ => false,
            },
            Self::Cover(cover) => cover_of(scene, selection).is_some_and(|(own, _)| own == *cover),
            Self::Speed(speed) => match selection {
                Selection::Part(i) => scene.parts.get(i).map_or(1.0, |part| part.speed) == *speed,
                _ => false,
            },
        }
    }

    fn is_chosen_in(&self, note: &Note) -> bool {
        match self {
            Self::NoteStyle(style) => note.style == *style,
            Self::NoteColor(color) => note.color == *color,
            Self::NoteEntrance(entrance) => note.entrance == *entrance,
            Self::NoteAlign(align) => note.align == *align,
            Self::Bold => note.bold,
            Self::Italic => note.italic,
            Self::Underlined => note.underlined,
            _ => false,
        }
    }

    /// The clips of `scene` have to be listed, even if there is only one.
    pub fn apply(self, scene: &mut Scene, selection: Selection) {
        match self {
            Self::Background(background) => scene.background = background,
            Self::Pace(pace) => scene.pace = pace,
            Self::Style(style) => scene.pointer.style = style,
            Self::Click(button, click) => match own_click(&mut scene.pointer, button) {
                Some(own) => own.effect = click,
                None => scene.pointer.click = click,
            },
            Self::ClickColor(button, color) => match own_click(&mut scene.pointer, button) {
                Some(own) => own.color = color,
                None => scene.pointer.click_color = color,
            },
            Self::Shape(roundness, ratio) => {
                scene.facecam.roundness = roundness;
                scene.facecam.ratio = ratio;
            }
            Self::Place(place) => scene.facecam.place = place,
            Self::Caption(style) => scene.caption_look.style = style,
            Self::CaptionColor(color) => scene.caption_look.color = color,
            Self::CaptionEntrance(entrance) => scene.caption_look.entrance = entrance,
            Self::NoteStyle(_)
            | Self::NoteColor(_)
            | Self::NoteEntrance(_)
            | Self::NoteAlign(_)
            | Self::Bold
            | Self::Italic
            | Self::Underlined => {
                if let Selection::Note(i) = selection {
                    let note = &mut scene.notes[i];
                    match self {
                        Self::NoteStyle(style) => note.style = style,
                        Self::NoteColor(color) => note.color = color,
                        Self::NoteEntrance(entrance) => note.entrance = entrance,
                        Self::NoteAlign(align) => note.align = align,
                        Self::Bold => note.bold = !note.bold,
                        Self::Italic => note.italic = !note.italic,
                        _ => note.underlined = !note.underlined,
                    }
                }
            }
            Self::MarkColor(color) => {
                if let Some(Shape::Arrow { color: own, .. } | Shape::Mask { color: own, .. }) =
                    shape_of(&mut scene.marks, selection)
                {
                    *own = color;
                }
            }
            Self::Cover(cover) => {
                if let Some(Shape::Mask { cover: own, .. }) = shape_of(&mut scene.marks, selection)
                {
                    *own = cover;
                }
            }
            Self::Speed(speed) => {
                if let Selection::Part(i) = selection {
                    scene.parts[i].speed = speed;
                }
            }
        }
    }
}

/// The color wells, by their tag. The first three are for the clicks of each button.
pub const CLICK_WELLS: [Button; 3] = [Button::Left, Button::Right, Button::Other];
pub const CAPTION_WELL: isize = 3;
pub const NOTE_WELL: isize = 4;
pub const MARK_WELL: isize = 5;
/// Whose font a button is for, by its tag.
pub const CAPTION_FONT: isize = 0;
pub const NOTE_FONT: isize = 1;

pub const TABS: [(&str, &str); 4] = [
    ("photo", later("Scene")),
    ("cursorarrow", later("Pointer")),
    ("video", later("Camera")),
    ("captions.bubble", later("Captions")),
];
const POINTER_PAGE: usize = 1;
pub const CAPTION_PAGE: usize = 3;
/// Shown instead of a tab while something in the timeline is selected.
pub const ZOOM_PAGE: usize = TABS.len();
pub const CLIP_PAGE: usize = ZOOM_PAGE + 1;
pub const SOUND_PAGE: usize = ZOOM_PAGE + 2;
pub const NOTE_PAGE: usize = ZOOM_PAGE + 3;
pub const ARROW_PAGE: usize = ZOOM_PAGE + 4;
pub const PICTURE_PAGE: usize = ZOOM_PAGE + 5;
pub const MASK_PAGE: usize = ZOOM_PAGE + 6;

pub struct Panels {
    /// One for each tab, and the one for a zoom.
    pub pages: Vec<Retained<NSScrollView>>,
    pub values: Vec<(Value, Retained<NSControl>)>,
    pub choices: RefCell<Vec<(Choice, Retained<NSButton>)>>,
    /// The pages that have their samples.
    drawn: RefCell<Vec<usize>>,
    pictures: Retained<NSStackView>,
    pub make_captions: Retained<NSButton>,
    /// The text of the caption on screen, to correct it.
    pub caption: Retained<NSTextField>,
    pub captions_only: Vec<Retained<NSView>>,
    /// The words of the selected text.
    pub note: Retained<NSTextField>,
    /// What only one kind of mask needs.
    mask_strength: Retained<NSView>,
    mask_color: Retained<NSView>,
    /// Lets a mask that follows something stay again.
    stay: Retained<NSButton>,
    /// The button of the mouse whose clicks are shown.
    button: Cell<usize>,
    buttons: Vec<Retained<NSButton>>,
    clicks: Vec<Clicks>,
    fonts: [Retained<NSButton>; 2],
    pub language: Retained<NSButton>,
    /// What only a zoom that stays in one place needs.
    zoom_place: Vec<Retained<NSView>>,
    /// The volumes of the two sounds of a clip.
    two_sounds: Vec<Retained<NSView>>,
    camera_only: Vec<Retained<NSView>>,
    no_camera: Vec<Retained<NSView>>,
    /// Brings back what the camera recorded.
    original: Retained<NSButton>,
    mtm: MainThreadMarker,
}

/// The controls for the clicks of one button.
struct Clicks {
    button: Button,
    /// Whether it is like the left one. That itself has no such switch.
    like: Option<Retained<NSView>>,
    look: Retained<NSView>,
}

/// What the video has, besides its look.
#[derive(Clone, Copy)]
pub struct Contents {
    pub has_facecam: bool,
    /// The selected clip has two sounds that were recorded separately.
    pub has_two_sounds: bool,
}

struct Builder<'a> {
    target: &'a AnyObject,
    mtm: MainThreadMarker,
    values: Vec<(Value, Retained<NSControl>)>,
    choices: Vec<(Choice, Retained<NSButton>)>,
}

fn view(stack: Retained<NSStackView>) -> Retained<NSView> {
    Retained::into_super(stack)
}

impl Builder<'_> {
    fn add(&mut self, value: Value, control: Retained<NSControl>) {
        // SAFETY: the target implements the action, and nothing uses it once it is gone.
        unsafe {
            control.setTarget(Some(self.target));
            control.setAction(Some(sel!(changeValue:)));
        }
        control.setTag(self.values.len() as isize);
        self.values.push((value, control));
    }

    fn slider(&mut self, value: Value, name: &str, range: (f64, f64)) -> Retained<NSView> {
        let slider = slider(name, range, INNER, self.mtm);
        let row = named(name, &slider, self.mtm);
        self.add(value, Retained::into_super(slider));
        view(row)
    }

    fn switch(&mut self, value: Value, name: &str) -> Retained<NSView> {
        let (row, switch) = switch_row(name, INNER, self.mtm);
        self.add(value, Retained::into_super(switch));
        view(row)
    }

    fn picture(&mut self, choice: Choice, name: &str, size: NSSize) -> Retained<NSButton> {
        let button = picture_button(name, size, self.target, sel!(choose:), self.mtm);
        self.keep(choice, &button);
        button
    }

    fn text(&mut self, choice: Choice, name: &str, size: NSSize) -> Retained<NSButton> {
        let button = text_button(name, size, self.target, sel!(choose:), self.mtm);
        self.keep(choice, &button);
        button
    }

    fn keep(&mut self, choice: Choice, button: &Retained<NSButton>) {
        button.setTag(self.choices.len() as isize);
        self.choices.push((choice, button.clone()));
    }

    /// Colors to choose from, and one for any other color.
    fn marks(&mut self, choice: fn(Color) -> Choice, well: isize) -> Retained<NSStackView> {
        let size = NSSize::new(28.0, 28.0);
        let mut views: Vec<Retained<NSView>> = Vec::new();
        for color in MARKS {
            let button = self.picture(choice(color), t("Color"), size);
            button.setImage(Some(&swatch(color, size)));
            views.push(Retained::into_super(Retained::into_super(button)));
        }
        views.push(Retained::into_super(Retained::into_super(self.well(well))));
        let views: Vec<&NSView> = views.iter().map(|view| &**view).collect();
        stack(&views, true, 6.0, self.mtm)
    }

    /// What the clicks of a button look like.
    fn clicks(&mut self, button: Button, well: isize, size: NSSize) -> Retained<NSView> {
        let effects = [
            (ClickEffect::None, later("None")),
            (ClickEffect::Ripple, later("Ripple")),
            (ClickEffect::Pulse, later("Pulse")),
            (ClickEffect::Burst, later("Burst")),
            (ClickEffect::Echo, later("Echo")),
            (ClickEffect::Glow, later("Glow")),
        ];
        let effects =
            effects.map(|(effect, name)| self.text(Choice::Click(button, effect), t(name), size));
        let color: fn(Color) -> Choice = match button {
            Button::Left => |color| Choice::ClickColor(Button::Left, color),
            Button::Right => |color| Choice::ClickColor(Button::Right, color),
            Button::Other => |color| Choice::ClickColor(Button::Other, color),
        };
        let rows = [
            view(grid(&effects, 3, 6.0, self.mtm)),
            view(self.marks(color, well)),
            self.slider(Value::ClickSize(button), t("Click size"), (0.4, 2.5)),
            self.slider(Value::ClickOpacity(button), t("Opacity"), (0.05, 1.0)),
            self.slider(Value::ClickSeconds(button), t("Duration"), (0.2, 1.5)),
            self.slider(Value::Press(button), t("Press down on clicks"), (0.0, 1.0)),
        ];
        let rows: Vec<&NSView> = rows.iter().map(|row| &**row).collect();
        view(stack(&rows, false, 18.0, self.mtm))
    }

    fn well(&self, tag: isize) -> Retained<NSColorWell> {
        let well = NSColorWell::initWithFrame(NSColorWell::alloc(self.mtm), NSRect::ZERO);
        well.setTag(tag);
        well.setToolTip(Some(&NSString::from_str(t("Any other color"))));
        well.widthAnchor()
            .constraintEqualToConstant(30.0)
            .setActive(true);
        well.heightAnchor()
            .constraintEqualToConstant(28.0)
            .setActive(true);
        // SAFETY: the target implements the action, and nothing uses it once it is gone.
        unsafe {
            well.setTarget(Some(self.target));
            well.setAction(Some(sel!(pickColor:)));
        }
        well
    }

    /// A page with a title and its rows.
    fn page(&self, name: &str, rows: &[Retained<NSView>]) -> Retained<NSScrollView> {
        let title = label(name, 15.0, true, 1.0, self.mtm);
        let mut views: Vec<&NSView> = vec![&title];
        views.extend(rows.iter().map(|row| -> &NSView { row }));
        let list = stack(&views, false, 18.0, self.mtm);
        scrolling(&list, MARGIN, self.mtm)
    }
}

fn plain(button: &NSButton) -> Retained<NSView> {
    Retained::into_super(Retained::into_super(button.retain()))
}

impl Panels {
    /// `target` gets the actions of all controls.
    pub fn new(target: &AnyObject, mtm: MainThreadMarker) -> Self {
        let mut b = Builder {
            target,
            mtm,
            values: Vec::new(),
            choices: Vec::new(),
        };
        let half = NSSize::new((INNER - 6.0) / 2.0, 30.0);
        let quarter = NSSize::new((INNER - 18.0) / 4.0, 28.0);
        let third = NSSize::new((INNER - 12.0) / 3.0, 28.0);
        let action = |name: &str, action: Sel| {
            text_button(name, NSSize::new(INNER, 30.0), target, action, mtm)
        };

        // Scene. The pictures come later, because making them takes a moment.
        let pictures = stack(&[], false, 6.0, mtm);
        let scene = [
            view(pictures.clone()),
            b.slider(Value::Padding, t("Padding"), (0.0, 0.3)),
            b.slider(Value::Blur, t("Background blur"), (0.0, 1.0)),
            b.slider(Value::Shadow, t("Shadow"), (0.0, 1.0)),
            b.slider(Value::Radius, t("Corner radius"), (0.0, 0.12)),
            {
                let paces = MOTIONS
                    .each_ref()
                    .map(|motion| b.text(Choice::Pace(motion.pace), t(motion.name), third));
                view(named(t("How zooms move"), &grid(&paces, 3, 6.0, mtm), mtm))
            },
            b.slider(Value::ZoomBlur, t("Motion blur of zooms"), (0.0, 1.0)),
        ];
        let scene = b.page(t("Scene"), &scene);

        // Pointer.
        let styles = [
            (PointerStyle::System, later("macOS")),
            (PointerStyle::Bold, later("Bold")),
            (PointerStyle::Inverted, later("Inverted")),
            (PointerStyle::Rounded, later("Rounded")),
            (PointerStyle::Colored, later("Colored")),
            (PointerStyle::Light, later("White")),
            (PointerStyle::Classic, later("Classic")),
            (PointerStyle::Pixel, later("Pixel")),
            (PointerStyle::Touch, later("Touch")),
            (PointerStyle::Dot, later("Dot")),
            (PointerStyle::Ring, later("Ring")),
            (PointerStyle::Target, later("Crosshair")),
        ];
        let size = NSSize::new(quarter.width, 43.0);
        let styles = styles.map(|(style, name)| b.picture(Choice::Style(style), t(name), size));
        let buttons: Vec<_> = BUTTONS
            .iter()
            .enumerate()
            .map(|(i, (_, name))| {
                let button = text_button(t(name), third, target, sel!(chooseButton:), mtm);
                button.setTag(i as isize);
                button
            })
            .collect();
        let clicks: Vec<_> = CLICK_WELLS
            .into_iter()
            .enumerate()
            .map(|(well, button)| {
                let like = (button != Button::Left)
                    .then(|| b.switch(Value::LikeLeft(button), t("Like the left button")));
                let look = b.clicks(button, well as isize, third);
                Clicks { button, like, look }
            })
            .collect();
        let mut pointer = vec![
            b.switch(Value::ShowPointer, t("Show the pointer")),
            view(named(t("Style"), &grid(&styles, 4, 6.0, mtm), mtm)),
            b.slider(Value::PointerSize, t("Size"), (0.5, 6.0)),
            b.slider(Value::Smoothing, t("Smoothing"), (0.0, 1.0)),
            b.slider(Value::Sway, t("Sway"), (0.0, 1.0)),
            b.slider(Value::PointerBlur, t("Motion blur"), (0.0, 1.0)),
            view(named(t("Clicks"), &grid(&buttons, 3, 6.0, mtm), mtm)),
        ];
        for own in &clicks {
            pointer.extend(own.like.clone());
            pointer.push(own.look.clone());
        }
        pointer.extend([
            b.switch(Value::HideIdle, t("Hide when it stands still")),
            b.switch(Value::KeepSize, t("Same size while zoomed in")),
            b.switch(Value::AlwaysArrow, t("Always an arrow")),
            b.switch(Value::Halo, t("Light around the pointer")),
            b.switch(Value::Returns, t("Back to the start at the end")),
        ]);
        let pointer = b.page(t("Pointer"), &pointer);

        // Camera.
        let shapes = [
            (later("Circle"), 1.0, 1.0),
            (later("Square"), 0.25, 1.0),
            (later("Wide"), 0.18, 0.5625),
            (later("Tall"), 0.18, 1.4),
        ];
        let shapes = shapes
            .map(|(name, round, ratio)| b.text(Choice::Shape(round, ratio), t(name), quarter));
        let place_size = NSSize::new(third.width, 32.0);
        let mut places = Vec::new();
        const PLACES: [[&str; 3]; 3] = [
            [later("Top left"), later("Top center"), later("Top right")],
            [later("Middle left"), later("Middle"), later("Middle right")],
            [
                later("Bottom left"),
                later("Bottom center"),
                later("Bottom right"),
            ],
        ];
        for (y, row) in PLACES.iter().enumerate() {
            for (x, name) in row.iter().enumerate() {
                let place = [x as f32 / 2.0, y as f32 / 2.0];
                let button = b.picture(Choice::Place(place), t(name), place_size);
                button.setImage(Some(&small_symbol("circle.fill")));
                button.setImageScaling(NSImageScaling::ScaleNone);
                button.setContentTintColor(Some(&grey(0.5)));
                places.push(button);
            }
        }
        let original = action(t("Back to the Recorded Camera"), sel!(removeCameraVideo:));
        let camera_only = vec![
            b.switch(Value::ShowFacecam, t("Show the camera")),
            view(named(t("Shape"), &grid(&shapes, 4, 6.0, mtm), mtm)),
            view(named(t("Place"), &grid(&places, 3, 6.0, mtm), mtm)),
            b.slider(Value::FacecamSize, t("Size"), (0.1, 0.8)),
            b.slider(Value::Roundness, t("Roundness"), (0.0, 1.0)),
            b.slider(Value::Softness, t("Soft edge"), (0.0, 1.0)),
            b.slider(Value::Closer, t("Closer"), (1.0, 4.0)),
            b.slider(Value::Across, t("Left or right"), (0.0, 1.0)),
            b.slider(Value::Down, t("Up or down"), (0.0, 1.0)),
            b.slider(
                Value::FacecamMargin,
                t("Distance from the edge"),
                (0.0, 0.15),
            ),
            b.slider(Value::FacecamShadow, t("Shadow"), (0.0, 1.0)),
            b.switch(Value::Mirror, t("Mirror")),
            b.switch(Value::Shrink, t("Smaller while zoomed in")),
            plain(&action(t("Use Another Video…"), sel!(chooseCameraVideo:))),
        ];
        let no_camera = {
            let text = t(
                "This recording has no camera. Turn on the camera in the control bar before you record, or use another video here.",
            );
            let text = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
            text.setTextColor(Some(&grey(0.6)));
            text.setPreferredMaxLayoutWidth(INNER);
            let choose = action(t("Choose a Video…"), sel!(chooseCameraVideo:));
            vec![
                Retained::into_super(Retained::into_super(text)),
                plain(&choose),
            ]
        };
        let mut camera = no_camera.clone();
        camera.extend(camera_only.iter().cloned());
        camera.push(plain(&original));
        let camera = b.page(t("Camera"), &camera);

        // Captions.
        let size = NSSize::new(half.width, 40.0);
        let looks = LOOKS.map(|(style, name)| b.picture(Choice::Caption(style), t(name), size));
        let make = text_button(
            t("Make Captions"),
            NSSize::new(INNER, 34.0),
            target,
            sel!(makeCaptions:),
            mtm,
        );
        crate::home::color_view(&make, &crate::home::accent(), 8.0);
        make.setContentTintColor(Some(&white()));
        let hint = hint_text(
            t("macOS turns speech into text on this Mac. Nothing is uploaded."),
            mtm,
        );
        let caption = NSTextField::initWithFrame(NSTextField::alloc(mtm), NSRect::ZERO);
        caption.setPlaceholderString(Some(&NSString::from_str(t("No caption at this moment"))));
        caption
            .widthAnchor()
            .constraintEqualToConstant(INNER)
            .setActive(true);
        // SAFETY: the target implements the action, and nothing uses it once it is gone.
        unsafe {
            caption.setTarget(Some(target));
            caption.setAction(Some(sel!(changeCaption:)));
        }
        let remove = text_button(
            t("Remove This Caption"),
            half,
            target,
            sel!(removeCaption:),
            mtm,
        );
        let save = text_button(t("Save as SRT…"), half, target, sel!(saveCaptions:), mtm);
        let captions_only = [
            b.switch(Value::ShowCaptions, t("Show captions")),
            view(named(t("Caption on screen"), &caption, mtm)),
            view(stack(&[&remove, &save], true, 6.0, mtm)),
            hint_text(
                t("Drag a caption in the timeline to change when it is shown."),
                mtm,
            ),
        ];
        let language = action("", sel!(showLanguages:));
        let font_button = |tag| {
            let button = action("", sel!(showFonts:));
            button.setTag(tag);
            button
        };
        let fonts = [font_button(CAPTION_FONT), font_button(NOTE_FONT)];
        let entrances = ENTRANCES
            .map(|(entrance, name)| b.text(Choice::CaptionEntrance(entrance), t(name), third));
        let look = [
            view(named(t("Style"), &grid(&looks, 2, 6.0, mtm), mtm)),
            view(named(
                t("Color of the spoken word"),
                &b.marks(Choice::CaptionColor, CAPTION_WELL),
                mtm,
            )),
            view(named(t("Font"), &fonts[0], mtm)),
            view(named(t("Appearing"), &grid(&entrances, 3, 6.0, mtm), mtm)),
            b.slider(Value::CaptionSize, t("Size"), (0.5, 2.5)),
            b.slider(Value::CaptionPlace, t("Height"), (0.0, 1.0)),
            b.slider(Value::CaptionWidth, t("Longest line"), (0.3, 0.95)),
        ];
        let mut rows: Vec<Retained<NSView>> = vec![
            view(named(t("Spoken language"), &language, mtm)),
            plain(&make),
            hint,
        ];
        rows.extend(captions_only.iter().chain(&look).cloned());
        let captions = b.page(t("Captions"), &rows);

        let zoom_place = vec![
            b.slider(Value::ZoomAcross, t("Left or right"), (0.0, 1.0)),
            b.slider(Value::ZoomDown, t("Up or down"), (0.0, 1.0)),
        ];
        let zoom = [
            b.slider(Value::Level, t("How close"), (1.1, 5.0)),
            b.switch(Value::FollowPointer, t("Follow the pointer")),
            zoom_place[0].clone(),
            zoom_place[1].clone(),
            plain(&action(t("Remove Zoom"), sel!(removeSelected:))),
        ];
        let zoom = b.page(t("Zoom"), &zoom);

        // A clip.
        let speeds = SPEEDS.map(|speed| b.text(Choice::Speed(speed), &speed_name(speed), quarter));
        let action = |name: &str, selector: Sel| plain(&action(name, selector));
        let speed = slider(t("Speed"), (-2.0, 4.0), INNER, mtm);
        // Every change prepares the video again, so only the last one of a drag counts.
        speed.setContinuous(false);
        let speed_row = view(named(t("Speed"), &grid(&speeds, 4, 6.0, mtm), mtm));
        b.add(Value::Speed, Retained::into_super(speed.clone()));
        let hint = t("Hold Option while you drag the end of a clip to stretch it.");
        let two_sounds = vec![
            b.slider(Value::Microphone, t("Microphone"), (0.0, 2.0)),
            b.slider(Value::System, t("Sound of the Mac"), (0.0, 2.0)),
        ];
        let clip = [
            speed_row,
            Retained::into_super(Retained::into_super(speed)),
            b.slider(Value::ClipVolume, t("Volume"), (0.0, 2.0)),
            two_sounds[0].clone(),
            two_sounds[1].clone(),
            action(t("Duplicate"), sel!(duplicateSelected:)),
            action(t("Remove Clip"), sel!(removeSelected:)),
            hint_text(hint, mtm),
        ];
        let clip = b.page(t("Clip"), &clip);

        // Music or another sound.
        let sound = [
            b.slider(Value::SoundVolume, t("Volume"), (0.0, 2.0)),
            action(t("Remove Sound"), sel!(removeSelected:)),
        ];
        let sound = b.page(t("Sound"), &sound);

        // A text.
        let note = NSTextField::initWithFrame(NSTextField::alloc(mtm), NSRect::ZERO);
        note.setPlaceholderString(Some(&NSString::from_str(t("Text"))));
        note.widthAnchor()
            .constraintEqualToConstant(INNER)
            .setActive(true);
        note.heightAnchor()
            .constraintEqualToConstant(56.0)
            .setActive(true);
        if let Some(cell) = note.cell() {
            cell.setUsesSingleLineMode(false);
            cell.setWraps(true);
        }
        // SAFETY: the target implements the action, and nothing uses it once it is gone.
        unsafe {
            note.setTarget(Some(target));
            note.setAction(Some(sel!(changeNote:)));
        }
        let size = NSSize::new(half.width, 40.0);
        let looks = LOOKS.map(|(style, name)| b.picture(Choice::NoteStyle(style), t(name), size));
        let small = NSSize::new((INNER - 30.0) / 6.0, 28.0);
        let details = [
            (Choice::Bold, "bold", later("Bold text")),
            (Choice::Italic, "italic", later("Italic text")),
            (Choice::Underlined, "underline", later("Underlined text")),
            (
                Choice::NoteAlign(Align::Left),
                "text.alignleft",
                later("Lines on the left"),
            ),
            (
                Choice::NoteAlign(Align::Center),
                "text.aligncenter",
                later("Lines in the middle"),
            ),
            (
                Choice::NoteAlign(Align::Right),
                "text.alignright",
                later("Lines on the right"),
            ),
        ];
        let details = details.map(|(choice, icon, name)| {
            let button = b.picture(choice, t(name), small);
            button.setImage(Some(&small_symbol(icon)));
            button.setImageScaling(NSImageScaling::ScaleNone);
            button.setContentTintColor(Some(&grey(0.85)));
            button
        });
        let entrances = ENTRANCES
            .map(|(entrance, name)| b.text(Choice::NoteEntrance(entrance), t(name), third));
        let text = [
            Retained::into_super(Retained::into_super(note.clone())),
            hint_text(
                t("Press Option-Return for a new line. Drag the text on the video to move it."),
                mtm,
            ),
            view(named(t("Font"), &fonts[1], mtm)),
            view(grid(&details, 6, 6.0, mtm)),
            b.slider(Value::NoteSize, t("Size"), (0.5, 6.0)),
            view(named(t("Appearing"), &grid(&entrances, 3, 6.0, mtm), mtm)),
            view(named(t("Style"), &grid(&looks, 2, 6.0, mtm), mtm)),
            view(named(
                t("Color"),
                &b.marks(Choice::NoteColor, NOTE_WELL),
                mtm,
            )),
            action(t("Duplicate"), sel!(duplicateSelected:)),
            action(t("Remove Text"), sel!(removeSelected:)),
        ];
        let text = b.page(t("Text"), &text);

        // An arrow, a picture and a mask.
        let arrow = [
            hint_text(
                t(
                    "Drag the ends to point at something. The arrow stays there while the video zooms.",
                ),
                mtm,
            ),
            b.slider(Value::ArrowWidth, t("Thickness"), (0.5, 6.0)),
            view(named(
                t("Color"),
                &b.marks(Choice::MarkColor, MARK_WELL),
                mtm,
            )),
            action(t("Duplicate"), sel!(duplicateSelected:)),
            action(t("Remove Arrow"), sel!(removeSelected:)),
        ];
        let arrow = b.page(t("Arrow"), &arrow);
        let picture = [
            hint_text(
                t("Drag the picture to move it, and its corners to resize it."),
                mtm,
            ),
            b.slider(Value::PictureSize, t("Size"), (0.05, 2.0)),
            b.slider(Value::PictureOpacity, t("Opacity"), (0.05, 1.0)),
            b.slider(Value::PictureRoundness, t("Roundness"), (0.0, 1.0)),
            action(t("Duplicate"), sel!(duplicateSelected:)),
            action(t("Remove Picture"), sel!(removeSelected:)),
        ];
        let picture = b.page(t("Picture"), &picture);
        let covers = [
            (Cover::Blur, later("Blur")),
            (Cover::Pixels, later("Pixels")),
            (Cover::Color, later("Color")),
        ];
        let covers = covers.map(|(cover, name)| b.text(Choice::Cover(cover), t(name), third));
        let mask_strength = b.slider(Value::MaskStrength, t("Strength"), (0.0, 1.0));
        let mask_color = view(named(
            t("Color"),
            &b.marks(Choice::MarkColor, MARK_WELL),
            mtm,
        ));
        let wide = NSSize::new(INNER, 30.0);
        let follow = text_button(
            t("Follow What Is Below"),
            wide,
            target,
            sel!(followSelected:),
            mtm,
        );
        let stay = text_button(
            t("Stay in One Place"),
            wide,
            target,
            sel!(stopFollowing:),
            mtm,
        );
        let mask = [
            plain(&follow),
            plain(&stay),
            view(named(t("Style"), &grid(&covers, 3, 6.0, mtm), mtm)),
            mask_strength.clone(),
            mask_color.clone(),
            b.slider(Value::MaskRoundness, t("Roundness"), (0.0, 1.0)),
            hint_text(
                t(
                    "The mask stays on its place in the recording while the video zooms. Let it follow if what is below scrolls or moves. For passwords and other secrets, a color is safest.",
                ),
                mtm,
            ),
            action(t("Duplicate"), sel!(duplicateSelected:)),
            action(t("Remove Mask"), sel!(removeSelected:)),
        ];
        let mask = b.page(t("Mask"), &mask);

        Self {
            pages: vec![
                scene, pointer, camera, captions, zoom, clip, sound, text, arrow, picture, mask,
            ],
            values: b.values,
            choices: RefCell::new(b.choices),
            drawn: RefCell::default(),
            pictures,
            make_captions: make,
            caption,
            captions_only: captions_only.into(),
            note,
            mask_strength,
            mask_color,
            stay,
            button: Cell::new(0),
            buttons,
            clicks,
            fonts,
            language,
            zoom_place,
            two_sounds,
            camera_only,
            no_camera,
            original,
            mtm,
        }
    }

    /// Shows the controls for the clicks of another button.
    pub fn show_button(&self, number: usize, scene: &Scene) {
        self.button.set(number);
        self.show_clicks(scene);
    }

    fn show_clicks(&self, scene: &Scene) {
        for (i, button) in self.buttons.iter().enumerate() {
            mark(button, i == self.button.get());
        }
        for (i, own) in self.clicks.iter().enumerate() {
            let is_shown = i == self.button.get();
            if let Some(like) = &own.like {
                like.setHidden(!is_shown);
            }
            let is_like = Value::LikeLeft(own.button).read(scene, Selection::Nothing) != 0.0;
            let has_look = own.button == Button::Left || !is_like;
            own.look.setHidden(!(is_shown && has_look));
        }
    }

    /// Draws the samples of a page when it is shown for the first time.
    pub fn draw_samples(&self, page: usize, scene: &Scene) {
        let has_samples = matches!(page, POINTER_PAGE | CAPTION_PAGE | NOTE_PAGE);
        if !has_samples || self.drawn.borrow().contains(&page) {
            return;
        }
        self.drawn.borrow_mut().push(page);
        let Some(samples) = Samples::new() else {
            return;
        };
        for (choice, button) in &*self.choices.borrow() {
            let image = match choice {
                Choice::Style(style) if page == POINTER_PAGE => {
                    samples.pointer(*style, scene.pointer.click_color)
                }
                Choice::Caption(style) if page == CAPTION_PAGE => {
                    samples.caption(*style, scene.caption_look.color, 700.0)
                }
                Choice::NoteStyle(style) if page == NOTE_PAGE => {
                    samples.caption(*style, scene.caption_look.color, 700.0)
                }
                _ => continue,
            };
            if !matches!(choice, Choice::Style(_)) {
                // Most captions are white, and need something dark behind them in both looks.
                let dark = NSColor::colorWithWhite_alpha(0.17, 1.0);
                crate::home::color_view(button, &dark, 7.0);
            }
            if let Some(image) = &image {
                // As large as fits, with some space around it.
                let room = button.fittingSize();
                let size = image.size();
                let scale =
                    ((room.width - 12.0) / size.width).min((room.height - 12.0) / size.height);
                image.setSize(NSSize::new(size.width * scale, size.height * scale));
            }
            button.setImageScaling(NSImageScaling::ScaleNone);
            button.setImage(image.as_deref());
        }
    }

    /// Lists the wallpapers: ours, those that come with the app, the user's own, and those of
    /// macOS. Small versions of them are loaded in the background.
    pub fn fill_pictures(&self, editor: &Studio, samples: Option<&Samples>) {
        for row in self.pictures.arrangedSubviews() {
            row.removeFromSuperview();
        }
        let mut choices = self.choices.borrow_mut();
        // Tags are places in this list, so the old pictures stay in it without a button on screen.
        let target: &AnyObject = editor;
        let add = icon_button(
            "plus",
            t("Add a picture"),
            TILE,
            target,
            sel!(chooseImage:),
            self.mtm,
        );
        crate::home::color_view(&add, &grey(0.17), 7.0);
        let mut tiles = vec![add];
        let mut tile = |background: Background, name: &str| {
            let button = picture_button(name, TILE, target, sel!(choose:), self.mtm);
            button.setTag(choices.len() as isize);
            choices.push((Choice::Background(background), button.clone()));
            tiles.push(button.clone());
            button
        };
        for number in 0..editor::render::WAVES.len() {
            let button = tile(Background::Waves(number), t("Wallpaper"));
            let pixels = (TILE.width as usize * 2, TILE.height as usize * 2);
            fill_button(
                &button,
                samples.and_then(|s| s.wallpaper(number, pixels)).as_deref(),
            );
        }
        let included = library::pictures(&included_folder()).into_iter();
        let included = included.map(|file| {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            (Background::Included(name.into_owned()), file)
        });
        let files = library::wallpapers().into_iter();
        let files = files.map(|file| (Background::Image(file.clone()), file));
        let mut waiting: Vec<(PathBuf, isize)> = Vec::new();
        for (background, file) in included.chain(files) {
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            let button = tile(background, &name);
            waiting.push((file, button.tag()));
        }
        self.pictures
            .addArrangedSubview(&grid(&tiles, 5, 6.0, self.mtm));
        let editor = editor.id();
        std::thread::spawn(move || {
            for (file, tag) in waiting {
                let side = 2 * TILE.width as i32;
                let picture = autoreleasepool(|_| editor::samples::picture(&file, side));
                if let Some(picture) = picture.map(crate::home::Made) {
                    crate::studio::on_main(editor, move |studio| studio.show_picture(tag, picture));
                }
            }
        });
    }

    pub fn show_picture(&self, tag: isize, picture: &crate::home::Made) {
        let image = NSImage::initWithCGImage_size(NSImage::alloc(), &picture.0, NSSize::ZERO);
        if let Some((_, button)) = self.choices.borrow().get(tag as usize) {
            fill_button(button, Some(&image));
        }
    }

    /// Makes all controls show what is set.
    pub fn show(&self, scene: &Scene, selection: Selection, contents: Contents) {
        for (value, control) in &self.values {
            control.setDoubleValue(value.read(scene, selection));
        }
        for (choice, button) in &*self.choices.borrow() {
            mark(button, choice.is_chosen(scene, selection));
        }
        // Not while it is being typed in.
        if let Some(note) = note_of(scene, selection)
            && self.note.currentEditor().is_none()
        {
            self.note.setStringValue(&NSString::from_str(&note.text));
        }
        if let Some((cover, is_following)) = cover_of(scene, selection) {
            self.mask_strength.setHidden(cover == Cover::Color);
            self.mask_color.setHidden(cover != Cover::Color);
            self.stay.setHidden(!is_following);
        }
        self.show_clicks(scene);
        let note = note_of(scene, selection).and_then(|note| note.font.as_deref());
        let fonts = [scene.caption_look.font.as_deref(), note];
        for (button, font) in self.fonts.iter().zip(fonts) {
            let name = font.unwrap_or(t("From the style"));
            button.setTitle(&NSString::from_str(name));
        }
        let is_still = Value::FollowPointer.read(scene, selection) == 0.0;
        for row in &self.zoom_place {
            row.setHidden(!is_still);
        }
        for row in &self.two_sounds {
            row.setHidden(!contents.has_two_sounds);
        }
        for row in &self.camera_only {
            row.setHidden(!contents.has_facecam);
        }
        for row in &self.no_camera {
            row.setHidden(contents.has_facecam);
        }
        self.original.setHidden(scene.facecam.file.is_none());
        for row in &self.captions_only {
            row.setHidden(scene.captions.is_empty());
        }
    }
}

/// A small explanation.
fn hint_text(text: &str, mtm: MainThreadMarker) -> Retained<NSView> {
    let text = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    text.setTextColor(Some(&grey(0.55)));
    text.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    text.setPreferredMaxLayoutWidth(INNER);
    Retained::into_super(Retained::into_super(text))
}

/// Shows a picture that fills the whole button, whatever its shape.
fn fill_button(button: &NSButton, image: Option<&NSImage>) {
    let Some(image) = image else {
        return;
    };
    let image = image.retain();
    let draw = RcBlock::new(move |area: NSRect| {
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, 7.0, 7.0).addClip();
        let own = image.size();
        let scale = (area.size.width / own.width).max(area.size.height / own.height);
        let size = NSSize::new(own.width * scale, own.height * scale);
        let x = area.mid().x - size.width / 2.0;
        let y = area.mid().y - size.height / 2.0;
        image.drawInRect(NSRect::new(NSPoint::new(x, y), size));
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(TILE, false, &draw);
    button.setImage(Some(&image));
}

/// The colors of a well.
pub fn color_of(well: &NSColorWell) -> Option<Color> {
    let color = well
        .color()
        .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    Some([
        color.redComponent() as f32,
        color.greenComponent() as f32,
        color.blueComponent() as f32,
    ])
}

#[cfg(test)]
mod tests {
    use editor::cuts::Part;

    use super::*;

    #[test]
    fn every_value_reads_what_it_wrote() {
        let mut scene = Scene {
            zooms: vec![Zoom {
                start: 0.0,
                end: 1.0,
                level: 2.0,
                focus: Focus::Pointer,
            }],
            ..Scene::default()
        };
        use Value::*;
        for value in [
            Padding,
            Blur,
            Shadow,
            Radius,
            ShowPointer,
            PointerSize,
            Smoothing,
            Sway,
            ZoomBlur,
            PointerBlur,
            LikeLeft(Button::Right),
            Press(Button::Left),
            ClickSize(Button::Left),
            ClickSeconds(Button::Left),
            Returns,
            Closer,
            Across,
            AlwaysArrow,
            HideIdle,
            KeepSize,
            Halo,
            ShowFacecam,
            FacecamSize,
            Roundness,
            Softness,
            FacecamMargin,
            FacecamShadow,
            Mirror,
            Shrink,
            ShowCaptions,
            CaptionSize,
            CaptionPlace,
            CaptionWidth,
            Level,
            FollowPointer,
        ] {
            for number in [1.0, 0.0] {
                let before = scene.clone();
                value.write(&mut scene, Selection::Zoom(0), number);
                assert_eq!(value.read(&scene, Selection::Zoom(0)), number, "{value:?}");
                assert!(before != scene || value.read(&before, Selection::Zoom(0)) == number);
            }
        }
        // What belongs to a clip, a sound and a text.
        scene.parts = vec![Part::new(0.0, 4.0)];
        scene.sounds = vec![Sound {
            path: "a.m4a".into(),
            start: 0.0,
            length: 1.0,
            offset: 0.0,
            whole: 1.0,
            volume: 0.5,
        }];
        scene.notes = vec![Note {
            start: 0.0,
            end: 1.0,
            text: "Hi".into(),
            place: [0.5, 0.5],
            size: 2.0,
            color: [1.0; 3],
            style: CaptionStyle::Minimal,
            font: None,
            bold: false,
            italic: false,
            underlined: false,
            align: Align::Center,
            entrance: Entrance::Fade,
        }];
        let mark = |shape| Mark {
            start: 0.0,
            end: 1.0,
            shape,
        };
        scene.marks = vec![
            mark(Shape::Arrow {
                from: [0.1, 0.1],
                to: [0.5, 0.5],
                width: 2.0,
                color: [1.0; 3],
            }),
            mark(Shape::Picture {
                path: "a.png".into(),
                place: [0.5, 0.5],
                size: 0.4,
                ratio: 1.0,
                opacity: 0.5,
                roundness: 0.5,
            }),
            mark(Shape::Mask {
                area: [0.1, 0.1, 0.2, 0.2],
                cover: Cover::Blur,
                strength: 0.5,
                color: [1.0; 3],
                roundness: 0.5,
                track: Default::default(),
            }),
        ];
        for (value, selection) in [
            (ArrowWidth, Selection::Mark(0)),
            (PictureSize, Selection::Mark(1)),
            (PictureOpacity, Selection::Mark(1)),
            (PictureRoundness, Selection::Mark(1)),
            (MaskStrength, Selection::Mark(2)),
            (MaskRoundness, Selection::Mark(2)),
            (ClipVolume, Selection::Part(0)),
            (SoundVolume, Selection::Sound(0)),
            (NoteSize, Selection::Note(0)),
            (Speed, Selection::Part(0)),
        ] {
            for number in [1.0, 0.0] {
                value.write(&mut scene, selection, number);
                assert_eq!(value.read(&scene, selection), number, "{value:?}");
            }
        }
        assert_eq!(scene.parts[0].speed, 1.0, "no doubling");
        Speed.write(&mut scene, Selection::Part(0), 3.13);
        assert_eq!(scene.parts[0].speed, 8.75);
        // Without a selected zoom, nothing changes.
        let before = scene.clone();
        Level.write(&mut scene, Selection::Nothing, 3.0);
        assert_eq!(before, scene);
    }
}
