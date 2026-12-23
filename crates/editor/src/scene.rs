//! How a recording should look. Saved as `NAME.edit.json` next to the video, which itself never
//! changes.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize};

use crate::cuts::Part;
use crate::find::Seen;

/// A point in a picture: 0 is the left or top edge, 1 the right or bottom one.
pub type Point = [f32; 2];

/// Red, green and blue, from 0 to 1.
pub type Color = [f32; 3];

pub const EXTENSION: &str = "edit.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Background {
    /// One of our own wallpapers, which are drawn and not loaded.
    Waves(usize),
    /// A picture that comes with the app, by its file name. The app may be moved.
    Included(String),
    Image(PathBuf),
}

/// Where a zoom looks at.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Focus {
    /// Follows the pointer.
    Pointer,
    Point(Point),
}

/// Seconds on the reel.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zoom {
    pub start: f64,
    pub end: f64,
    pub level: f32,
    pub focus: Focus,
}

/// How the pointer looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PointerStyle {
    /// The one of macOS.
    #[default]
    System,
    /// With a thick white edge.
    Bold,
    /// White where it is black, and the other way around.
    Inverted,
    /// A fingertip.
    Touch,
    /// A small dot in the color of the clicks.
    Dot,
    /// An arrow with round corners.
    Rounded,
    /// The same in the color of the clicks.
    Colored,
    /// White with a thin dark edge.
    Light,
    /// With a tail, like on old computers.
    Classic,
    /// Made of large squares.
    Pixel,
    /// A circle around the place.
    Ring,
    /// Thin lines that cross at the place.
    Target,
}

/// What a click looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClickEffect {
    None,
    /// A ring that gets larger.
    #[default]
    Ripple,
    /// A disc that fades away.
    Pulse,
    /// Short lines in all directions.
    Burst,
    /// Two rings, one after the other.
    Echo,
    /// A soft light that goes out.
    Glow,
}

/// What the click of one button looks like.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClickLook {
    pub effect: ClickEffect,
    pub color: Color,
    /// 1 is the usual size.
    pub size: f32,
    pub opacity: f32,
    /// How long it can be seen.
    pub seconds: f32,
    /// How much the pointer is pressed down, from 0 to 1.
    pub press: f32,
}

