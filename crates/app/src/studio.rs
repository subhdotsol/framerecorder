//! The editor of one recording. It is shown in the window of the library, and nothing of it is kept
//! once the user goes back there.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use editor::cuts::{Cuts, Part};
use editor::export::{ExportSettings, Outcome};
use editor::find::{self, Found, Wanted};
use editor::log::Log;
use editor::marks::{Space, mark_at};
use editor::mix;
use editor::motion::suggest_zooms;
use editor::preview::Preview;
use editor::samples::Samples;
use editor::scene::{
    Align, Background, Caption, CaptionStyle, Cover, Entrance, Extra, Focus, Mark, Note, Scene,
    Shape, Sound, Zoom,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSAttributedString, NSNotification, NSObject, NSPoint, NSRect, NSRectEdge, NSRunLoop,
    NSRunLoopCommonModes, NSSize, NSString, NSURL, ns_string,
};
use objc2_quartz_core::{CADisplayLink, CATransaction};

use crate::app::{App, set_text_setting, text_setting};
use crate::controller::sentence;
use crate::crop::Crop;
use crate::export::{self, Export};
use crate::fonts;
use crate::home::{Made, color_view, label, pin};
use crate::lang::{self, fill, later, t};
use crate::library;
use crate::look;
use crate::panel::{clock, icon_symbol};
use crate::panels::{self, Choice, Contents, Panels};
use crate::rail::Rail;
use crate::shortcuts::{self, Action};
use crate::stage::Stage;
use crate::theme::{accent, grey, white};
use crate::tracks::{self, Tracks};
use crate::widgets::{icon_button, slider, small_symbol, spacer, stack, switch_row, text_button};

const MIN_SIZE: NSSize = NSSize::new(980.0, 620.0);
const RAIL: f64 = 40.0;
const MARGIN: f64 = 14.0;
const HEAD: f64 = 50.0;
/// Changes are written to disk once nothing has changed for this long.
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// Changes this close together are undone at once.
const STEP: Duration = Duration::from_millis(700);
const MAX_STEPS: usize = 100;
/// Length of a zoom that is added by hand.
const NEW_ZOOM: f64 = 3.0;
const NEW_NOTE: f64 = 3.0;
const NEW_CAPTION: f64 = 2.0;
/// The language that is spoken, like `de-DE`, or nothing for that of the Mac.
const SPOKEN: &str = "captionLanguage";
/// The width of the question what to look for.
const QUESTION: f64 = 300.0;
/// How far from a handle the pointer still takes hold of it.
const REACH: f64 = 11.0;
/// Music should not drown a voice.
const NEW_VOLUME: f64 = 0.6;
/// Points in the bars of a sound.
const WAVE: usize = 2000;
/// As many recordings as fit into a menu.
const RECENT: usize = 15;

const SHAPES: [(&str, Option<(u32, u32)>); 8] = [
    (later("Auto"), None),
    ("16:9", Some((16, 9))),
    ("9:16", Some((9, 16))),
    ("1:1", Some((1, 1))),
    ("4:3", Some((4, 3))),
    ("4:5", Some((4, 5))),
    ("16:10", Some((16, 10))),
    ("21:9", Some((21, 9))),
];
/// A menu item: its title, what it does, its key and what is held with it.
type Shortcut = (&'static str, Sel, String, NSEventModifierFlags);

/// What the user has clicked on in the timeline, by its number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Selection {
    #[default]
    Nothing,
    Zoom(usize),
    Part(usize),
    Caption(usize),
    Note(usize),
    /// An arrow, a picture or a mask.
    Mark(usize),
    Sound(usize),
}

/// A drag on the video.
pub enum Drag {
    /// Of a text, by its number and how far its middle is from the pointer.
    Note(usize, [f32; 2]),
    Mark {
        number: usize,
        /// As it was when the drag began.
        before: Shape,
        handle: Option<usize>,
        from: [f32; 2],
        space: Space,
    },
}

#[derive(Default)]
struct History {
    undo: Vec<Scene>,
    redo: Vec<Scene>,
    last: Option<Instant>,
}

pub struct Ivars {
    /// What finishes in the background is only for the editor that asked for it.
    id: u64,
    video: PathBuf,
    scene: RefCell<Scene>,
    history: RefCell<History>,
    preview: RefCell<Preview>,
    selection: Cell<Selection>,
    tab: Cell<usize>,
    is_cropping: Cell<bool>,
    /// The caption on screen, by its number.
    caption: Cell<Option<usize>>,
    /// Counts changes, to save only after the last one.
    changes: Cell<u64>,
    is_saved: Cell<bool>,
    /// Stops the export that is running.
    export: RefCell<Option<Arc<AtomicBool>>>,
    exported: RefCell<Option<PathBuf>>,
    is_listening: Cell<bool>,
    /// Stops the search for something in the video.
    search: RefCell<Option<Arc<AtomicBool>>>,
    /// What is chosen in the export options.
    choice: RefCell<Export>,
    /// The tenth of a second that is shown, and whether the video plays.
    shown: Cell<Option<(u64, bool)>>,
    views: OnceCell<Views>,
    link: OnceCell<Retained<CADisplayLink>>,
}

struct Views {
    window: Retained<NSWindow>,
    stage: Retained<Stage>,
    crop: Retained<Crop>,
    tracks: Retained<Tracks>,
    panels: Panels,
    /// Holds the page of the panels that is shown.
    side: Retained<NSView>,
    rail: Retained<Rail>,
    shape: Retained<NSPopUpButton>,
    crop_button: Retained<NSButton>,
    /// Only there while cropping.
    whole: Retained<NSButton>,
    play: Retained<NSButton>,
    time: Retained<NSTextField>,
    length: Retained<NSTextField>,
    remove: Retained<NSButton>,
    /// How far the timeline is zoomed in.
    scale: Retained<NSSlider>,
    undo: Retained<NSButton>,
    redo: Retained<NSButton>,
    message: Retained<NSTextField>,
    progress: Retained<NSProgressIndicator>,
    export: Retained<NSButton>,
    /// The export options, below the button.
    options: Retained<NSPopover>,
    cancel: Retained<NSButton>,
    reveal: Retained<NSButton>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderStudio"]
    #[ivars = Ivars]
    pub struct Studio;

    unsafe impl NSObjectProtocol for Studio {}

    unsafe impl NSWindowDelegate for Studio {
        #[unsafe(method(windowDidResize:))]
        fn did_resize(&self, _: &NSNotification) {
            self.fit();
        }

        #[unsafe(method(windowDidChangeBackingProperties:))]
        fn did_change_screen(&self, _: &NSNotification) {
            self.fit();
        }

        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self, _: &NSWindow) -> bool {
            self.may_close()
        }

