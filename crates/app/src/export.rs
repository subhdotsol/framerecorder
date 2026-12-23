//! What is chosen for an export, and the panel to choose it in.

use std::path::{Path, PathBuf};

use editor::export::{ExportSettings, Format};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSMutableAttributedString, NSPoint, NSRange, NSRect, NSSize, NSString, ns_string,
};
use serde::{Deserialize, Serialize};

use crate::app::{set_text_setting, text_setting};
use crate::home::{color_view, label, pin};
use crate::lang::{fill, later, t};
use crate::panel::icon_symbol;
use crate::theme::{accent, grey, white};
use crate::widgets::{grid, named, spacer, stack, switch_row, text_button};

/// Kept for the next video.
const CHOICE: &str = "export";
const FOLDER: &str = "exportFolder";

const WIDTH: f64 = 320.0;
const MARGIN: f64 = 18.0;
const GAP: f64 = 8.0;

/// Name and longer side in pixels.
const SIZES: [(&str, u32); 4] = [("HD", 1280), ("FHD", 1920), ("QHD", 2560), ("4K", 3840)];
const GIF_SIZES: [(&str, u32); 4] = [
    (later("Small"), 640),
    (later("Medium"), 960),
    (later("Large"), 1280),
    ("FHD", 1920),
];
const RATES: [u32; 3] = [24, 30, 60];
/// A GIF counts in hundredths of a second, so these are exact.
const GIF_RATES: [u32; 3] = [10, 20, 25];

/// What is chosen, by its place in the lists above.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Export {
    pub is_gif: bool,
    size: usize,
    rate: usize,
    gif_size: usize,
    gif_rate: usize,
    is_hevc: bool,
    /// As large as the recording.
    is_original: bool,
    repeats: bool,
    is_advanced: bool,
}

impl Default for Export {
    fn default() -> Self {
        Self {
            is_gif: false,
            size: 1,
            rate: 2,
            gif_size: 1,
            gif_rate: 1,
            is_hevc: false,
            is_original: false,
            repeats: true,
            is_advanced: false,
        }
    }
}

/// Everything that can be clicked, by its tag.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Click {
    Gif(bool),
    Size(usize),
    Rate(usize),
    Hevc(bool),
    Advanced,
    Original,
    Repeats,
}

const CLICKS: [Click; 14] = [
    Click::Gif(false),
    Click::Gif(true),
    Click::Size(0),
    Click::Size(1),
    Click::Size(2),
    Click::Size(3),
    Click::Rate(0),
    Click::Rate(1),
    Click::Rate(2),
    Click::Hevc(false),
    Click::Hevc(true),
    Click::Advanced,
    Click::Original,
    Click::Repeats,
];

fn tag(click: Click) -> isize {
    let place = CLICKS.iter().position(|other| *other == click);
    place.unwrap_or_default() as isize
}

impl Export {
    pub fn load() -> Self {
        let text = text_setting(CHOICE);
        let choice = text.and_then(|text| serde_json::from_str(&text).ok());
        choice.unwrap_or_default()
    }

    /// Changes what belongs to the control with this `tag`, and keeps it for the next video.
    pub fn click(&mut self, tag: isize) {
        let click = usize::try_from(tag).ok().and_then(|tag| CLICKS.get(tag));
        if let Some(click) = click {
            self.apply(*click);
        }
        if let Ok(text) = serde_json::to_string(self) {
            set_text_setting(CHOICE, Some(&text));
        }
    }

    fn apply(&mut self, click: Click) {
        match click {
            Click::Gif(is_gif) => self.is_gif = is_gif,
            Click::Size(size) if self.is_gif => self.gif_size = size,
            Click::Size(size) => (self.size, self.is_original) = (size, false),
            Click::Rate(rate) if self.is_gif => self.gif_rate = rate,
            Click::Rate(rate) => self.rate = rate,
            Click::Hevc(is_hevc) => self.is_hevc = is_hevc,
            Click::Advanced => self.is_advanced ^= true,
            Click::Original => self.is_original ^= true,
            Click::Repeats => self.repeats ^= true,
        }
    }