impl Default for ClickLook {
    fn default() -> Self {
        Self {
            effect: ClickEffect::default(),
            color: [0.23, 0.51, 0.96],
            size: 1.0,
            opacity: 1.0,
            seconds: 0.6,
            press: 0.4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    /// The wheel and any others.
    Other,
}

/// Until 0.3, only the left button had an effect. Edits from before stay like that.
fn no_effect() -> Option<ClickLook> {
    Some(ClickLook {
        effect: ClickEffect::None,
        press: 0.0,
        ..ClickLook::default()
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pointer {
    pub is_shown: bool,
    pub style: PointerStyle,
    /// An arrow, whatever the pointer is on.
    pub is_always_arrow: bool,
    /// Compared with the pointer on the screen.
    pub size: f32,
    /// 0 is the recorded movement, 1 is very smooth.
    pub smoothing: f32,
    /// How far it leans into its movement, from 0 to 1.
    pub sway: f32,
    /// How much it is pressed down by a click, from 0 to 1.
    pub press: f32,
    /// How much it is blurred while it moves fast, from 0 to 1. Edits from before 0.3 have none.
    #[serde(default)]
    pub motion_blur: f32,
    pub hides_when_idle: bool,
    /// Stays the same size while the video is zoomed in.
    pub keeps_size: bool,
    pub click: ClickEffect,
    pub click_color: Color,
    /// 1 is the usual size.
    pub click_size: f32,
    pub click_opacity: f32,
    pub click_seconds: f32,
    /// The clicks of the other buttons. Nothing means like those of the left one.
    #[serde(default = "no_effect")]
    pub right: Option<ClickLook>,
    #[serde(default = "no_effect")]
    pub other: Option<ClickLook>,
    /// A soft light around the pointer.
    pub has_halo: bool,
    /// Goes back to where it started at the end of the video, which is good for a GIF.
    pub returns: bool,
}

impl Pointer {
    /// Whether a click with this button can be seen at all.
    pub fn shows(&self, button: Button) -> bool {
        let look = self.click_of(button);
        look.effect != ClickEffect::None || look.press > 0.0
    }

    /// What a click with this button looks like.
    pub fn click_of(&self, button: Button) -> ClickLook {
        let own = match button {
            Button::Left => None,
            Button::Right => self.right,
            Button::Other => self.other,
        };
        own.unwrap_or(ClickLook {
            effect: self.click,
            color: self.click_color,
            size: self.click_size,
            opacity: self.click_opacity,
            seconds: self.click_seconds,
            press: self.press,
        })
    }
}

impl Default for Pointer {
    fn default() -> Self {
        Self {
            is_shown: true,
            style: PointerStyle::default(),
            is_always_arrow: false,
            size: 2.0,
            smoothing: 0.5,
            sway: 0.25,
            press: 0.4,
            motion_blur: 0.4,
            hides_when_idle: true,
            keeps_size: false,
            click: ClickEffect::default(),
            click_color: [0.23, 0.51, 0.96],
            click_size: 1.0,
            click_opacity: 1.0,
            click_seconds: 0.6,
            right: None,
            other: None,
            has_halo: false,
            returns: false,
        }
    }
}

/// The picture of the camera, on top of the screen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Facecam {
    pub is_shown: bool,
    /// From the top left corner of the video to the bottom right one.
    pub place: Point,
    /// The width, compared with the shorter side of the video.
    pub size: f32,
    /// The height, compared with the width.
    pub ratio: f32,
    /// 0 is a rectangle, 1 is a circle.
    pub roundness: f32,
    /// How gradually the picture ends, from 0 to 1.
    pub softness: f32,
    /// Distance from the edge, compared with the shorter side of the video.
    pub margin: f32,
    pub shadow: f32,
    pub is_mirrored: bool,
    /// Gets smaller while the screen is zoomed in.
    pub shrinks_with_zoom: bool,
    /// Shows only a part of the picture: 2 is half of it.
    pub closer: f32,
    /// The middle of that part, from the top left corner to the bottom right one.
    pub focus: Point,
    /// A video to show instead of what the camera recorded.
    pub file: Option<PathBuf>,
}

impl Default for Facecam {
    fn default() -> Self {
        Self {
            is_shown: true,
            place: [1.0, 1.0],
            size: 0.28,
            ratio: 1.0,
            roundness: 1.0,
            softness: 0.0,
            margin: 0.03,
            shadow: 0.5,
            is_mirrored: true,
            shrinks_with_zoom: true,
            closer: 1.0,
            focus: [0.5, 0.5],
            file: None,
        }
    }
}

/// Seconds on the reel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// The look of captions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptionStyle {
    /// White on a dark box.
    #[default]
    Classic,
    /// The spoken word is yellow.
    Karaoke,
    /// The spoken word has a colored box.
    Marker,
    /// Large letters with a thick edge.
    Loud,
    /// Words appear when they are spoken.
    Reveal,
    /// Glowing letters.
    Neon,
    /// Black on a white box.
    Paper,
    /// Only text, with a soft shadow.
    Minimal,
    Cinema,
    Typewriter,
    /// White on a box in the chosen color.
    Bubble,
    /// Dark on the same box.
    Ribbon,
    /// Large letters on a black box.
    Headline,
    /// Large letters, and a box behind the spoken word.
    Shout,
    /// Narrow and very large.
    Poster,
    /// Two shades of gray until a word is spoken.
    Duo,
    /// One very large word after the other.
    Big,
    /// The spoken word glows.
    Spark,
    /// Letters written by hand.
    Handwritten,
    Chalk,
    Comic,
    /// Dark brown on paper.
    Retro,
    Elegant,
    /// Green like an old screen.
    Terminal,
    /// Small and out of the way.
    Quiet,
}

/// How a text comes and goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Entrance {
    None,
    #[default]
    Fade,
    /// From below.
    Rise,
    /// From above.
    Drop,
    /// From the left.
    Slide,
    /// Gets larger, and a little too large for a moment.
    Pop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Captions {
    pub are_shown: bool,
    pub style: CaptionStyle,
    /// 1 is the usual size.
    pub size: f32,
    /// How far down they are: 0 is the top, 1 the bottom.
    pub place: f32,
    /// The longest line, compared with the width of the video.
    pub width: f32,
    /// For the spoken word, in the styles that mark it.
    pub color: Color,
    /// The family of the font. Nothing leaves it to the style.
    pub font: Option<String>,
    pub entrance: Entrance,
}

impl Default for Captions {
    fn default() -> Self {
        Self {
            are_shown: true,
            style: CaptionStyle::default(),
            size: 1.0,
            place: 0.95,
            width: 0.62,
            color: [0.99, 0.83, 0.2],
            font: None,
            entrance: Entrance::default(),
        }
    }
}

/// Seconds on the reel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Caption {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// When each word is spoken. Empty if that is not known.
    #[serde(default)]
    pub words: Vec<Word>,
}

/// Another video on the reel. Its length is kept, so that the times of everything after it stay
/// right even if the file changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Extra {
    pub path: PathBuf,
    pub length: f64,
}

/// Music or another sound. Its place is in the finished video, so that it plays on over cuts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub path: PathBuf,
    pub start: f64,
    pub length: f64,
    /// Seconds of the file that are left out at its start.
    pub offset: f64,
    /// The length of the file.
    pub whole: f64,
    pub volume: f64,
}