        #[unsafe(method(windowWillClose:))]
        fn will_close(&self, _: &NSNotification) {
            // Later, because the window still needs its content.
            crate::app::on_main(App::close_editor);
        }
    }

    unsafe impl NSControlTextEditingDelegate for Studio {
        // The video shows a text while it is typed.
        #[unsafe(method(controlTextDidChange:))]
        fn text_did_change(&self, _: &NSNotification) {
            let text = self.panels(|panels| panels.note.stringValue().to_string());
            if let (Selection::Note(number), Some(text)) = (self.selection(), text) {
                self.change(|scene| scene.notes[number].text = text);
            }
        }
    }

    unsafe impl NSTextFieldDelegate for Studio {}

    unsafe impl NSMenuItemValidation for Studio {
        // While a text is typed, a key without Command is a letter and not a shortcut.
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            let held = NSEventModifierFlags::Command | NSEventModifierFlags::Control;
            let is_letter = !item.keyEquivalent().is_empty()
                && !item.keyEquivalentModifierMask().intersects(held);
            !(is_letter && self.is_typing())
        }
    }

    impl Studio {
        /// Runs for each refresh of the screen, but only while there is something to draw.
        #[unsafe(method(tick:))]
        fn tick(&self, link: &CADisplayLink) {
            let is_busy = {
                let mut preview = self.ivars().preview.borrow_mut();
                let _ = preview.tick();
                preview.is_busy()
            };
            link.setPaused(!is_busy);
            self.show_time();
            // The video may have zoomed.
            self.show_handles();
        }

        #[unsafe(method(togglePlay:))]
        fn toggle_play(&self, _: Option<&AnyObject>) {
            {
                let mut preview = self.ivars().preview.borrow_mut();
                if preview.is_playing() {
                    preview.pause();
                } else {
                    preview.play();
                }
            }
            self.wake();
        }

        #[unsafe(method(goToStart:))]
        fn go_to_start(&self, _: Option<&AnyObject>) {
            self.go_to(0.0);
        }

        #[unsafe(method(goToEnd:))]
        fn go_to_end(&self, _: Option<&AnyObject>) {
            self.go_to(self.length());
        }

        #[unsafe(method(chooseTab:))]
        fn choose_tab(&self, button: &NSButton) {
            self.ivars().tab.set(button.tag() as usize);
            // A selected zoom would show its own panel.
            self.select(Selection::Nothing);
        }

        #[unsafe(method(changeValue:))]
        fn change_value(&self, control: &NSControl) {
            let value = self.panels(|panels| {
                panels.values.get(control.tag() as usize).map(|(value, _)| *value)
            });
            if let Some(value) = value.flatten() {
                let (selection, number) = (self.selection(), control.doubleValue());
                self.change_selected(|scene| value.write(scene, selection, number));
            }
        }

        #[unsafe(method(choose:))]
        fn choose(&self, button: &NSButton) {
            let choice = self.panels(|panels| {
                let choices = panels.choices.borrow();
                choices.get(button.tag() as usize).map(|(choice, _)| choice.clone())
            });
            if let Some(choice) = choice.flatten() {
                let selection = self.selection();
                self.change_selected(|scene| choice.apply(scene, selection));
            }
        }

        #[unsafe(method(pickColor:))]
        fn pick_color(&self, well: &NSColorWell) {
            let Some(color) = panels::color_of(well) else {
                return;
            };
            let selection = self.selection();
            self.change(|scene| match well.tag() {
                panels::NOTE_WELL => Choice::NoteColor(color).apply(scene, selection),
                panels::MARK_WELL => Choice::MarkColor(color).apply(scene, selection),
                panels::CAPTION_WELL => scene.caption_look.color = color,
                button => {
                    let button = panels::CLICK_WELLS[button as usize];
                    Choice::ClickColor(button, color).apply(scene, selection);
                }
            });
        }

        /// Shows how the clicks of another button look.
        #[unsafe(method(chooseButton:))]
        fn choose_button(&self, button: &NSButton) {
            let scene = self.scene();
            self.panels(|panels| panels.show_button(button.tag() as usize, &scene));
        }

        /// The menu of all fonts. Its button says what the font is for.
        #[unsafe(method(showFonts:))]
        fn show_fonts(&self, button: &NSButton) {
            let mtm = self.mtm();
            let menu = NSMenu::new(mtm);
            let own = self.font_of(button.tag());
            let add = |title: &str, family: Option<&str>, action| {
                let item = self.plain_item(&menu, title, action);
                item.setTag(button.tag());
                if let Some(family) = family {
                    // SAFETY: any object can be represented.
                    unsafe { item.setRepresentedObject(Some(&NSString::from_str(family))) };
                }
                if action == sel!(chooseFont:) && own.as_deref() == family {
                    item.setState(NSControlStateValueOn);
                }
            };
            add(t("From the style"), None, sel!(chooseFont:));
            add(t("Add a Font File…"), None, sel!(addFont:));
            add(t("Find More Fonts…"), None, sel!(findFonts:));
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            for family in fonts::families(mtm) {
                add(&family, Some(&family), sel!(chooseFont:));
            }
            menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::ZERO, Some(button));
        }

        #[unsafe(method(chooseFont:))]
        fn choose_font(&self, item: &NSMenuItem) {
            let family = item.representedObject();
            let family = family.and_then(|family| family.downcast::<NSString>().ok());
            self.set_font(item.tag(), family.map(|family| family.to_string()));
        }

        #[unsafe(method(addFont:))]
        fn add_font(&self, item: &NSMenuItem) {
            for file in self.choose_files(t("Choose font files.")) {
                match fonts::add(&file) {
                    Ok(family) => self.set_font(item.tag(), Some(family)),
                    Err(error) => self.say(&sentence(&error.to_string())),
                }
            }
        }

        #[unsafe(method(findFonts:))]
        fn find_fonts(&self, _: Option<&AnyObject>) {
            crate::app::open_settings_page(fonts::MORE);
        }

        #[unsafe(method(showLanguages:))]
        fn show_languages(&self, button: &NSButton) {
            let menu = NSMenu::new(self.mtm());
            let own = text_setting(SPOKEN);
            let add = |name: &str, code: Option<&str>| {
                let item = self.plain_item(&menu, name, sel!(chooseLanguage:));
                if let Some(code) = code {
                    // SAFETY: any object can be represented.
                    unsafe { item.setRepresentedObject(Some(&NSString::from_str(code))) };
                }
                if own.as_deref() == code {
                    item.setState(NSControlStateValueOn);
                }
            };
            add(t("Language of this Mac"), None);
            let codes = editor::captions::languages().into_iter();
            let mut languages: Vec<_> = codes.map(|code| (lang::name_of(&code), code)).collect();
            languages.sort();
            for (name, code) in &languages {
                add(name, Some(code));
            }
            menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::ZERO, Some(button));
        }

        #[unsafe(method(chooseLanguage:))]
        fn choose_language(&self, item: &NSMenuItem) {
            let code = item.representedObject();
            let code = code.and_then(|code| code.downcast::<NSString>().ok());
            set_text_setting(SPOKEN, code.map(|code| code.to_string()).as_deref());
            self.show_values();
        }

        /// Shows another video in the place of the camera.
        #[unsafe(method(chooseCameraVideo:))]
        fn choose_camera_video(&self, _: Option<&AnyObject>) {
            let files = self.choose_files(t("Choose the video to show as the camera."));
            let Some(file) = files.into_iter().next() else {
                return;
            };
            if media::video_length(&file).is_none() {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                return self.say(&fill(t("{} is not a video that can be played."), &[&name]));
            }
            self.change(|scene| {
                scene.facecam.file = Some(file);
                scene.facecam.is_shown = true;
            });
        }

        #[unsafe(method(removeCameraVideo:))]
        fn remove_camera_video(&self, _: Option<&AnyObject>) {
            self.change(|scene| scene.facecam.file = None);
        }

        /// Lets the selected mask follow what is below it now.
        #[unsafe(method(followSelected:))]
        fn follow_selected(&self, _: Option<&AnyObject>) {
            let Selection::Mark(number) = self.selection() else {
                return;
            };
            let mark = self.scene().marks[number].clone();
            let now = self.cuts().to_recording(self.time());
            if !mark.is_shown(now) {
                return self.say(t("Move the red line to where the mask is on the right place."));
            }
            let Shape::Mask { area, .. } = mark.shape.at(now) else {
                return;
            };
            let (video, start, length) = self.video_at(now);
            let range = ((mark.start - start).max(0.0), (mark.end - start).min(length));
            self.search(
                move |progress| find::follow(&video, now - start, area, range, progress),
                move |studio, found| studio.take_track(&mark, found, start),
            );
        }

        #[unsafe(method(stopFollowing:))]
        fn stop_following(&self, _: Option<&AnyObject>) {
            let Selection::Mark(number) = self.selection() else {
                return;
            };
            let now = self.cuts().to_recording(self.time());
            self.change(|scene| {
                let mark = &mut scene.marks[number];
                mark.shape = mark.shape.at(now);
                if let Shape::Mask { track, .. } = &mut mark.shape {
                    *track = Arc::default();
                }
            });
        }

        /// Asks what to look for, and puts a mask on everything that is found.
        #[unsafe(method(findPrivateData:))]
        fn find_private_data(&self, _: Option<&AnyObject>) {
            let Some(wanted) = self.ask_wanted() else {
                return;
            };
            let sources = self.ivars().preview.borrow().reel().sources().to_vec();
            self.search(
                move |progress| {
                    let count = sources.len() as f32;
                    let mut all = Vec::new();
                    for (i, source) in sources.iter().enumerate() {
                        let own = |part: f32| progress((i as f32 + part) / count);
                        let Some(found) = find::find(&source.path, &wanted, own)? else {
                            return Ok(None);
                        };
                        // On the reel, all videos are one after the other.
                        all.extend(found.into_iter().map(|found| found.later(source.start)));
                    }
                    Ok(Some(all))
                },
                Self::take_masks,
            );
        }

        #[unsafe(method(chooseShape:))]
        fn choose_shape(&self, choice: &NSPopUpButton) {
            let shape = SHAPES.get(choice.indexOfSelectedItem().max(0) as usize);
            if let Some((_, shape)) = shape {
                self.change(|scene| scene.aspect = *shape);
            }
        }

        #[unsafe(method(chooseImage:))]
        fn choose_image(&self, _: Option<&AnyObject>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            panel.setPrompt(Some(&NSString::from_str(t("Use"))));
            panel.setMessage(Some(&NSString::from_str(t("Choose a picture for the background."))));
            if panel.runModal() != NSModalResponseOK {
                return;
            }
            let Some(file) = panel.URL().and_then(|url| url.to_file_path()) else {
                return;
            };
            match library::add_wallpaper(&file) {
                Ok(file) => {
                    self.panels(|panels| panels.fill_pictures(self, Samples::new().as_ref()));
                    self.change(|scene| scene.background = Background::Image(file));
                }
                Err(error) => self.say(&sentence(&error.to_string())),
            }
        }

        /// Starts to crop, or takes over the crop.
        #[unsafe(method(toggleCrop:))]
        fn toggle_crop(&self, _: Option<&AnyObject>) {
            let Some(views) = self.ivars().views.get() else {
                return;
            };
            let was_cropping = self.ivars().is_cropping.get();
            let part = views.crop.part();
            self.ivars().is_cropping.set(!was_cropping);
            if was_cropping {
                let old = self.ivars().scene.borrow().crop;
                self.change(|scene| scene.crop = part);
                if old == part {
                    self.scene_shown();
                }
            } else {
                self.ivars().preview.borrow_mut().pause();
                self.scene_shown();
                let crop = self.ivars().scene.borrow().crop;
                views.crop.place(self.ivars().preview.borrow().layer.frame(), crop);
            }
            self.show_values();
        }

        #[unsafe(method(cropNothing:))]
        fn crop_nothing(&self, _: Option<&AnyObject>) {
            if let Some(views) = self.ivars().views.get() {
                views.crop.place(views.crop.frame(), [0.0, 0.0, 1.0, 1.0]);
            }
        }

        #[unsafe(method(addZoom:))]
        fn add_zoom(&self, _: Option<&AnyObject>) {
            // In the time of the recording, like all zooms.
            let now = self.cuts().to_recording(self.time());
            let mut zooms = self.zooms();
            let place = zooms.partition_point(|zoom| zoom.start <= now);
            let from = place.checked_sub(1).map_or(0.0, |i| zooms[i].end).max(now);
            let end = self.cuts().source_of(now).1;
            let to = zooms.get(place).map_or(end, |next| next.start.min(end));
            let to = to.min(from + NEW_ZOOM);
            if to - from < 0.5 {
                return self.say(t("There is no room for a zoom here."));
            }
            zooms.insert(
                place,
                Zoom {
                    start: from,
                    end: to,
                    level: 1.8,
                    focus: Focus::Pointer,
                },
            );
            self.set_zooms(zooms);
            self.select(Selection::Zoom(place));
        }

        #[unsafe(method(splitVideo:))]
        fn split(&self, _: Option<&AnyObject>) {
            let mut cuts = self.cuts();
            if cuts.split(self.time()) {
                self.set_cuts(&cuts);
            } else {
                self.say(t("Move the red line to where you want to split."));
            }
        }

        /// Leaves out what is before the red line in its clip.
        #[unsafe(method(trimStart:))]
        fn trim_start(&self, _: Option<&AnyObject>) {
            self.trim_here(true);
        }

        #[unsafe(method(trimEnd:))]
        fn trim_end(&self, _: Option<&AnyObject>) {
            self.trim_here(false);
        }

        #[unsafe(method(duplicateSelected:))]
        fn duplicate_selected(&self, _: Option<&AnyObject>) {
            match self.selection() {
                Selection::Part(number) => {
                    let mut cuts = self.cuts();
                    cuts.duplicate(number);
                    self.set_cuts(&cuts);
                    self.select(Selection::Part(number + 1));
                }
                Selection::Note(number) => {
                    let mut note = self.scene().notes[number].clone();
                    // A little lower, so that it can be seen.
                    note.place[1] = (note.place[1] + 0.1).min(0.95);
                    self.add_note(note);
                }
                Selection::Mark(number) => {
                    let mark = self.scene().marks[number].clone();
                    let space = self.ivars().preview.borrow().space();
                    // A little lower, so that it can be seen.
                    let shape = mark.shape.dragged(None, [0.0, 0.0], [0.02, 0.05], &space);
                    self.add_mark(Mark { shape, ..mark });
                }
                Selection::Zoom(_)
                | Selection::Caption(_)
                | Selection::Sound(_)
                | Selection::Nothing => {
                    self.say(t("Choose a clip, a text, an arrow, a picture or a mask to duplicate."));
                }
            }
        }

        /// The menu of everything that can be added.
        #[unsafe(method(showAdd:))]
        fn show_add(&self, button: &NSButton) {
            let mtm = self.mtm();
            let menu = NSMenu::new(mtm);
            let clips = NSMenu::new(mtm);
            let own = &self.ivars().video;
            let recordings = library::list().unwrap_or_default().into_iter();
            for entry in recordings.filter(|entry| entry.video != *own).take(RECENT) {
                let item = self.menu_item(&clips, &entry.name, sel!(addRecording:), "film");
                let path = NSString::from_str(&entry.video.to_string_lossy());
                // SAFETY: any object can be represented.
                unsafe { item.setRepresentedObject(Some(&path)) };
            }
            if clips.numberOfItems() > 0 {
                let icon = "film.stack";
                let item = self.menu_item(&menu, t("Clip from the Library"), sel!(showAdd:), icon);
                item.setSubmenu(Some(&clips));
            }
            self.menu_item(&menu, t("Clip from This Mac…"), sel!(addVideo:), "folder");
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            self.menu_item(&menu, t("Text"), sel!(addText:), "textformat");
            self.menu_item(&menu, t("Caption"), sel!(addCaption:), "captions.bubble");
            self.menu_item(&menu, t("Arrow"), sel!(addArrow:), "arrow.up.right");
            self.menu_item(&menu, t("Picture…"), sel!(addPicture:), "photo");
            self.menu_item(&menu, t("Blur or Mask"), sel!(addMask:), "eye.slash");
            let icon = "person.badge.shield.checkmark";
            self.menu_item(&menu, t("Hide Private Data…"), sel!(findPrivateData:), icon);
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            self.menu_item(&menu, t("Music or Sound…"), sel!(addSound:), "music.note");
            let at = NSPoint::new(0.0, button.bounds().size.height + 6.0);
            menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(button));
        }

        #[unsafe(method(addRecording:))]
        fn add_recording(&self, item: &NSMenuItem) {
            let path = item.representedObject();
            if let Some(path) = path.and_then(|path| path.downcast::<NSString>().ok()) {
                self.add_clip(Path::new(&path.to_string()));
            }
        }

        #[unsafe(method(addVideo:))]
        fn add_video(&self, _: Option<&AnyObject>) {
            for file in self.choose_files(t("Choose videos to add at the end.")) {
                self.add_clip(&file);
            }
        }

        #[unsafe(method(addSound:))]
        fn add_sound(&self, _: Option<&AnyObject>) {
            for file in self.choose_files(t("Choose music or other sounds.")) {
                self.add_sound_file(file);
            }
        }

        #[unsafe(method(addText:))]
        fn add_text(&self, _: Option<&AnyObject>) {
            let (start, end) = self.moment(NEW_NOTE);
            self.add_note(Note {
                start,
                end,
                text: t("Your text").into(),
                place: [0.5, 0.2],
                size: 2.0,
                color: [1.0; 3],
                style: CaptionStyle::Minimal,
                font: None,
                bold: false,
                italic: false,
                underlined: false,
                align: Align::Center,
                entrance: Entrance::Fade,
            });
            // The user wants to write something else right away.
            if let Some(views) = self.ivars().views.get() {
                views.window.makeFirstResponder(Some(&views.panels.note));
            }
        }

        #[unsafe(method(addCaption:))]
        fn add_caption(&self, _: Option<&AnyObject>) {
            let now = self.cuts().to_recording(self.time());
            let captions = self.scene().captions;
            let place = captions.partition_point(|caption| caption.start <= now);
            let from = place.checked_sub(1).map_or(0.0, |i| captions[i].end).max(now);
            let end = self.cuts().source_of(now).1;
            let to = captions.get(place).map_or(end, |next| next.start.min(end));
            let to = to.min(from + NEW_CAPTION);
            if to - from < 0.3 {
                return self.say(t("There already is a caption here."));
            }
            self.change(|scene| {
                scene.captions.insert(
                    place,
                    Caption {
                        start: from,
                        end: to,
                        text: t("Your text").into(),
                        words: Vec::new(),
                    },
                );
                scene.caption_look.are_shown = true;
            });
            self.select(Selection::Caption(place));
            self.go_to(self.cuts().to_video(from + 0.05));
            if let Some(views) = self.ivars().views.get() {
                views.window.makeFirstResponder(Some(&views.panels.caption));
            }
        }

        #[unsafe(method(addArrow:))]
        fn add_arrow(&self, _: Option<&AnyObject>) {
            let space = self.ivars().preview.borrow().space();
            let shape = Shape::Arrow {
                from: space.to_recording([0.34, 0.68]),
                to: space.to_recording([0.5, 0.5]),
                width: 2.0,
                color: [0.96, 0.30, 0.30],
            };
            let (start, end) = self.moment(NEW_NOTE);
            self.add_mark(Mark { start, end, shape });
        }

        #[unsafe(method(addPicture:))]
        fn add_picture(&self, _: Option<&AnyObject>) {
            for file in self.choose_files(t("Choose pictures to put on the video.")) {
                self.add_picture_file(file);
            }
        }

        /// Hides something in all of the video that the red line is in. A secret may have been visible
        /// before that line, and a mask that is too long does less harm than one that is too short.
        #[unsafe(method(addMask:))]
        fn add_mask(&self, _: Option<&AnyObject>) {
            let space = self.ivars().preview.borrow().space();
            let from = space.to_recording([0.35, 0.42]).map(|at| at.clamp(0.0, 0.9));
            let to = space.to_recording([0.65, 0.58]);
            let side = |i: usize| (to[i] - from[i]).clamp(0.02, 1.0 - from[i]);
            let shape = Shape::Mask {
                area: [from[0], from[1], side(0), side(1)],
                cover: Cover::Blur,
                strength: 0.4,
                color: [0.0; 3],
                roundness: 0.1,
                track: Arc::default(),
            };
            let now = self.cuts().to_recording(self.time());
            let (start, end) = self.cuts().source_of(now);
            self.change(|scene| scene.marks.push(Mark { start, end, shape }));
            self.select(Selection::Mark(self.scene().marks.len() - 1));
        }

        #[unsafe(method(changeNote:))]
        fn change_note(&self, _: Option<&AnyObject>) {
            // The text itself was taken over while it was typed. The shortcuts work again.
            if let Some(views) = self.ivars().views.get() {
                views.window.makeFirstResponder(None);
            }
        }

        #[unsafe(method(zoomTimeline:))]
        fn zoom_timeline(&self, slider: &NSSlider) {
            if let Some(views) = self.ivars().views.get() {
                views.tracks.set_zoom_part(self, slider.doubleValue());
            }
        }

        #[unsafe(method(removeSelected:))]
        fn remove_selected(&self, _: Option<&AnyObject>) {
            match self.selection() {
                Selection::Zoom(number) => {
                    let mut zooms = self.zooms();
                    if number < zooms.len() {
                        zooms.remove(number);
                        self.set_zooms(zooms);
                    }
                }
                Selection::Part(number) => {
                    let mut cuts = self.cuts();
                    if !cuts.remove(number) {
                        return self.say(t("Split the video first. The last clip always stays."));
                    }
                    self.set_cuts(&cuts);
                }
                Selection::Caption(number) => self.change(|scene| {
                    scene.captions.remove(number);
                }),
                Selection::Note(number) => self.change(|scene| {
                    scene.notes.remove(number);
                }),
                Selection::Mark(number) => self.change(|scene| {
                    scene.marks.remove(number);
                }),
                Selection::Sound(number) => self.change(|scene| {
                    scene.sounds.remove(number);
                }),
                Selection::Nothing => return,
            }
            self.select(Selection::Nothing);
        }

        #[unsafe(method(suggestZooms:))]
        fn suggest(&self, _: Option<&AnyObject>) {
            let zooms = {
                let preview = self.ivars().preview.borrow();
                let sources = preview.reel().sources().iter();
                let zooms = sources.flat_map(|source| {
                    automatic_zooms(&source.path, source.length, source.start, true)
                });
                zooms.collect::<Vec<_>>()
            };
            if zooms.is_empty() {
                return self.say(t("There are no clicks in this recording to zoom to."));
            }
            self.set_zooms(zooms);
            self.select(Selection::Nothing);
        }

        /// The look for all new recordings.
        #[unsafe(method(keepLook:))]
        fn keep_look(&self, _: Option<&AnyObject>) {
            let result = look::keep(&self.ivars().scene.borrow());
            self.say(&match result {
                Ok(()) => t("New recordings will look like this one.").into(),
                Err(error) => sentence(&error.to_string()),
            });
        }

        #[unsafe(method(applyLook:))]
        fn apply_look(&self, _: Option<&AnyObject>) {
            let look = look::kept().unwrap_or_default();
            self.change(|scene| look::apply(&look, scene));
        }

        #[unsafe(method(resetLook:))]
        fn reset_look(&self, _: Option<&AnyObject>) {
            self.change(|scene| look::apply(&Scene::default(), scene));
        }

        #[unsafe(method(showLooks:))]
        fn show_looks(&self, button: &NSButton) {
            let menu = NSMenu::new(self.mtm());
            for (title, action) in [
                (t("Use This Look for New Recordings"), sel!(keepLook:)),
                (t("Apply My Saved Look"), sel!(applyLook:)),
                (t("Back to the Standard Look"), sel!(resetLook:)),
            ] {
                // SAFETY: `self` implements all of these, and nothing uses it once it is gone.
                unsafe {
                    let title = NSString::from_str(title);
                    let item = menu.addItemWithTitle_action_keyEquivalent(
                        &title,
                        Some(action),
                        ns_string!(""),
                    );
                    item.setTarget(Some(self));
                }
            }
            let at = NSPoint::new(button.bounds().size.width + 6.0, 0.0);
            menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(button));
        }

        #[unsafe(method(changeCaption:))]
        fn change_caption(&self, field: &NSTextField) {
            let text = field.stringValue().to_string();
            let text = text.trim();
            if let Some(number) = self.ivars().caption.get()
                && !text.is_empty()
            {
                self.change(|scene| {
                    if let Some(caption) = scene.captions.get_mut(number) {
                        caption.text = text.into();
                    }
                });
            }
        }

        #[unsafe(method(removeCaption:))]
        fn remove_caption(&self, _: Option<&AnyObject>) {
            if let Some(number) = self.ivars().caption.get() {
                self.change(|scene| {
                    if number < scene.captions.len() {
                        scene.captions.remove(number);
                    }
                });
            }
        }

        /// Writes the captions as a file that other programs and websites understand.
        #[unsafe(method(saveCaptions:))]
        fn save_captions(&self, _: Option<&AnyObject>) {
            let panel = NSSavePanel::savePanel(self.mtm());
            panel.setNameFieldStringValue(&NSString::from_str(&format!("{}.srt", self.name())));
            if panel.runModal() != NSModalResponseOK {
                return;
            }
            let text = editor::captions::srt(&self.ivars().scene.borrow().captions, &self.cuts());
            let file = panel.URL().and_then(|url| url.to_file_path());
            let result = file.map(|file| std::fs::write(file, text));
            if let Some(Err(error)) = result {
                self.say(&sentence(&error.to_string()));
            }
        }

        #[unsafe(method(undoChange:))]
        fn undo(&self, _: Option<&AnyObject>) {
            self.travel(|history, now| {
                let old = history.undo.pop()?;
                history.redo.push(now);
                Some(old)
            });
        }

        #[unsafe(method(redoChange:))]
        fn redo(&self, _: Option<&AnyObject>) {
            self.travel(|history, now| {
                let new = history.redo.pop()?;
                history.undo.push(now);
                Some(new)
            });
        }

        #[unsafe(method(makeCaptions:))]
        fn make_captions(&self, _: Option<&AnyObject>) {
            if self.ivars().is_listening.replace(true) {
                return;
            }
            self.say(t("Listening…"));
            self.show_values();
            let (id, video) = (self.id(), self.ivars().video.clone());
            let language = text_setting(SPOKEN);
            std::thread::spawn(move || {
                let result = editor::captions::transcribe(&video, language.as_deref());
                on_main(id, move |studio| {
                    studio.ivars().is_listening.set(false);
                    match result {
                        Ok(captions) if captions.is_empty() => {
                            studio.say(t("Nobody speaks in this recording."));
                        }
                        Ok(captions) => {
                            let count = captions.len().to_string();
                            studio.say(&fill(t("Added {} captions."), &[&count]));
                            studio.change(|scene| {
                                scene.captions = captions;
                                scene.caption_look.are_shown = true;
                            });
                        }
                        Err(reason) => studio.say(&sentence(&reason)),
                    }
                    studio.show_values();
                });
            });
        }

        #[unsafe(method(exportVideo:))]
        fn export(&self, _: Option<&AnyObject>) {
            if self.ivars().export.borrow().is_none() {
                self.ask_export();
            }
        }

        #[unsafe(method(clickExport:))]
        fn click_export(&self, control: &NSControl) {
            self.ivars().choice.borrow_mut().click(control.tag());
            // Later, because the control is replaced.
            on_main(self.id(), Self::fill_options);
        }

        #[unsafe(method(startExport:))]
        fn begin_export(&self, _: Option<&AnyObject>) {
            if let Some(views) = self.ivars().views.get() {
                views.options.close();
            }
            let (to, settings) = {
                let choice = self.ivars().choice.borrow();
                (choice.file(&self.ivars().video), choice.settings())
            };
            self.start_export(to, settings);
        }

        #[unsafe(method(chooseExportFolder:))]
        fn choose_export_folder(&self, _: Option<&AnyObject>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            panel.setCanChooseFiles(false);
            panel.setCanChooseDirectories(true);
            panel.setCanCreateDirectories(true);
            panel.setMessage(Some(&NSString::from_str(t("Choose where exports are saved."))));
            panel.setPrompt(Some(&NSString::from_str(t("Choose"))));
            panel.setDirectoryURL(NSURL::from_directory_path(export::folder(&self.ivars().video)).as_deref());
            if panel.runModal() == NSModalResponseOK
                && let Some(folder) = panel.URL().and_then(|url| url.to_file_path())
            {
                export::choose_folder(&folder);
            }
            // The options close when another window opens.
            if self.ivars().views.get().is_some_and(|views| !views.options.isShown()) {
                self.ask_export();
            } else {
                self.fill_options();
            }
        }

        #[unsafe(method(cancelExport:))]
        fn cancel_export(&self, _: Option<&AnyObject>) {
            if let Some(stop) = &*self.ivars().export.borrow() {
                stop.store(true, Ordering::Relaxed);
            }
        }

        #[unsafe(method(revealExport:))]
        fn reveal_export(&self, _: Option<&AnyObject>) {
            let exported = self.ivars().exported.borrow();
            if let Some(url) = exported.as_ref().and_then(NSURL::from_file_path) {
                NSWorkspace::sharedWorkspace()
                    .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
            }
        }
    }
);