    fn is_chosen(&self, click: Click) -> bool {
        match click {
            Click::Gif(is_gif) => self.is_gif == is_gif,
            Click::Size(size) if self.is_gif => self.gif_size == size,
            Click::Size(size) => self.size == size && !self.is_original,
            Click::Rate(rate) if self.is_gif => self.gif_rate == rate,
            Click::Rate(rate) => self.rate == rate,
            Click::Hevc(is_hevc) => self.is_hevc == is_hevc,
            Click::Advanced => self.is_advanced,
            Click::Original => self.is_original,
            Click::Repeats => self.repeats,
        }
    }

    fn sizes(&self) -> [(&'static str, u32); 4] {
        if self.is_gif { GIF_SIZES } else { SIZES }
    }

    fn rates(&self) -> [u32; 3] {
        if self.is_gif { GIF_RATES } else { RATES }
    }

    pub fn settings(&self) -> ExportSettings {
        // The numbers come from a file that anything may have changed.
        let (size, rate) = if self.is_gif {
            (self.gif_size.min(3), self.gif_rate.min(2))
        } else {
            (self.size.min(3), self.rate.min(2))
        };
        let is_original = self.is_original && !self.is_gif;
        ExportSettings {
            long: (!is_original).then_some(self.sizes()[size].1),
            fps: self.rates()[rate],
            format: match (self.is_gif, self.is_hevc) {
                (true, _) => Format::Gif {
                    repeats: self.repeats,
                },
                (false, true) => Format::Mp4(media::Codec::Hevc),
                (false, false) => Format::Mp4(media::Codec::H264),
            },
        }
    }

    /// A new file for an export of `video`.
    pub fn file(&self, video: &Path) -> PathBuf {
        let folder = folder(video);
        let name = video.file_stem().unwrap_or_default().to_string_lossy();
        let name = original_name(&name, t("{} edited"));
        let kind = if self.is_gif { "gif" } else { "mp4" };
        let first = folder.join(format!("{}.{kind}", fill(t("{} edited"), &[name])));
        let others = (2..).map(|number| {
            let name = fill(t("{} edited"), &[name]);
            folder.join(format!("{name} {number}.{kind}"))
        });
        let mut files = std::iter::once(first).chain(others);
        files.find(|file| !file.exists()).unwrap_or_default()
    }
}

/// The name without what an earlier export has added, or it would be added again and again.
fn original_name<'a>(name: &'a str, pattern: &str) -> &'a str {
    let numbered = name.trim_end_matches(|letter: char| letter.is_ascii_digit());
    let without_number = numbered.strip_suffix(' ').filter(|_| numbered != name);
    let (before, after) = pattern.split_once("{}").unwrap_or_default();
    [Some(name), without_number]
        .into_iter()
        .flatten()
        .find_map(|name| name.strip_prefix(before)?.strip_suffix(after))
        .filter(|name| !name.is_empty())
        .unwrap_or(name)
}

/// Where exports go: next to the recording, unless the user has chosen another folder.
pub fn folder(video: &Path) -> PathBuf {
    let chosen = text_setting(FOLDER).map(PathBuf::from);
    let chosen = chosen.filter(|folder| folder.is_dir());
    chosen.unwrap_or_else(|| video.parent().unwrap_or(Path::new("/")).into())
}

pub fn choose_folder(folder: &Path) {
    set_text_setting(FOLDER, folder.to_str());
}