/// Text on the video. Seconds on the reel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub start: f64,
    pub end: f64,
    /// Can have several lines.
    pub text: String,
    /// Its middle.
    pub place: Point,
    /// 1 is as large as captions.
    pub size: f32,
    pub color: Color,
    pub style: CaptionStyle,
    /// The family of the font. Nothing leaves it to the style.
    #[serde(default)]
    pub font: Option<String>,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underlined: bool,
    #[serde(default)]
    pub align: Align,
    #[serde(default)]
    pub entrance: Entrance,
}

/// How a mask hides what is below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cover {
    #[default]
    Blur,
    /// Large squares.
    Pixels,
    /// One color, which leaves nothing to guess.
    Color,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shape {
    /// Points at something in the recording, and stays there while the video zooms.
    Arrow {
        from: Point,
        to: Point,
        /// 1 is thin.
        width: f32,
        color: Color,
    },
    /// A picture on the finished video, like a logo.
    Picture {
        path: PathBuf,
        /// Its middle.
        place: Point,
        /// Its width, compared with the shorter side of the video.
        size: f32,
        /// Its height, compared with its width.
        ratio: f32,
        opacity: f32,
        roundness: f32,
    },
    /// Hides a part of the recording, also while the video zooms.
    Mask {
        /// Left, top, width and height in the whole recording, from 0 to 1.
        area: [f32; 4],
        cover: Cover,
        /// From 0 to 1. Even 0 hides text of a usual size.
        strength: f32,
        /// Only for that kind of mask.
        color: Color,
        roundness: f32,
        /// Where it goes, if it follows something. `area` then only counts without it.
        #[serde(default, skip_serializing_if = "is_still")]
        track: Arc<Vec<Seen>>,
    },
}

fn is_still(track: &Arc<Vec<Seen>>) -> bool {
    track.is_empty()
}

/// Something on the video besides text. Seconds on the reel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub start: f64,
    pub end: f64,
    pub shape: Shape,
}

/// How quickly the video zooms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pace {
    #[default]
    Focused,
    /// Slower and gentler.
    Cinematic,
    /// Very quick.
    Snappy,
    /// Starts as gently as it stops.
    Floating,
    /// At the same speed all the way.
    Steady,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Scene {
    pub version: u32,
    #[serde(deserialize_with = "known_background")]
    pub background: Background,
    /// How blurred the background is, from 0 to 1.
    pub blur: f32,
    /// The part of the recording to show: left, top, width and height, from 0 to 1.
    pub crop: [f32; 4],
    /// Space around the screen, compared with the shorter side of the video.
    pub padding: f32,
    /// Compared with the shorter side of the screen.
    pub corner_radius: f32,
    pub shadow: f32,
    /// Width and height. Nothing means the shape of the recording.
    pub aspect: Option<(u32, u32)>,
    pub pointer: Pointer,
    pub facecam: Facecam,
    pub zooms: Vec<Zoom>,
    pub pace: Pace,
    /// How much zooms are blurred, from 0 to 1. Edits from before 0.3 have none.
    #[serde(default)]
    pub motion_blur: f32,
    /// Moves on to the next zoom if it is close, instead of zooming out in between.
    pub connects_zooms: bool,
    /// The clips, in order. Nothing means the whole recording.
    pub parts: Vec<Part>,
    pub extras: Vec<Extra>,
    pub sounds: Vec<Sound>,
    pub notes: Vec<Note>,
    pub marks: Vec<Mark>,
    pub captions: Vec<Caption>,
    pub caption_look: Captions,
}