/// Runs `action` with the editor, if it is open.
pub fn with<T>(action: impl FnOnce(&Studio) -> T) -> Option<T> {
    let studio = crate::app::with(App::studio)??;
    Some(action(&studio))
}

/// Runs `action` on the main thread, soon, unless the editor with this ID was closed.
pub fn on_main(id: u64, action: impl FnOnce(&Studio) + Send + 'static) {
    DispatchQueue::main().exec_async(move || with_id(id, action));
}

fn with_id(id: u64, action: impl FnOnce(&Studio)) {
    with(|studio| {
        if studio.id() == id {
            action(studio);
        }
    });
}

/// Zooms to the places that were marked in a video that starts at `start` on the reel, and to its
/// clicks if `with_clicks`.
fn automatic_zooms(video: &Path, length: f64, start: f64, with_clicks: bool) -> Vec<Zoom> {
    // Without a pointer log there is nothing to zoom to, which is fine.
    let zooms = Log::read(video).map_or_else(
        |_| Vec::new(),
        |log| suggest_zooms(&log, length, with_clicks),
    );
    let zooms = zooms.into_iter().map(|zoom| Zoom {
        start: start + zoom.start,
        end: start + zoom.end,
        ..zoom
    });
    zooms.collect()
}

/// A mask on something that was found.
fn new_mask(found: Found, cover: Cover, strength: f32) -> Shape {
    Shape::Mask {
        area: found.track[0].area,
        cover,
        strength,
        color: [0.0; 3],
        // Round corners would leave something of it.
        roundness: 0.0,
        track: Arc::new(found.track),
    }
}