/// A name, with a smaller line below it.
fn two_lines(name: &str, detail: &str, color: &NSColor) -> Retained<NSMutableAttributedString> {
    let title = NSString::from_str(&format!("{name}\n{detail}"));
    let text =
        NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &title);
    let first = NSRange::new(0, name.encode_utf16().count());
    let all = NSRange::new(0, title.length());
    let second = NSRange::new(first.length, all.length - first.length);
    let paragraph = NSMutableParagraphStyle::new();
    paragraph.setAlignment(NSTextAlignment::Center);
    paragraph.setLineSpacing(2.0);
    // SAFETY: constants, and values of the types that they stand for.
    unsafe {
        let small = NSFont::monospacedDigitSystemFontOfSize_weight(11.0, NSFontWeightRegular);
        let large = NSFont::systemFontOfSize_weight(13.0, NSFontWeightMedium);
        text.addAttribute_value_range(NSParagraphStyleAttributeName, &paragraph, all);
        text.addAttribute_value_range(NSForegroundColorAttributeName, color, first);
        let faint = color.colorWithAlphaComponent(0.7);
        text.addAttribute_value_range(NSForegroundColorAttributeName, &faint, second);
        text.addAttribute_value_range(NSFontAttributeName, &large, first);
        text.addAttribute_value_range(NSFontAttributeName, &small, second);
    }
    text
}