/// Edits from before 0.2.3 can have a color or a gradient. They get the usual wallpaper, so that
/// everything else in them still opens.
fn known_background<'a, D: Deserializer<'a>>(saved: D) -> Result<Background, D::Error> {
    let saved = serde_json::Value::deserialize(saved)?;
    Ok(serde_json::from_value(saved).unwrap_or(Background::Waves(0)))
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            version: 1,
            background: Background::Waves(0),
            blur: 0.0,
            crop: [0.0, 0.0, 1.0, 1.0],
            padding: 0.08,
            corner_radius: 0.02,
            shadow: 0.5,
            aspect: None,
            pointer: Pointer::default(),
            facecam: Facecam::default(),
            zooms: Vec::new(),
            pace: Pace::default(),
            motion_blur: 0.4,
            connects_zooms: true,
            parts: Vec::new(),
            extras: Vec::new(),
            sounds: Vec::new(),
            notes: Vec::new(),
            marks: Vec::new(),
            captions: Vec::new(),
            caption_look: Captions::default(),
        }
    }
}

impl Scene {
    /// The saved look of `video`, or nothing if it was never edited.
    pub fn load(video: &Path) -> io::Result<Option<Self>> {
        match fs::read(video.with_extension(EXTENSION)) {
            Ok(text) => Ok(Some(serde_json::from_slice(&text)?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Replaces the file in one step, so that it is never half written.
    pub fn save(&self, video: &Path) -> io::Result<()> {
        let path = video.with_extension(EXTENSION);
        let draft = video.with_extension("edit.draft");
        fs::write(&draft, serde_json::to_vec_pretty(self)?)?;
        fs::rename(draft, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_files_still_open() {
        let text = r#"{"version":1,"parts":[{"start":1.0,"end":2.0}],"padding":0.2,"corner":"x"}"#;
        let scene: Scene = serde_json::from_str(text).unwrap();
        assert_eq!(scene.parts, [Part::new(1.0, 2.0)]);
        assert!(scene.marks.is_empty() && scene.connects_zooms);
    }

    #[test]
    fn edits_from_before_new_effects_look_the_same() {
        let text = r#"{"pointer":{"size":3.0},"notes":[{"start":0.0,"end":1.0,"text":"a",
            "place":[0.5,0.5],"size":1.0,"color":[1.0,1.0,1.0],"style":"loud"}],
            "parts":[{"start":0.0,"end":1.0,"volume":0.5}]}"#;
        let scene: Scene = serde_json::from_str(text).unwrap();
        assert_eq!((scene.motion_blur, scene.pointer.motion_blur), (0.0, 0.0));
        let look = |button| scene.pointer.click_of(button);
        assert_eq!(look(Button::Left).effect, ClickEffect::Ripple);
        for button in [Button::Right, Button::Other] {
            assert_eq!(
                (look(button).effect, look(button).press),
                (ClickEffect::None, 0.0)
            );
        }
        assert_eq!(scene.notes[0].entrance, Entrance::Fade);
        let part = scene.parts[0];
        assert_eq!((part.microphone, part.system), (1.0, 1.0));
        // A new one has them.
        let new = Scene::default();
        assert!(new.motion_blur > 0.0);
        assert_eq!(
            new.pointer.click_of(Button::Right).effect,
            ClickEffect::Ripple
        );
        let again = serde_json::to_string(&new).unwrap();
        assert_eq!(serde_json::from_str::<Scene>(&again).unwrap(), new);
    }

    #[test]
    fn a_background_that_is_gone_keeps_the_rest_of_the_edit() {
        let gradient = r#"{"gradient":{"from":[0.3,0.4,0.9],"to":[0.8,0.4,0.7],"angle":45.0}}"#;
        for (saved, expected) in [
            (gradient, Background::Waves(0)),
            (r#"{"color":[1.0,1.0,1.0]}"#, Background::Waves(0)),
            (r#"{"waves":3}"#, Background::Waves(3)),
            (
                r#"{"included":"Lake.heic"}"#,
                Background::Included("Lake.heic".into()),
            ),
            (r#"{"image":"/a.jpg"}"#, Background::Image("/a.jpg".into())),
        ] {
            let text = format!(r#"{{"background":{saved},"padding":0.2}}"#);
            let scene: Scene = serde_json::from_str(&text).unwrap();
            assert_eq!((scene.background, scene.padding), (expected, 0.2));
        }
    }
}