impl Studio {
    /// Opens `video` with its saved look, or with automatic zooms the first time.
    pub fn open(video: &Path, mtm: MainThreadMarker) -> Result<Retained<Self>, String> {
        let length = media::video_length(video).ok_or(t("this recording cannot be played"))?;
        let length = length.as_secs_f64();
        // Saved again only after a change, so a file that cannot be read is not lost by looking.
        let scene = match Scene::load(video) {
            Ok(Some(scene)) => scene,
            Ok(None) => {
                let mut scene = look::kept().unwrap_or_default();
                scene.zooms = automatic_zooms(video, length, 0.0, look::adds_zooms());
                look::set_movement(&mut scene);
                scene
            }
            Err(error) => {
                let reason = error.to_string();
                return Err(fill(t("the saved changes cannot be read: {}"), &[&reason]));
            }
        };
        let preview = Preview::open(video, scene.clone(), mtm)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let this = Self::alloc(mtm).set_ivars(Ivars {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            video: video.into(),
            scene: RefCell::new(scene),
            history: RefCell::default(),
            preview: RefCell::new(preview),
            selection: Cell::default(),
            tab: Cell::default(),
            is_cropping: Cell::default(),
            caption: Cell::default(),
            changes: Cell::default(),
            is_saved: Cell::new(true),
            export: RefCell::default(),
            exported: RefCell::default(),
            is_listening: Cell::default(),
            search: RefCell::default(),
            choice: RefCell::new(Export::load()),
            shown: Cell::default(),
            views: OnceCell::new(),
            link: OnceCell::new(),
        });
        // SAFETY: `init` of NSObject.
        Ok(unsafe { msg_send![super(this), init] })
    }

    pub fn id(&self) -> u64 {
        self.ivars().id
    }

    pub fn video(&self) -> &Path {
        &self.ivars().video
    }

    /// Seconds of the finished video.
    pub fn length(&self) -> f64 {
        self.ivars().preview.borrow().length()
    }

    pub fn scene(&self) -> Scene {
        self.ivars().scene.borrow().clone()
    }

    /// The video on the reel that holds a moment: its number, its start and its length.
    pub fn source_at(&self, moment: f64) -> (usize, f64, f64) {
        let preview = self.ivars().preview.borrow();
        let reel = preview.reel();
        let source = reel.at(moment);
        let number = reel
            .sources()
            .iter()
            .position(|other| other.start == source.start);
        (number.unwrap_or_default(), source.start, source.length)
    }

    pub fn cuts(&self) -> Cuts {
        self.ivars().preview.borrow().cuts().clone()
    }

    pub fn set_cuts(&self, cuts: &Cuts) {
        self.change(|scene| scene.parts = cuts.parts().to_vec());
    }

    fn panels<T>(&self, action: impl FnOnce(&Panels) -> T) -> Option<T> {
        self.ivars().views.get().map(|views| action(&views.panels))
    }

    pub fn show_picture(&self, tag: isize, picture: Made) {
        self.panels(|panels| panels.show_picture(tag, &picture));
    }

    pub fn name(&self) -> String {
        let name = self.ivars().video.file_stem().unwrap_or_default();
        name.to_string_lossy().into()
    }

    pub fn time(&self) -> f64 {
        self.ivars().preview.borrow().time()
    }

    pub fn zooms(&self) -> Vec<Zoom> {
        self.ivars().scene.borrow().zooms.clone()
    }

    /// Nothing if what was selected is gone.
    pub fn selection(&self) -> Selection {
        let selection = self.ivars().selection.get();
        let scene = self.ivars().scene.borrow();
        let is_there = match selection {
            Selection::Nothing => true,
            Selection::Zoom(i) => i < scene.zooms.len(),
            Selection::Part(i) => i < scene.parts.len().max(1),
            Selection::Caption(i) => i < scene.captions.len(),
            Selection::Note(i) => i < scene.notes.len(),
            Selection::Mark(i) => i < scene.marks.len(),
            Selection::Sound(i) => i < scene.sounds.len(),
        };
        if is_there {
            selection
        } else {
            Selection::Nothing
        }
    }

    /// Whether the keyboard writes into a text field.
    fn is_typing(&self) -> bool {
        let views = self.ivars().views.get();
        let first = views.and_then(|views| views.window.firstResponder());
        first.is_some_and(|first| first.downcast_ref::<NSTextView>().is_some())
    }

    fn trim_here(&self, is_start: bool) {
        let mut cuts = self.cuts();
        let (number, moment) = cuts.at(self.time());
        cuts.trim(number, is_start, moment);
        self.set_cuts(&cuts);
        // The red line stays at the same picture.
        let to = if is_start {
            cuts.start(number)
        } else {
            cuts.start(number) + cuts.parts()[number].length() - 0.01
        };
        self.go_to(to);
    }

    fn menu_item(
        &self,
        menu: &NSMenu,
        title: &str,
        action: Sel,
        icon: &str,
    ) -> Retained<NSMenuItem> {
        let item = self.plain_item(menu, title, action);
        item.setImage(Some(&small_symbol(icon)));
        item
    }

    fn plain_item(&self, menu: &NSMenu, title: &str, action: Sel) -> Retained<NSMenuItem> {
        // SAFETY: `self` implements every action used here, and nothing uses it once it is gone.
        unsafe {
            let title = NSString::from_str(title);
            let item =
                menu.addItemWithTitle_action_keyEquivalent(&title, Some(action), ns_string!(""));
            item.setTarget(Some(self));
            item
        }
    }

    /// The font of the captions, or of the selected text.
    fn font_of(&self, owner: isize) -> Option<String> {
        let scene = self.ivars().scene.borrow();
        match (owner, self.selection()) {
            (panels::CAPTION_FONT, _) => scene.caption_look.font.clone(),
            (_, Selection::Note(i)) => scene.notes[i].font.clone(),
            _ => None,
        }
    }

    fn set_font(&self, owner: isize, family: Option<String>) {
        let selection = self.selection();
        self.change(|scene| match (owner, selection) {
            (panels::CAPTION_FONT, _) => scene.caption_look.font = family,
            (_, Selection::Note(i)) => scene.notes[i].font = family,
            _ => {}
        });
    }

    /// The file that holds a moment of the reel, and where it starts there and how long it is.
    fn video_at(&self, moment: f64) -> (PathBuf, f64, f64) {
        let preview = self.ivars().preview.borrow();
        let source = preview.reel().at(moment);
        (source.path.clone(), source.start, source.length)
    }