/// Builds the panel for what is chosen now. `size_of` tells how large a video with this longer
/// side is. `target` implements `clickExport:`, `startExport:` and `chooseExportFolder:`.
pub fn build(
    export: &Export,
    size_of: impl Fn(Option<u32>) -> (u32, u32),
    video: &Path,
    target: &AnyObject,
    mtm: MainThreadMarker,
) -> Retained<NSView> {
    let tile = |name: &str, detail: Option<&str>, click: Click, columns: usize| {
        let width = (WIDTH - GAP * (columns - 1) as f64) / columns as f64;
        let height = if detail.is_some() { 52.0 } else { 38.0 };
        let size = NSSize::new(width, height);
        let button = text_button(name, size, target, sel!(clickExport:), mtm);
        button.setTag(tag(click));
        let is_chosen = export.is_chosen(click);
        let color = if is_chosen { white() } else { grey(0.92) };
        let back = if is_chosen { accent() } else { grey(0.19) };
        color_view(&button, &back, 10.0);
        button.setFont(Some(&NSFont::systemFontOfSize_weight(
            13.0,
            // SAFETY: a constant.
            unsafe { NSFontWeightMedium },
        )));
        button.setContentTintColor(Some(&color));
        if let Some(detail) = detail {
            button.setAttributedTitle(&two_lines(name, detail, &color));
        }
        let state = if is_chosen {
            t("selected")
        } else {
            t("not selected")
        };
        // SAFETY: text is a valid value.
        unsafe { button.setAccessibilityValue(Some(&NSString::from_str(state))) };
        button
    };
    let with_icon = |icon: &str, name: &str, click: Click| {
        let button = tile(name, None, click, 2);
        button.setImage(Some(&icon_symbol(icon, "")));
        button.setImagePosition(NSCellImagePosition::ImageLeading);
        button.setImageHugsTitle(true);
        button
    };
    let switch = |name: &str, width: f64, click: Click| {
        let (row, switch) = switch_row(name, width, mtm);
        switch.setTag(tag(click));
        switch.setState(export.is_chosen(click).into());
        // SAFETY: see above.
        unsafe {
            switch.setTarget(Some(target));
            switch.setAction(Some(sel!(clickExport:)));
        }
        row
    };

    let formats = grid(
        &[
            with_icon("film", "MP4", Click::Gif(false)),
            with_icon("photo.on.rectangle", "GIF", Click::Gif(true)),
        ],
        2,
        GAP,
        mtm,
    );
    let sizes: Vec<_> = export
        .sizes()
        .iter()
        .enumerate()
        .map(|(i, (name, long))| {
            let (width, height) = size_of(Some(*long));
            let detail = format!("{width} × {height}");
            tile(t(name), Some(&detail), Click::Size(i), 2)
        })
        .collect();
    let rates = export.rates();
    let rates: Vec<_> = rates
        .iter()
        .enumerate()
        .map(|(i, rate)| tile(&rate.to_string(), None, Click::Rate(i), 3))
        .collect();
    let size_name = label(t("Resolution"), 13.0, true, 0.95, mtm);
    let size_head = stack(
        &[
            &size_name,
            &spacer(mtm),
            &switch(t("Advanced"), 124.0, Click::Advanced),
        ],
        true,
        GAP,
        mtm,
    );
    size_head
        .widthAnchor()
        .constraintEqualToConstant(WIDTH)
        .setActive(true);
    let mut parts = vec![
        named(t("Format"), &formats, mtm),
        stack(&[&size_head, &grid(&sizes, 2, GAP, mtm)], false, 7.0, mtm),
        named(t("Frames per second"), &grid(&rates, 3, GAP, mtm), mtm),
    ];
    if export.is_advanced && export.is_gif {
        parts.push(switch(t("Repeat forever"), WIDTH, Click::Repeats));
    } else if export.is_advanced {
        let codecs = [
            tile("H.264", Some(t("Plays everywhere")), Click::Hevc(false), 2),
            tile("HEVC", Some(t("Smaller, faster")), Click::Hevc(true), 2),
        ];
        let (width, height) = size_of(None);
        let (width, height) = (width.to_string(), height.to_string());
        let original = fill(t("Size of the recording, {} × {}"), &[&width, &height]);
        parts.push(named(t("Compression"), &grid(&codecs, 2, GAP, mtm), mtm));
        parts.push(switch(&original, WIDTH, Click::Original));
    }

    let folder = folder(video);
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let place = label(&fill(t("Saved in {}"), &[&name]), 12.0, false, 0.6, mtm);
    place.setToolTip(folder.to_str().map(NSString::from_str).as_deref());
    place.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    place
        .widthAnchor()
        .constraintLessThanOrEqualToConstant(WIDTH - 90.0)
        .setActive(true);
    let change = text_button(
        t("Change…"),
        NSSize::new(74.0, 24.0),
        target,
        sel!(chooseExportFolder:),
        mtm,
    );
    let place = stack(&[&place, &spacer(mtm), &change], true, GAP, mtm);
    place
        .widthAnchor()
        .constraintEqualToConstant(WIDTH)
        .setActive(true);
    parts.push(place);

    let title = if export.is_gif {
        t("Export GIF")
    } else {
        t("Export Video")
    };
    let size = NSSize::new(WIDTH, 40.0);
    let start = text_button(title, size, target, sel!(startExport:), mtm);
    color_view(&start, &accent(), 10.0);
    start.setContentTintColor(Some(&white()));
    start.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
    start.setImage(Some(&icon_symbol("square.and.arrow.down", "")));
    start.setImagePosition(NSCellImagePosition::ImageLeading);
    start.setImageHugsTitle(true);
    start.setKeyEquivalent(ns_string!("\r"));

    let mut views: Vec<&NSView> = parts.iter().map(|part| -> &NSView { part }).collect();
    views.push(&start);
    let list = stack(&views, false, 16.0, mtm);
    let content = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, WIDTH)),
    );
    // The material of a popover lets a bright video shine through.
    color_view(&content, &grey(0.11), 0.0);
    pin(&list, &content, [MARGIN; 4]);
    content.setFrameSize(content.fittingSize());
    content
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_only_once_that_it_was_edited() {
        for (name, pattern, original) in [
            ("a", "{} edited", "a"),
            ("a edited", "{} edited", "a"),
            ("a edited 12", "{} edited", "a"),
            ("a 2", "{} edited", "a 2"),
            ("edited", "{} edited", "edited"),
            (" edited", "{} edited", " edited"),
            ("a（編集済み）", "{}（編集済み）", "a"),
        ] {
            assert_eq!(original_name(name, pattern), original, "{name}");
        }
    }

    #[test]
    fn each_format_keeps_its_own_choice() {
        let mut export = Export::default();
        for click in [
            Click::Size(3),
            Click::Rate(0),
            Click::Gif(true),
            Click::Size(0),
        ] {
            export.apply(click);
        }
        let gif = export.settings();
        assert_eq!((gif.long, gif.fps), (Some(640), 20));
        export.apply(Click::Gif(false));
        let video = export.settings();
        assert_eq!((video.long, video.fps), (Some(3840), 24));
    }

    #[test]
    fn every_control_has_its_own_tag() {
        for (i, click) in CLICKS.into_iter().enumerate() {
            assert_eq!(tag(click), i as isize);
        }
    }
}