    /// Asks which private data to look for. Nothing if the user does not want to.
    fn ask_wanted(&self) -> Option<Wanted> {
        let mtm = self.mtm();
        let names = [
            t("Email addresses"),
            t("Phone numbers"),
            t("Card numbers"),
            t("Keys and passwords of programs"),
            t("Faces"),
        ];
        let rows = names.map(|name| {
            let (row, switch) = switch_row(name, QUESTION, mtm);
            switch.setState(NSControlStateValueOn);
            (row, switch)
        });
        let words = NSTextField::initWithFrame(NSTextField::alloc(mtm), NSRect::ZERO);
        let hint = t("Other words, with commas in between");
        words.setPlaceholderString(Some(&NSString::from_str(hint)));
        words
            .widthAnchor()
            .constraintEqualToConstant(QUESTION)
            .setActive(true);
        let mut views: Vec<&NSView> = rows.iter().map(|(row, _)| -> &NSView { row }).collect();
        views.push(&words);
        let content = stack(&views, false, 10.0, mtm);
        content.setFrameSize(content.fittingSize());

        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(t("Hide private data")));
        alert.setInformativeText(&NSString::from_str(t(
            "The app looks through the video on this Mac and covers what it finds, also while it moves. It can miss something, so watch the whole video before you share it.",
        )));
        alert.addButtonWithTitle(&NSString::from_str(t("Find and Hide")));
        alert.addButtonWithTitle(&NSString::from_str(t("Cancel")));
        alert.setAccessoryView(Some(&content));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return None;
        }
        let [emails, phones, cards, keys, faces] =
            rows.map(|(_, switch)| switch.state() == NSControlStateValueOn);
        let words = words.stringValue().to_string();
        let words = words.split(',').map(|word| word.trim().to_string());
        Some(Wanted {
            emails,
            phones,
            cards,
            keys,
            faces,
            words: words.filter(|word| !word.is_empty()).collect(),
        })
    }

    /// Looks for something in the video, which takes a while. Only one search runs at a time, and
    /// asking for another one ends it.
    fn search(
        &self,
        run: impl FnOnce(&dyn Fn(f32) -> bool) -> Result<Option<Vec<Found>>, String> + Send + 'static,
        done: impl FnOnce(&Self, Vec<Found>) + Send + 'static,
    ) {
        self.stop_search();
        let stop = Arc::new(AtomicBool::new(false));
        *self.ivars().search.borrow_mut() = Some(stop.clone());
        // macOS prepares its text recognition the first time, and says nothing meanwhile.
        self.say(t("Preparing… The first time takes about a minute."));
        let id = self.id();
        std::thread::spawn(move || {
            let shown = std::cell::Cell::new(0);
            let progress = |part: f32| {
                let percent = (part * 100.0) as u32;
                let is_wanted = !stop.load(Ordering::Relaxed);
                if is_wanted && percent > shown.replace(percent) {
                    on_main(id, move |studio| {
                        let percent = percent.to_string();
                        studio.say(&fill(t("Looking through the video… {} %"), &[&percent]));
                    });
                }
                is_wanted
            };
            let result = run(&progress);
            on_main(id, move |studio| {
                // Stopped by another search, or by closing the editor.
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                studio.ivars().search.take();
                match result {
                    Ok(found) => done(studio, found.unwrap_or_default()),
                    Err(reason) => studio.say(&sentence(&reason)),
                }
            });
        });
    }

    fn stop_search(&self) {
        if let Some(stop) = self.ivars().search.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// Covers everything that was found.
    fn take_masks(&self, found: Vec<Found>) {
        if found.is_empty() {
            return self.say(t("Nothing was found. Watch the video to be sure."));
        }
        let count = found.len().to_string();
        self.change(|scene| {
            scene.marks.extend(found.into_iter().map(|found| Mark {
                start: found.start,
                end: found.end,
                shape: new_mask(found, Cover::Blur, 0.6),
            }));
        });
        self.select(Selection::Mark(self.scene().marks.len() - 1));
        self.say(&fill(
            t("Added {} masks. Watch the whole video before you share it."),
            &[&count],
        ));
    }

    /// Replaces a mask that stays by one that follows. What it follows can be gone for a while,
    /// and each time that it can be seen gets a mask of its own.
    fn take_track(&self, old: &Mark, found: Vec<Found>, start: f64) {
        let number = self.scene().marks.iter().position(|mark| mark == old);
        let Some(number) = number.filter(|_| !found.is_empty()) else {
            return self.say(t(
                "This cannot be followed. Make the mask fit tightly around it.",
            ));
        };
        self.change(|scene| {
            let masks = found.into_iter().map(|found| {
                let found = found.later(start);
                let mut shape = old.shape.clone();
                let (from, to) = (found.start, found.end);
                if let Shape::Mask { area, track, .. } = &mut shape {
                    *area = found.track[0].area;
                    *track = Arc::new(found.track);
                }
                Mark {
                    start: from,
                    end: to,
                    shape,
                }
            });
            scene.marks.splice(number..=number, masks);
        });
        self.select(Selection::Mark(number));
        self.say(t(
            "The mask follows now. Watch the whole video before you share it.",
        ));
    }

    fn choose_files(&self, message: &str) -> Vec<PathBuf> {
        let panel = NSOpenPanel::openPanel(self.mtm());
        panel.setAllowsMultipleSelection(true);
        panel.setMessage(Some(&NSString::from_str(message)));
        panel.setPrompt(Some(&NSString::from_str(t("Add"))));
        if panel.runModal() != NSModalResponseOK {
            return Vec::new();
        }
        let urls = panel.URLs();
        urls.iter().filter_map(|url| url.to_file_path()).collect()
    }

    /// Adds a whole video after the last clip.
    fn add_clip(&self, video: &Path) {
        let name = video.file_name().unwrap_or_default().to_string_lossy();
        let Some(length) = media::video_length(video) else {
            return self.say(&fill(t("{} is not a video that can be played."), &[&name]));
        };
        let length = length.as_secs_f64();
        let mut scene = self.scene();
        // The same video is on the reel only once, however many clips show it.
        let known = scene.extras.iter().position(|extra| extra.path == video);
        let number = known.unwrap_or(scene.extras.len());
        let mut lengths = self.ivars().preview.borrow().reel().lengths();
        if known.is_none() {
            let start = lengths.iter().sum();
            lengths.push(length);
            scene.extras.push(Extra {
                path: video.into(),
                length,
            });
            let zooms = automatic_zooms(video, length, start, look::adds_zooms());
            scene.zooms.extend(zooms);
        }
        let mut cuts = Cuts::new(self.cuts().parts(), &lengths);
        // The recording itself is the first one.
        let part = cuts.insert(number + 1, cuts.length());
        scene.parts = cuts.parts().to_vec();
        self.change(|old| *old = scene);
        self.load_pictures();
        self.select(Selection::Part(part));
        self.go_to(cuts.start(part));
    }

    fn add_sound_file(&self, path: PathBuf) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let Some(whole) = mix::sound_length(&path) else {
            return self.say(&fill(t("{} has no sound that can be played."), &[&name]));
        };
        // At the end there would be no room for it.
        let now = self.time();
        let start = if now < self.length() - 1.0 { now } else { 0.0 };
        let sound = Sound {
            path,
            start,
            length: whole.min(self.length() - start),
            offset: 0.0,
            whole,
            volume: NEW_VOLUME,
        };
        self.change(|scene| scene.sounds.push(sound));
        self.load_waves();
        self.select(Selection::Sound(self.scene().sounds.len() - 1));
    }

    fn add_note(&self, note: Note) {
        // At its very start it is still fading in, and could not be seen.
        let visible = self.cuts().to_video(note.start + 0.2);
        self.change(|scene| scene.notes.push(note));
        self.select(Selection::Note(self.scene().notes.len() - 1));
        self.go_to(visible);
    }

    /// The time from the red line on, on the reel. It ends with the video that it is in.
    fn moment(&self, length: f64) -> (f64, f64) {
        let now = self.cuts().to_recording(self.time());
        let end = self.cuts().source_of(now).1;
        (now.min(end - 0.5), end.min(now + length))
    }

    fn add_mark(&self, mark: Mark) {
        // At its very start it is still fading in, and could not be seen.
        let visible = self.cuts().to_video(mark.start + 0.2);
        self.change(|scene| scene.marks.push(mark));
        self.select(Selection::Mark(self.scene().marks.len() - 1));
        self.go_to(visible);
    }

    fn add_picture_file(&self, path: PathBuf) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let Some(ratio) = editor::samples::shape_of(&path) else {
            return self.say(&fill(
                t("{} is not a picture that can be opened."),
                &[&name],
            ));
        };
        let shape = Shape::Picture {
            path,
            place: [0.5, 0.5],
            // A tall one is no higher than a wide one is wide.
            size: 0.4 / ratio.max(1.0),
            ratio,
            opacity: 1.0,
            roundness: 0.0,
        };
        let (start, end) = self.moment(NEW_NOTE);
        self.add_mark(Mark { start, end, shape });
    }

    /// What is under the pointer on the video. It is also selected.
    pub fn grab(&self, point: NSPoint) -> Option<Drag> {
        let at = self.on_video(point);
        let now = self.cuts().to_recording(self.time());
        let scene = self.scene();
        let space = {
            let mut preview = self.ivars().preview.borrow_mut();
            // It would run away from the pointer.
            preview.pause();
            preview.space()
        };
        let mark = |number: usize, handle| Drag::Mark {
            number,
            before: scene.marks[number].shape.at(now),
            handle,
            from: at,
            space,
        };
        // The handles are in front of everything.
        if let Selection::Mark(number) = self.selection()
            && scene.marks[number].is_shown(now)
        {
            let handles = scene.marks[number].shape.at(now).handles(&space);
            let far = |handle: &[f32; 2]| {
                let handle = self.on_stage(*handle);
                (handle.x - point.x).hypot(handle.y - point.y)
            };
            let near = handles.iter().map(far).enumerate();
            let near = near.min_by(|(_, a), (_, b)| a.total_cmp(b));
            if let Some((handle, _)) = near.filter(|(_, far)| *far <= REACH) {
                return Some(mark(number, Some(handle)));
            }
        }
        let note = self.ivars().preview.borrow().note_at(at);
        if let Some(number) = note {
            let place = scene.notes[number].place;
            self.select(Selection::Note(number));
            return Some(Drag::Note(number, [place[0] - at[0], place[1] - at[1]]));
        }
        let Some(number) = mark_at(&scene.marks, now, at, &space) else {
            if matches!(self.selection(), Selection::Note(_) | Selection::Mark(_)) {
                self.select(Selection::Nothing);
            }
            return None;
        };
        self.select(Selection::Mark(number));
        Some(mark(number, None))
    }

    pub fn drag(&self, drag: &Drag, point: NSPoint) {
        // What is dragged stays where it can be reached.
        let at = self.on_video(point).map(|at| at.clamp(0.0, 1.0));
        self.change(|scene| match drag {
            Drag::Note(number, offset) => {
                if let Some(note) = scene.notes.get_mut(*number) {
                    note.place = [0, 1].map(|i| (at[i] + offset[i]).clamp(0.0, 1.0));
                }
            }
            Drag::Mark {
                number,
                before,
                handle,
                from,
                space,
            } => {
                if let Some(mark) = scene.marks.get_mut(*number) {
                    mark.shape = before.dragged(*handle, *from, at, space);
                }
            }
        });
    }

    /// The handles of the selected arrow, picture or mask, while it can be seen.
    fn show_handles(&self) {
        let Some(views) = self.ivars().views.get() else {
            return;
        };
        let mark = match self.selection() {
            Selection::Mark(number) if !self.ivars().is_cropping.get() => {
                self.ivars().scene.borrow().marks.get(number).cloned()
            }
            _ => None,
        };
        let now = self.cuts().to_recording(self.time());
        let points: Vec<NSPoint> = match mark.as_ref().filter(|mark| mark.is_shown(now)) {
            Some(mark) => {
                let space = self.ivars().preview.borrow().space();
                let handles = mark.shape.at(now).handles(&space).into_iter();
                handles.map(|handle| self.on_stage(handle)).collect()
            }
            None => Vec::new(),
        };
        let corners = points.get(..4).unwrap_or_default();
        views.stage.show_handles(corners, &points);
    }

    /// A part of the video, from 0 to 1, as a point of the stage.
    fn on_stage(&self, [x, y]: [f32; 2]) -> NSPoint {
        let video = self.ivars().preview.borrow().layer.frame();
        NSPoint::new(
            video.origin.x + f64::from(x) * video.size.width,
            video.origin.y + f64::from(y) * video.size.height,
        )
    }

    /// A point of the stage as a part of the video, from 0 to 1.
    fn on_video(&self, point: NSPoint) -> [f32; 2] {
        let video = self.ivars().preview.borrow().layer.frame();
        [
            ((point.x - video.origin.x) / video.size.width) as f32,
            ((point.y - video.origin.y) / video.size.height) as f32,
        ]
    }

    /// The timeline was zoomed by a gesture, so the slider has to follow.
    pub fn timeline_zoomed(&self) {
        if let Some(views) = self.ivars().views.get() {
            views.scale.setDoubleValue(views.tracks.zoom_part(self));
        }
    }

    pub fn go_to(&self, time: f64) {
        self.ivars().preview.borrow_mut().seek(time);
        self.wake();
    }

    pub fn select(&self, selection: Selection) {
        self.ivars().selection.set(selection);
        self.show_values();
    }

    pub fn set_zooms(&self, zooms: Vec<Zoom>) {
        self.change(|scene| scene.zooms = zooms);
    }

    /// The same for what is selected. If that is the only clip, it may not be listed yet.
    fn change_selected(&self, change: impl FnOnce(&mut Scene)) {
        let parts: Vec<Part> = self.cuts().parts().to_vec();
        let is_clip = matches!(self.selection(), Selection::Part(_));
        self.change(|scene| {
            if is_clip {
                scene.parts = parts;
            }
            change(scene);
        });
    }

    /// Every change of the look goes through here, so that it can be seen, undone and saved.
    pub fn change(&self, change: impl FnOnce(&mut Scene)) {
        let ivars = self.ivars();
        let old = ivars.scene.borrow().clone();
        change(&mut ivars.scene.borrow_mut());
        if old == *ivars.scene.borrow() {
            return;
        }
        // An older message is no longer about what can be seen.
        if ivars.export.borrow().is_none() && ivars.exported.borrow().is_none() {
            self.say("");
        }
        {
            let history = &mut *ivars.history.borrow_mut();
            // A drag is one step, not a hundred.
            if history.last.is_none_or(|last| last.elapsed() > STEP) {
                history.undo.push(old);
                if history.undo.len() > MAX_STEPS {
                    history.undo.remove(0);
                }
            }
            history.redo.clear();
            history.last = Some(Instant::now());
        }
        self.scene_changed();
    }

    fn travel(&self, step: impl FnOnce(&mut History, Scene) -> Option<Scene>) {
        let ivars = self.ivars();
        let now = ivars.scene.borrow().clone();
        let scene = {
            let history = &mut *ivars.history.borrow_mut();
            history.last = None;
            step(history, now)
        };
        if let Some(scene) = scene {
            *ivars.scene.borrow_mut() = scene;
            ivars.selection.set(Selection::Nothing);
            self.scene_changed();
        }
    }

    fn scene_changed(&self) {
        let ivars = self.ivars();
        self.scene_shown();
        self.show_values();

        ivars.is_saved.set(false);
        let change = ivars.changes.get() + 1;
        ivars.changes.set(change);
        let later = DispatchTime::try_from(SAVE_DELAY).unwrap_or(DispatchTime::NOW);
        let id = self.id();
        let _ = DispatchQueue::main().after(later, move || {
            with_id(id, |studio| {
                if studio.ivars().changes.get() == change {
                    studio.save();
                }
            });
        });
    }

    /// Shows the look in the preview. While cropping, all of the recording can be seen.
    fn scene_shown(&self) {
        let ivars = self.ivars();
        let mut scene = ivars.scene.borrow().clone();
        if ivars.is_cropping.get() {
            scene.crop = [0.0, 0.0, 1.0, 1.0];
            scene.aspect = None;
            scene.padding = 0.0;
            scene.corner_radius = 0.0;
            scene.zooms.clear();
            scene.facecam.is_shown = false;
            scene.caption_look.are_shown = false;
        }
        let result = ivars.preview.borrow_mut().set_scene(scene);
        if let Err(reason) = result {
            self.say(&sentence(&reason));
        }
        self.fit();
    }

    pub fn save(&self) {
        let ivars = self.ivars();
        if ivars.is_saved.get() {
            return;
        }
        let result = ivars.scene.borrow().save(&ivars.video);
        match result {
            Ok(()) => ivars.is_saved.set(true),
            Err(error) => {
                let reason = error.to_string();
                let text = fill(t("the changes could not be saved: {}"), &[&reason]);
                self.say(&sentence(&text));
            }
        }
    }

    /// Starts to draw again.
    fn wake(&self) {
        if let Some(link) = self.ivars().link.get() {
            link.setPaused(false);
        }
    }

    /// Puts the video into the space there is for it.
    fn fit(&self) {
        let Some(views) = self.ivars().views.get() else {
            return;
        };
        let room = views.stage.bounds().size;
        let scale = views.window.backingScaleFactor();
        let mut preview = self.ivars().preview.borrow_mut();
        let aspect = preview.aspect();
        let width = room.width.min(room.height * aspect);
        let size = NSSize::new(width, width / aspect);
        let origin = NSPoint::new(
            ((room.width - size.width) / 2.0).round(),
            ((room.height - size.height) / 2.0).round(),
        );
        // Without this, the layer would glide to its new place.
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        preview.layer.setContentsScale(scale);
        preview.layer.setFrame(NSRect::new(origin, size));
        CATransaction::commit();
        preview.fit((size.width.min(size.height) * scale) as u32);
        if self.ivars().is_cropping.get() {
            let part = views.crop.part();
            views.crop.place(NSRect::new(origin, size), part);
        }
        drop(preview);
        views.tracks.show_changes(self);
        self.wake();
    }

    fn say(&self, message: &str) {
        if let Some(views) = self.ivars().views.get() {
            views.message.setStringValue(&NSString::from_str(message));
            views.message.setToolTip(Some(&NSString::from_str(message)));
        }
        self.ivars().exported.take();
        self.show_export();
    }

    fn show_time(&self) {
        let Some(views) = self.ivars().views.get() else {
            return;
        };
        let time = self.time();
        let is_playing = self.ivars().preview.borrow().is_playing();
        views.tracks.show_time(self, time, is_playing);
        let shown = ((time * 10.0) as u64, is_playing);
        let old = self.ivars().shown.replace(Some(shown));
        if old == Some(shown) {
            return;
        }
        views.time.setStringValue(&NSString::from_str(&exact(time)));
        self.show_caption();
        if old.is_some_and(|(_, was_playing)| was_playing == is_playing) {
            return;
        }
        let (icon, name) = if is_playing {
            ("pause.fill", t("Pause"))
        } else {
            ("play.fill", t("Play"))
        };
        views.play.setImage(Some(&icon_symbol(icon, name)));
        views
            .play
            .setAccessibilityLabel(Some(&NSString::from_str(name)));
    }

    /// Puts the caption on screen into its text field, unless it is being changed there.
    fn show_caption(&self) {
        let Some(views) = self.ivars().views.get() else {
            return;
        };
        let field = &views.panels.caption;
        if field.currentEditor().is_some() {
            return;
        }
        let now = self.cuts().to_recording(self.time());
        let scene = self.ivars().scene.borrow();
        let mut captions = scene.captions.iter();
        let number = captions.position(|caption| caption.start <= now && now < caption.end);
        self.ivars().caption.set(number);
        let text = number.map_or("", |number| &scene.captions[number].text);
        if field.stringValue().to_string() != text {
            field.setStringValue(&NSString::from_str(text));
        }
        field.setEnabled(number.is_some());
    }

    /// Makes all controls show what is set.
    fn show_values(&self) {
        let ivars = self.ivars();
        let Some(views) = ivars.views.get() else {
            return;
        };
        let selection = self.selection();
        let scene = ivars.scene.borrow();
        let contents = {
            let preview = ivars.preview.borrow();
            let part = match selection {
                Selection::Part(i) => preview.cuts().parts().get(i),
                _ => None,
            };
            let source = part.map(|part| preview.reel().at(part.start));
            Contents {
                has_facecam: preview.has_facecam(),
                has_two_sounds: source.is_some_and(|source| source.sounds.is_some()),
            }
        };
        views.panels.show(&scene, selection, contents);
        let language = text_setting(SPOKEN).map(|code| lang::name_of(&code));
        let language = language.as_deref().unwrap_or(t("Language of this Mac"));
        views
            .panels
            .language
            .setTitle(&NSString::from_str(language));
        let page = match selection {
            Selection::Nothing => ivars.tab.get(),
            Selection::Zoom(_) => panels::ZOOM_PAGE,
            Selection::Part(_) => panels::CLIP_PAGE,
            Selection::Sound(_) => panels::SOUND_PAGE,
            Selection::Caption(_) => panels::CAPTION_PAGE,
            Selection::Note(_) => panels::NOTE_PAGE,
            Selection::Mark(i) => match scene.marks[i].shape {
                Shape::Arrow { .. } => panels::ARROW_PAGE,
                Shape::Picture { .. } => panels::PICTURE_PAGE,
                Shape::Mask { .. } => panels::MASK_PAGE,
            },
        };
        for (i, panel) in views.panels.pages.iter().enumerate() {
            // SAFETY: a plain property read.
            let is_shown = unsafe { panel.superview() }.is_some();
            // The others are taken out, so that they need neither layout nor pictures.
            if i != page {
                panel.removeFromSuperview();
            } else if !is_shown {
                pin(panel, &views.side, [4.0, 0.0, 4.0, 0.0]);
                views.panels.draw_samples(page, &scene);
            }
        }
        views
            .rail
            .choose((page < panels::TABS.len()).then_some(page));
        let shape = SHAPES.iter().position(|(_, shape)| *shape == scene.aspect);
        views
            .shape
            .selectItemAtIndex(shape.unwrap_or_default() as isize);

        let is_cropping = ivars.is_cropping.get();
        views.crop.setHidden(!is_cropping);
        views.whole.setHidden(!is_cropping);
        let title = if is_cropping { t("Done") } else { t("Crop") };
        views.crop_button.setTitle(&NSString::from_str(title));

        views.remove.setEnabled(selection != Selection::Nothing);
        self.show_handles();
        let history = ivars.history.borrow();
        views.undo.setEnabled(!history.undo.is_empty());
        views.redo.setEnabled(!history.redo.is_empty());
        let title = match (ivars.is_listening.get(), scene.captions.is_empty()) {
            (true, _) => t("Listening…"),
            (false, true) => t("Make Captions"),
            (false, false) => t("Make Captions Again"),
        };
        views
            .panels
            .make_captions
            .setTitle(&NSString::from_str(title));
        views
            .panels
            .make_captions
            .setEnabled(!ivars.is_listening.get());
        views
            .length
            .setStringValue(&NSString::from_str(&exact(self.length())));
        views.tracks.setNeedsDisplay(true);
        let has_new_rows = views.tracks.fit(&scene);
        drop(scene);
        if has_new_rows {
            // The video gets the room that is left.
            views.window.layoutIfNeeded();
            self.fit();
        }
        self.show_caption();
    }

    fn show_export(&self) {
        if let Some(views) = self.ivars().views.get() {
            let is_running = self.ivars().export.borrow().is_some();
            views.progress.setHidden(!is_running);
            views.cancel.setHidden(!is_running);
            views.export.setHidden(is_running);
            views
                .reveal
                .setHidden(is_running || self.ivars().exported.borrow().is_none());
        }
    }

    pub fn is_exporting(&self) -> bool {
        self.ivars().export.borrow().is_some()
    }

    /// Asks the user if an export would end.
    pub fn may_close(&self) -> bool {
        if !self.is_exporting() {
            return true;
        }
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(t("The export is not finished")));
        alert.setInformativeText(&NSString::from_str(t("Closing the editor stops it.")));
        alert.addButtonWithTitle(&NSString::from_str(t("Keep Exporting")));
        alert.addButtonWithTitle(&NSString::from_str(t("Stop and Close")));
        alert.runModal() == NSAlertSecondButtonReturn
    }

    /// Ends everything that would go on without the editor.
    pub fn close(&self) {
        self.save();
        self.stop_search();
        if let Some(stop) = &*self.ivars().export.borrow() {
            stop.store(true, Ordering::Relaxed);
        }
        self.ivars().preview.borrow_mut().pause();
        // The link keeps the editor alive.
        if let Some(link) = self.ivars().link.get() {
            link.invalidate();
        }
        if let Some(views) = self.ivars().views.get() {
            views.options.close();
        }
        if NSColorPanel::sharedColorPanelExists(self.mtm()) {
            NSColorPanel::sharedColorPanel(self.mtm()).orderOut(None);
        }
    }

    /// Opens the panel with the export options, or closes it.
    fn ask_export(&self) {
        let Some(views) = self.ivars().views.get() else {
            return;
        };
        let options = &views.options;
        if options.isShown() {
            return options.close();
        }
        self.fill_options();
        let button = &views.export;
        options.showRelativeToRect_ofView_preferredEdge(button.bounds(), button, NSRectEdge::MinY);
    }

    fn fill_options(&self) {
        let ivars = self.ivars();
        let Some(views) = ivars.views.get() else {
            return;
        };
        let preview = ivars.preview.borrow();
        let size_of = |long| preview.output_size(long);
        let export = ivars.choice.borrow();
        let content = export::build(&export, size_of, &ivars.video, self, self.mtm());
        let size = content.frame().size;
        if let Some(controller) = views.options.contentViewController() {
            controller.setView(&content);
            controller.setPreferredContentSize(size);
        }
        views.options.setContentSize(size);
    }

    fn start_export(&self, to: PathBuf, options: ExportSettings) {
        self.ivars().preview.borrow_mut().pause();
        self.say(t("Exporting…"));
        let stop = Arc::new(AtomicBool::new(false));
        *self.ivars().export.borrow_mut() = Some(stop.clone());
        self.show_progress(0.0);
        self.show_export();
        let (video, scene) = (
            self.ivars().video.clone(),
            self.ivars().scene.borrow().clone(),
        );
        let id = self.id();
        std::thread::spawn(move || {
            // A file with the same name is only replaced by a complete one.
            let kind = to.extension().unwrap_or_default().to_string_lossy();
            let draft = to.with_extension(format!("unfinished.{kind}"));
            let _ = std::fs::remove_file(&draft);
            let mut shown = 0;
            let result = editor::export::export(&video, &draft, scene, &options, |part| {
                let percent = (part * 100.0) as u32;
                if percent > shown {
                    shown = percent;
                    on_main(id, move |studio| studio.show_progress(part.into()));
                }
                !stop.load(Ordering::Relaxed)
            });
            let result = result.and_then(|outcome| {
                if outcome == Outcome::Finished {
                    std::fs::rename(&draft, &to).map_err(|error| error.to_string())?;
                }
                Ok(outcome)
            });
            on_main(id, move |studio| studio.finish_export(result, to));
        });
    }

    fn show_progress(&self, part: f64) {
        if let Some(views) = self.ivars().views.get() {
            views.progress.setDoubleValue(part);
        }
    }

    fn finish_export(&self, result: Result<Outcome, String>, file: PathBuf) {
        self.ivars().export.take();
        match result {
            Ok(Outcome::Finished) => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                self.say(&fill(t("Saved {}"), &[&name]));
                *self.ivars().exported.borrow_mut() = Some(file);
                self.show_export();
            }
            Ok(Outcome::Cancelled) => self.say(t("The export was stopped.")),
            Err(reason) => self.say(&sentence(&fill(t("the export failed: {}"), &[&reason]))),
        }
    }

    /// Shows the editor in `window`.
    pub fn launch(&self, window: &NSWindow) {
        fonts::load();
        let views = self.ivars().views.get_or_init(|| self.build(window));
        self.add_menu();
        // SAFETY: `tick:` takes the link, which keeps `self` until the editor is closed.
        let link = unsafe {
            views
                .stage
                .displayLinkWithTarget_selector(self, sel!(tick:))
        };
        // SAFETY: a constant.
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
        let _ = self.ivars().link.set(link);
        self.fit();
        self.show_values();
        self.show_export();
        self.show_time();
        // The window is on screen by then. Samples and pictures follow.
        on_main(self.id(), |studio| {
            studio.panels(|panels| panels.fill_pictures(studio, Samples::new().as_ref()));
            studio.show_values();
            studio.load_pictures();
            studio.load_waves();
        });
    }

    /// Makes the small pictures of the timeline for videos that have none yet.
    fn load_pictures(&self) {
        let Some(views) = self.ivars().views.get() else {
            return;
        };
        let sources = self.ivars().preview.borrow().reel().sources().to_vec();
        for (source, video) in sources.into_iter().enumerate() {
            if views.tracks.has_pictures(source) {
                continue;
            }
            views.tracks.expect_pictures(source);
            let id = self.id();
            std::thread::spawn(move || {
                let step = video.length / tracks::PICTURES as f64;
                let moments: Vec<_> = (0..tracks::PICTURES)
                    .map(|number| (number as f64 + 0.5) * step)
                    .collect();
                media::thumbnails(&video.path, 180.0, &moments, |number, picture| {
                    let picture = Made(picture);
                    on_main(id, move |studio| {
                        let picture = NSImage::initWithCGImage_size(
                            <NSImage as objc2::AnyThread>::alloc(),
                            &{ picture }.0,
                            NSSize::ZERO,
                        );
                        if let Some(views) = studio.ivars().views.get() {
                            views.tracks.set_picture(source, number, picture);
                        }
                    });
                    true
                });
            });
        }
    }

    /// The same for the bars of added sounds.
    fn load_waves(&self) {
        let Some(views) = self.ivars().views.get() else {
            return;
        };
        for sound in self.scene().sounds {
            if views.tracks.has_wave(&sound.path) {
                continue;
            }
            views.tracks.set_wave(sound.path.clone(), Vec::new());
            let id = self.id();
            std::thread::spawn(move || {
                let wave = mix::loudness(&sound.path, WAVE);
                on_main(id, move |studio| {
                    if let Some(views) = studio.ivars().views.get() {
                        views.tracks.set_wave(sound.path, wave);
                    }
                });
            });
        }
    }

    fn add_menu(&self) {
        let mtm = self.mtm();
        let bar = NSMenu::new(mtm);
        let command = NSEventModifierFlags::Command;
        let fixed = |title, action, key: &str, modifiers| (title, action, key.into(), modifiers);
        let own = |title, action, shortcut| {
            let keys = shortcuts::keys(shortcut);
            (title, action, keys.key, keys.modifiers)
        };
        let shift = NSEventModifierFlags::Shift;
        let menus: [(&str, Vec<Shortcut>); 3] = [
            (
                "Frame Recorder",
                vec![
                    fixed(t("Settings…"), sel!(showSettings:), ",", command),
                    fixed(t("Close"), sel!(performClose:), "w", command),
                    fixed(t("Quit"), sel!(terminate:), "q", command),
                ],
            ),
            (
                t("Edit"),
                vec![
                    fixed(t("Undo"), sel!(undoChange:), "z", command),
                    fixed(t("Redo"), sel!(redoChange:), "z", command | shift),
                    own(t("Add zoom"), sel!(addZoom:), Action::AddZoom),
                    own(t("Add text"), sel!(addText:), Action::AddText),
                    own(t("Split"), sel!(splitVideo:), Action::Split),
                    own(
                        t("Trim start to the red line"),
                        sel!(trimStart:),
                        Action::TrimStart,
                    ),
                    own(
                        t("Trim end to the red line"),
                        sel!(trimEnd:),
                        Action::TrimEnd,
                    ),
                    own(t("Duplicate"), sel!(duplicateSelected:), Action::Duplicate),
                    own(t("Remove"), sel!(removeSelected:), Action::Remove),
                    fixed(t("Cut"), sel!(cut:), "x", command),
                    fixed(t("Copy"), sel!(copy:), "c", command),
                    fixed(t("Paste"), sel!(paste:), "v", command),
                    fixed(t("Select all"), sel!(selectAll:), "a", command),
                ],
            ),
            (
                t("Video"),
                vec![
                    own(t("Play or pause"), sel!(togglePlay:), Action::PlayPause),
                    fixed(t("Export…"), sel!(exportVideo:), "e", command),
                ],
            ),
        ];
        for (title, items) in menus {
            let title = NSString::from_str(title);
            let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
            for (title, action, key, modifiers) in items {
                // SAFETY: every one of these actions takes the sender.
                let item = unsafe {
                    menu.addItemWithTitle_action_keyEquivalent(
                        &NSString::from_str(title),
                        Some(action),
                        &NSString::from_str(&key),
                    )
                };
                item.setKeyEquivalentModifierMask(modifiers);
            }
            let item = NSMenuItem::new(mtm);
            item.setSubmenu(Some(&menu));
            bar.addItem(&item);
        }
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&bar));
    }

    fn button(&self, title: &str, action: Sel) -> Retained<NSButton> {
        // SAFETY: `self` implements every action used here, and nothing uses it once it is gone.
        unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(title),
                Some(self),
                Some(action),
                self.mtm(),
            )
        }
    }

    fn icon(&self, icon: &str, name: &str, action: Sel) -> Retained<NSButton> {
        let size = NSSize::new(32.0, 32.0);
        icon_button(icon, name, size, self, action, self.mtm())
    }

    fn build_head(&self) -> Head {
        let mtm = self.mtm();
        // The app does this one, like the same button of the library.
        let back = self.icon(
            "chevron.left",
            t("Back to the library"),
            sel!(showRecordings:),
        );
        // SAFETY: without a target, an action goes to the app.
        unsafe { back.setTarget(None) };
        let name = label(&self.name(), 14.0, true, 1.0, mtm);
        name.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        let message = label("", 12.0, false, 0.6, mtm);
        message.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        for text in [&name, &message] {
            text.setContentCompressionResistancePriority_forOrientation(
                100.0,
                NSLayoutConstraintOrientation::Horizontal,
            );
        }
        message.setContentHuggingPriority_forOrientation(
            1.0,
            NSLayoutConstraintOrientation::Horizontal,
        );
        message.setAlignment(NSTextAlignment::Right);
        let progress =
            NSProgressIndicator::initWithFrame(NSProgressIndicator::alloc(mtm), NSRect::ZERO);
        progress.setIndeterminate(false);
        progress.setMaxValue(1.0);
        progress
            .widthAnchor()
            .constraintEqualToConstant(160.0)
            .setActive(true);
        let cancel = self.button(t("Stop"), sel!(cancelExport:));
        let reveal = self.button(t("Show in Finder"), sel!(revealExport:));
        let undo = self.icon("arrow.uturn.backward", t("Undo"), sel!(undoChange:));
        let redo = self.icon("arrow.uturn.forward", t("Redo"), sel!(redoChange:));
        let size = NSSize::new(96.0, 32.0);
        let export = text_button(t("Export"), size, self, sel!(exportVideo:), mtm);
        color_view(&export, &accent(), 8.0);
        export.setContentTintColor(Some(&white()));
        let row = stack(
            &[
                &back, &name, &message, &progress, &cancel, &reveal, &undo, &redo, &export,
            ],
            true,
            10.0,
            mtm,
        );
        Head {
            row,
            message,
            progress,
            cancel,
            reveal,
            undo,
            redo,
            export,
        }
    }

    fn build(&self, window: &NSWindow) -> Views {
        let mtm = self.mtm();
        let head = self.build_head();
        let panels = Panels::new(self, mtm);

        // On the left: a button for each panel.
        let tabs: Vec<_> = panels::TABS
            .iter()
            .enumerate()
            .map(|(i, (icon, name))| {
                let button = self.icon(icon, t(name), sel!(chooseTab:));
                button.setTag(i as isize);
                button
            })
            .collect();
        let looks = self.icon("bookmark", t("Looks"), sel!(showLooks:));
        let space = spacer(mtm);
        let mut icons = tabs;
        icons.push(looks);
        let rail = Rail::new(icons, panels::TABS.len(), &space, mtm);
        let side = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        color_view(&side, &grey(0.1), 16.0);

        // Above the video.
        let shape =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        for (name, _) in SHAPES {
            shape.addItemWithTitle(&NSString::from_str(t(name)));
        }
        shape.setBordered(false);
        shape.setToolTip(Some(&NSString::from_str(t("Shape of the video"))));
        // SAFETY: `self` implements the action, and nothing uses it once it is gone.
        unsafe {
            shape.setTarget(Some(self));
            shape.setAction(Some(sel!(chooseShape:)));
        }
        let shape_name = label(t("Shape:"), 12.0, false, 0.7, mtm);
        let crop_button = self.button(t("Crop"), sel!(toggleCrop:));
        let whole = self.button(t("Whole Picture"), sel!(cropNothing:));
        let above = stack(
            &[&shape_name, &shape, &crop_button, &whole],
            true,
            10.0,
            mtm,
        );

        let stage = Stage::new(mtm);
        color_view(&stage, &grey(0.03), 0.0);
        stage.show_video(&self.ivars().preview.borrow().layer);
        let crop = Crop::new(mtm);
        crop.setWantsLayer(true);
        stage.addSubview(&crop);

        // Below the video.
        let zoom = self.icon("plus.magnifyingglass", t("Add a zoom"), sel!(addZoom:));
        let split = self.icon("scissors", t("Split here"), sel!(splitVideo:));
        let wand = self.icon(
            "wand.and.stars",
            t("Zoom to all clicks"),
            sel!(suggestZooms:),
        );
        let captions = self.button(t("Make Captions"), sel!(makeCaptions:));
        let name = NSString::from_str(t("Add"));
        // With room for the icon.
        let width = NSAttributedString::from_nsstring(&name).size().width + 50.0;
        let add = text_button(
            t("Add"),
            NSSize::new(width, 32.0),
            self,
            sel!(showAdd:),
            mtm,
        );
        add.setImage(Some(&icon_symbol("plus", "")));
        add.setImagePosition(NSCellImagePosition::ImageLeading);
        add.setImageHugsTitle(true);
        add.setContentTintColor(Some(&grey(1.0)));
        let left = stack(&[&add, &zoom, &split, &wand, &captions], true, 6.0, mtm);
        let time = label("0:00.0", 12.0, false, 0.75, mtm);
        let length = label("0:00.0", 12.0, false, 0.45, mtm);
        for text in [&time, &length] {
            // SAFETY: a constant.
            let weight = unsafe { NSFontWeightRegular };
            text.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
                12.0, weight,
            )));
        }
        let first = self.icon("backward.end.fill", t("Go to the start"), sel!(goToStart:));
        let last = self.icon("forward.end.fill", t("Go to the end"), sel!(goToEnd:));
        let play = self.icon("play.fill", t("Play"), sel!(togglePlay:));
        color_view(&play, &grey(1.0), 16.0);
        play.setContentTintColor(Some(&grey(0.05)));
        let player = stack(&[&time, &first, &play, &last, &length], true, 12.0, mtm);
        let remove = self.icon("trash", t("Remove what is selected"), sel!(removeSelected:));
        let scale = slider(t("Zoom the timeline"), (0.0, 1.0), 110.0, mtm);
        scale.setToolTip(Some(&NSString::from_str(t("Zoom the timeline"))));
        // SAFETY: `self` implements the action, and nothing uses it once it is gone.
        unsafe {
            scale.setTarget(Some(self));
            scale.setAction(Some(sel!(zoomTimeline:)));
            panels
                .note
                .setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        let end_row = stack(&[&scale, &remove], true, 12.0, mtm);

        let tracks = Tracks::new(mtm);
        color_view(&tracks, &grey(0.07), 12.0);

        let size = window
            .contentView()
            .map_or(MIN_SIZE, |view| view.frame().size);
        let size = NSSize::new(
            size.width.max(MIN_SIZE.width),
            size.height.max(MIN_SIZE.height),
        );
        let all = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, size));
        color_view(&all, &grey(0.03), 0.0);
        let parts: [&NSView; 9] = [
            &head.row, &rail, &side, &above, &stage, &left, &player, &end_row, &tracks,
        ];
        for part in parts {
            part.setTranslatesAutoresizingMaskIntoConstraints(false);
            all.addSubview(part);
        }
        let (top, bottom) = (all.topAnchor(), all.bottomAnchor());
        let (start, end) = (all.leadingAnchor(), all.trailingAnchor());
        // Below the middle of the video, unless a long text on the left needs the space.
        let middle = player
            .centerXAnchor()
            .constraintEqualToAnchor(&stage.centerXAnchor());
        middle.setPriority(NSLayoutPriorityDefaultLow);
        let constraints = [
            head.row
                .centerYAnchor()
                .constraintEqualToAnchor_constant(&top, HEAD / 2.0),
            // Next to the buttons that close and resize the window.
            head.row
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&start, 80.0),
            head.row
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&end, -MARGIN),
            tracks
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&start, MARGIN),
            tracks
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&end, -MARGIN),
            tracks
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&bottom, -MARGIN),
            rail.topAnchor()
                .constraintEqualToAnchor_constant(&top, HEAD + 6.0),
            rail.leadingAnchor()
                .constraintEqualToAnchor_constant(&start, 10.0),
            rail.widthAnchor().constraintEqualToConstant(RAIL),
            rail.bottomAnchor()
                .constraintEqualToAnchor_constant(&tracks.topAnchor(), -MARGIN),
            side.topAnchor()
                .constraintEqualToAnchor_constant(&top, HEAD),
            side.leadingAnchor()
                .constraintEqualToAnchor(&rail.trailingAnchor()),
            side.widthAnchor().constraintEqualToConstant(panels::WIDTH),
            side.bottomAnchor()
                .constraintEqualToAnchor_constant(&tracks.topAnchor(), -MARGIN),
            above
                .topAnchor()
                .constraintEqualToAnchor_constant(&top, HEAD),
            above
                .centerXAnchor()
                .constraintEqualToAnchor(&stage.centerXAnchor()),
            above.heightAnchor().constraintEqualToConstant(28.0),
            stage
                .topAnchor()
                .constraintEqualToAnchor_constant(&above.bottomAnchor(), 8.0),
            stage
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&side.trailingAnchor(), MARGIN),
            stage
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&end, -MARGIN),
            stage
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&player.topAnchor(), -8.0),
            middle,
            player
                .leadingAnchor()
                .constraintGreaterThanOrEqualToAnchor_constant(&left.trailingAnchor(), 12.0),
            player
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&tracks.topAnchor(), -10.0),
            left.leadingAnchor()
                .constraintEqualToAnchor(&stage.leadingAnchor()),
            left.centerYAnchor()
                .constraintEqualToAnchor(&player.centerYAnchor()),
            end_row
                .trailingAnchor()
                .constraintEqualToAnchor(&stage.trailingAnchor()),
            end_row
                .centerYAnchor()
                .constraintEqualToAnchor(&player.centerYAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints));

        window.setTitle(&NSString::from_str(&self.name()));
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        window.setContentMinSize(MIN_SIZE);
        // The library can be smaller than the editor.
        window.setContentSize(size);
        window.setContentView(Some(&all));
        tracks.fit(&self.ivars().scene.borrow());
        all.layoutSubtreeIfNeeded();
        let options = NSPopover::new(mtm);
        options.setBehavior(NSPopoverBehavior::Transient);
        options.setContentViewController(Some(&NSViewController::new(mtm)));
        Views {
            window: window.retain(),
            stage,
            crop,
            tracks,
            panels,
            side,
            rail,
            shape,
            crop_button,
            whole,
            play,
            time,
            length,
            remove,
            scale,
            undo: head.undo,
            redo: head.redo,
            message: head.message,
            progress: head.progress,
            export: head.export,
            options,
            cancel: head.cancel,
            reveal: head.reveal,
        }
    }
}

struct Head {
    row: Retained<NSStackView>,
    message: Retained<NSTextField>,
    progress: Retained<NSProgressIndicator>,
    cancel: Retained<NSButton>,
    reveal: Retained<NSButton>,
    undo: Retained<NSButton>,
    redo: Retained<NSButton>,
    export: Retained<NSButton>,
}

/// `83.25` becomes `1:23.2`.
fn exact(seconds: f64) -> String {
    let tenths = (seconds * 10.0) as u64;
    format!("{}.{}", clock(tenths / 10), tenths % 10)
}
