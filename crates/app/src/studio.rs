//! The editor of one recording. It runs in its own process, so that nothing of it stays in memory
//! after its window is closed, and a problem in it cannot harm a recording.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use editor::cuts::Cuts;
use editor::export::{ExportSettings, Outcome};
use editor::log::Log;
use editor::motion::suggest_zooms;
use editor::preview::Preview;
use editor::samples::Samples;
use editor::scene::{Background, Focus, Scene, Zoom};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSNotification, NSObject, NSPoint, NSRect, NSRectEdge, NSRunLoop,
    NSRunLoopCommonModes, NSSize, NSString, NSURL, ns_string,
};
use objc2_quartz_core::{CADisplayLink, CATransaction};

use crate::controller::sentence;
use crate::crop::Crop;
use crate::export::{self, Export};
use crate::home::{Made, accent, color_view, grey, label, pin};
use crate::library;
use crate::look;
use crate::panel::{clock, icon_symbol};
use crate::panels::{self, Panels};
use crate::rail::Rail;
use crate::tracks::{self, Tracks};
use crate::widgets::{Page, icon_button, spacer, stack, text_button};

const SIZE: NSSize = NSSize::new(1320.0, 840.0);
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

const SHAPES: [(&str, Option<(u32, u32)>); 8] = [
    ("Auto", None),
    ("16:9", Some((16, 9))),
    ("9:16", Some((9, 16))),
    ("1:1", Some((1, 1))),
    ("4:3", Some((4, 3))),
    ("4:5", Some((4, 5))),
    ("16:10", Some((16, 10))),
    ("21:9", Some((21, 9))),
];
/// What the user has clicked on in the timeline, by its number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Selection {
    #[default]
    Nothing,
    Zoom(usize),
    Part(usize),
}

#[derive(Default)]
struct History {
    undo: Vec<Scene>,
    redo: Vec<Scene>,
    last: Option<Instant>,
}

pub struct Ivars {
    video: PathBuf,
    length: f64,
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
    /// What is chosen in the export options.
    choice: RefCell<Export>,
    /// The tenth of a second that is shown, and whether the video plays.
    shown: Cell<Option<(u64, bool)>>,
    views: OnceCell<Views>,
    link: OnceCell<Retained<CADisplayLink>>,
}

struct Views {
    window: Retained<NSWindow>,
    stage: Retained<NSView>,
    crop: Retained<Crop>,
    tracks: Retained<Tracks>,
    panels: Panels,
    rail: Retained<Rail>,
    shape: Retained<NSPopUpButton>,
    crop_button: Retained<NSButton>,
    /// Only there while cropping.
    whole: Retained<NSButton>,
    play: Retained<NSButton>,
    time: Retained<NSTextField>,
    length: Retained<NSTextField>,
    remove: Retained<NSButton>,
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

    unsafe impl NSApplicationDelegate for Studio {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _: &NSNotification) {
            self.launch();
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window(&self, _: &NSApplication) -> bool {
            true
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            if self.may_close() {
                self.save();
                NSApplicationTerminateReply::TerminateNow
            } else {
                NSApplicationTerminateReply::TerminateCancel
            }
        }
    }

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

        #[unsafe(method(chooseBackgroundKind:))]
        fn choose_background_kind(&self, button: &NSButton) {
            self.panels(|panels| panels.show_kind(button.tag()));
        }

        #[unsafe(method(changeValue:))]
        fn change_value(&self, control: &NSControl) {
            let value = self.panels(|panels| {
                panels.values.get(control.tag() as usize).map(|(value, _)| *value)
            });
            if let Some(value) = value.flatten() {
                let (zoom, number) = (self.selected_zoom(), control.doubleValue());
                self.change(|scene| value.write(scene, zoom, number));
            }
        }

        #[unsafe(method(choose:))]
        fn choose(&self, button: &NSButton) {
            let choice = self.panels(|panels| {
                let choices = panels.choices.borrow();
                choices.get(button.tag() as usize).map(|(choice, _)| choice.clone())
            });
            if let Some(choice) = choice.flatten() {
                self.change(|scene| choice.apply(scene));
            }
        }

        #[unsafe(method(pickColor:))]
        fn pick_color(&self, well: &NSColorWell) {
            let Some(color) = panels::color_of(well) else {
                return;
            };
            self.change(|scene| match well.tag() {
                panels::CLICK_WELL => scene.pointer.click_color = color,
                panels::CAPTION_WELL => scene.caption_look.color = color,
                _ => scene.background = Background::Color(color),
            });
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
            panel.setPrompt(Some(ns_string!("Use")));
            panel.setMessage(Some(ns_string!("Choose a picture for the background.")));
            if panel.runModal() != NSModalResponseOK {
                return;
            }
            let Some(file) = panel.URL().and_then(|url| url.to_file_path()) else {
                return;
            };
            match library::add_wallpaper(&file) {
                Ok(file) => {
                    self.panels(|panels| panels.fill_pictures(Samples::new().as_ref()));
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
            let to = zooms.get(place).map_or(self.recorded(), |next| next.start);
            let to = to.min(from + NEW_ZOOM);
            if to - from < 0.5 {
                return self.say("There is no room for a zoom here.");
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
                self.say("Move the red line to where you want to split.");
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
                        return self.say("Split the video first. The last part always stays.");
                    }
                    self.set_cuts(&cuts);
                }
                Selection::Nothing => return,
            }
            self.select(Selection::Nothing);
        }

        #[unsafe(method(suggestZooms:))]
        fn suggest(&self, _: Option<&AnyObject>) {
            let zooms = automatic_zooms(&self.ivars().video, self.recorded());
            if zooms.is_empty() {
                return self.say("There are no clicks in this recording to zoom to.");
            }
            self.set_zooms(zooms);
            self.select(Selection::Nothing);
        }

        /// The look for all new recordings.
        #[unsafe(method(keepLook:))]
        fn keep_look(&self, _: Option<&AnyObject>) {
            let result = look::keep(&self.ivars().scene.borrow());
            self.say(&match result {
                Ok(()) => "New recordings will look like this one.".into(),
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
                ("Use This Look for New Recordings", sel!(keepLook:)),
                ("Apply My Saved Look", sel!(applyLook:)),
                ("Back to the Standard Look", sel!(resetLook:)),
            ] {
                // SAFETY: `self` implements all of these, and lives as long as the app.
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
            self.say("Listening…");
            self.show_values();
            let video = self.ivars().video.clone();
            std::thread::spawn(move || {
                let result = editor::captions::transcribe(&video);
                on_main(move |studio| {
                    studio.ivars().is_listening.set(false);
                    match result {
                        Ok(captions) if captions.is_empty() => {
                            studio.say("Nobody speaks in this recording.");
                        }
                        Ok(captions) => {
                            studio.say(&format!("Added {} captions.", captions.len()));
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
            on_main(Self::fill_options);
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
            panel.setMessage(Some(ns_string!("Choose where exports are saved.")));
            panel.setPrompt(Some(ns_string!("Choose")));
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

/// Runs `action` with the editor, if this process is one.
pub fn with<T>(action: impl FnOnce(&Studio) -> T) -> Option<T> {
    let mtm = MainThreadMarker::new()?;
    let delegate = NSApplication::sharedApplication(mtm).delegate()?;
    let delegate: &AnyObject = (*delegate).as_ref();
    delegate.downcast_ref::<Studio>().map(action)
}

pub fn on_main(action: impl FnOnce(&Studio) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        with(action);
    });
}

fn automatic_zooms(video: &Path, length: f64) -> Vec<Zoom> {
    // Without a pointer log there is nothing to zoom to, which is fine.
    Log::read(video).map_or_else(|_| Vec::new(), |log| suggest_zooms(&log, length))
}

impl Studio {
    /// Opens `video` with its saved look, or with automatic zooms the first time.
    pub fn open(video: &Path, mtm: MainThreadMarker) -> Result<Retained<Self>, String> {
        let length = media::video_length(video).ok_or("this recording cannot be played")?;
        let length = length.as_secs_f64();
        // Saved again only after a change, so a file that cannot be read is not lost by looking.
        let scene = match Scene::load(video) {
            Ok(Some(scene)) => scene,
            Ok(None) => {
                let mut scene = look::kept().unwrap_or_default();
                if look::adds_zooms() {
                    scene.zooms = automatic_zooms(video, length);
                }
                scene
            }
            Err(error) => return Err(format!("the saved changes cannot be read: {error}")),
        };
        let preview = Preview::open(video, scene.clone(), length, mtm)?;
        let this = Self::alloc(mtm).set_ivars(Ivars {
            video: video.into(),
            length,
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
            choice: RefCell::new(Export::load()),
            shown: Cell::default(),
            views: OnceCell::new(),
            link: OnceCell::new(),
        });
        // SAFETY: `init` of NSObject.
        Ok(unsafe { msg_send![super(this), init] })
    }

    /// Seconds of the finished video.
    pub fn length(&self) -> f64 {
        self.ivars().preview.borrow().length()
    }

    /// Seconds of the recording.
    pub fn recorded(&self) -> f64 {
        self.ivars().length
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

    pub fn selection(&self) -> Selection {
        self.ivars().selection.get()
    }

    fn selected_zoom(&self) -> Option<usize> {
        match self.selection() {
            Selection::Zoom(number) if number < self.zooms().len() => Some(number),
            _ => None,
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

    /// Every change of the look goes through here, so that it can be seen, undone and saved.
    fn change(&self, change: impl FnOnce(&mut Scene)) {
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
        let _ = DispatchQueue::main().after(later, move || {
            with(|studio| {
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

    fn save(&self) {
        let ivars = self.ivars();
        if ivars.is_saved.get() {
            return;
        }
        let result = ivars.scene.borrow().save(&ivars.video);
        match result {
            Ok(()) => ivars.is_saved.set(true),
            Err(error) => self.say(&sentence(&format!(
                "the changes could not be saved: {error}"
            ))),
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
        views.tracks.show_time(preview.time(), preview.length());
        drop(preview);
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
        views.tracks.show_time(time, self.length());
        let is_playing = self.ivars().preview.borrow().is_playing();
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
            ("pause.fill", "Pause")
        } else {
            ("play.fill", "Play")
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
        let zoom = self.selected_zoom();
        let scene = ivars.scene.borrow();
        views.panels.show(&scene, zoom);
        let page = zoom.map_or(ivars.tab.get(), |_| panels::ZOOM_PAGE);
        for (i, panel) in views.panels.pages.iter().enumerate() {
            panel.setHidden(i != page);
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
        let title = if is_cropping { "Done" } else { "Crop" };
        views.crop_button.setTitle(&NSString::from_str(title));

        views
            .remove
            .setEnabled(self.selection() != Selection::Nothing);
        let history = ivars.history.borrow();
        views.undo.setEnabled(!history.undo.is_empty());
        views.redo.setEnabled(!history.redo.is_empty());
        let title = match (ivars.is_listening.get(), scene.captions.is_empty()) {
            (true, _) => "Listening…",
            (false, true) => "Make Captions",
            (false, false) => "Make Captions Again",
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
        drop(scene);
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

    fn may_close(&self) -> bool {
        if self.ivars().export.borrow().is_none() {
            return true;
        }
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(ns_string!("The export is not finished"));
        alert.setInformativeText(ns_string!("Closing the editor stops it."));
        alert.addButtonWithTitle(ns_string!("Keep Exporting"));
        alert.addButtonWithTitle(ns_string!("Stop and Close"));
        alert.runModal() == NSAlertSecondButtonReturn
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
        self.say("Exporting…");
        let stop = Arc::new(AtomicBool::new(false));
        *self.ivars().export.borrow_mut() = Some(stop.clone());
        self.show_progress(0.0);
        self.show_export();
        let (video, scene) = (
            self.ivars().video.clone(),
            self.ivars().scene.borrow().clone(),
        );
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
                    on_main(move |studio| studio.show_progress(part.into()));
                }
                !stop.load(Ordering::Relaxed)
            });
            let result = result.and_then(|outcome| {
                if outcome == Outcome::Finished {
                    std::fs::rename(&draft, &to).map_err(|error| error.to_string())?;
                }
                Ok(outcome)
            });
            on_main(move |studio| studio.finish_export(result, to));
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
                self.say(&format!("Saved {name}"));
                *self.ivars().exported.borrow_mut() = Some(file);
                self.show_export();
            }
            Ok(Outcome::Cancelled) => self.say("The export was stopped."),
            Err(reason) => self.say(&sentence(&format!("the export failed: {reason}"))),
        }
    }

    fn launch(&self) {
        let views = self.ivars().views.get_or_init(|| self.build());
        self.add_menu();
        // SAFETY: `tick:` takes the link, and `self` lives as long as the app.
        let link = unsafe {
            views
                .stage
                .displayLinkWithTarget_selector(self, sel!(tick:))
        };
        // SAFETY: a constant.
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
        let _ = self.ivars().link.set(link);
        let app = NSApplication::sharedApplication(self.mtm());
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        views.window.makeKeyAndOrderFront(None);
        // The user has just stopped a recording or clicked on one, maybe while another app was in
        // front. macOS would leave that one there if it is only asked politely.
        views.window.orderFrontRegardless();
        #[expect(
            deprecated,
            reason = "the replacement cannot bring a new process to the front"
        )]
        app.activateIgnoringOtherApps(true);
        self.fit();
        self.show_values();
        self.show_export();
        self.show_time();
        // The window is on screen now. Samples and pictures follow.
        on_main(|studio| {
            studio.panels(|panels| panels.fill(&studio.ivars().scene.borrow()));
            studio.show_values();
            studio.load_pictures();
        });
    }

    /// Makes the small pictures of the timeline.
    fn load_pictures(&self) {
        let (video, length) = (self.ivars().video.clone(), self.recorded());
        std::thread::spawn(move || {
            let step = length / tracks::PICTURES as f64;
            let moments: Vec<_> = (0..tracks::PICTURES)
                .map(|number| (number as f64 + 0.5) * step)
                .collect();
            media::thumbnails(&video, 180.0, &moments, |number, picture| {
                let picture = Made(picture);
                on_main(move |studio| {
                    let picture = NSImage::initWithCGImage_size(
                        <NSImage as objc2::AnyThread>::alloc(),
                        &{ picture }.0,
                        NSSize::ZERO,
                    );
                    if let Some(views) = studio.ivars().views.get() {
                        views.tracks.set_picture(number, picture);
                    }
                });
                true
            });
        });
    }

    fn add_menu(&self) {
        let mtm = self.mtm();
        let bar = NSMenu::new(mtm);
        let command = NSEventModifierFlags::Command;
        let none = NSEventModifierFlags(0);
        for (title, items) in [
            (
                "Frame Recorder",
                &[
                    ("Close", sel!(performClose:), "w", command),
                    ("Quit", sel!(terminate:), "q", command),
                ][..],
            ),
            (
                "Edit",
                &[
                    ("Undo", sel!(undoChange:), "z", command),
                    ("Redo", sel!(redoChange:), "Z", command),
                    ("Add Zoom", sel!(addZoom:), "z", none),
                    ("Split", sel!(splitVideo:), "b", command),
                    ("Remove", sel!(removeSelected:), "\u{8}", none),
                    ("Cut", sel!(cut:), "x", command),
                    ("Copy", sel!(copy:), "c", command),
                    ("Paste", sel!(paste:), "v", command),
                    ("Select All", sel!(selectAll:), "a", command),
                ],
            ),
            (
                "Video",
                &[
                    ("Play or Pause", sel!(togglePlay:), " ", none),
                    ("Export…", sel!(exportVideo:), "e", command),
                ],
            ),
        ] {
            let title = NSString::from_str(title);
            let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
            for (title, action, key, modifiers) in items {
                // SAFETY: every one of these actions takes the sender.
                let item = unsafe {
                    menu.addItemWithTitle_action_keyEquivalent(
                        &NSString::from_str(title),
                        Some(*action),
                        &NSString::from_str(key),
                    )
                };
                item.setKeyEquivalentModifierMask(*modifiers);
            }
            let item = NSMenuItem::new(mtm);
            item.setSubmenu(Some(&menu));
            bar.addItem(&item);
        }
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&bar));
    }

    fn button(&self, title: &str, action: Sel) -> Retained<NSButton> {
        // SAFETY: `self` implements every action used here, and lives as long as the app.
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
        let cancel = self.button("Stop", sel!(cancelExport:));
        let reveal = self.button("Show in Finder", sel!(revealExport:));
        let undo = self.icon("arrow.uturn.backward", "Undo", sel!(undoChange:));
        let redo = self.icon("arrow.uturn.forward", "Redo", sel!(redoChange:));
        let size = NSSize::new(96.0, 32.0);
        let export = text_button("Export", size, self, sel!(exportVideo:), mtm);
        color_view(&export, &accent(), 8.0);
        export.setContentTintColor(Some(&grey(1.0)));
        let row = stack(
            &[
                &name, &message, &progress, &cancel, &reveal, &undo, &redo, &export,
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

    fn build(&self) -> Views {
        let mtm = self.mtm();
        let head = self.build_head();
        let has_facecam = self.ivars().preview.borrow().has_facecam();
        let panels = Panels::new(self, has_facecam, mtm);

        // On the left: a button for each panel.
        let tabs: Vec<_> = panels::TABS
            .iter()
            .enumerate()
            .map(|(i, (icon, name))| {
                let button = self.icon(icon, name, sel!(chooseTab:));
                button.setTag(i as isize);
                button
            })
            .collect();
        let looks = self.icon("bookmark", "Looks", sel!(showLooks:));
        let space = spacer(mtm);
        let mut icons = tabs;
        icons.push(looks);
        let rail = Rail::new(icons, panels::TABS.len(), &space, mtm);
        let side = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        color_view(&side, &grey(0.1), 16.0);
        for page in &panels.pages {
            pin(page, &side, [4.0, 0.0, 4.0, 0.0]);
        }

        // Above the video.
        let shape =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        for (name, _) in SHAPES {
            shape.addItemWithTitle(&NSString::from_str(name));
        }
        shape.setBordered(false);
        shape.setToolTip(Some(ns_string!("Shape of the video")));
        // SAFETY: `self` implements the action, and lives as long as the app.
        unsafe {
            shape.setTarget(Some(self));
            shape.setAction(Some(sel!(chooseShape:)));
        }
        let shape_name = label("Shape:", 12.0, false, 0.7, mtm);
        let crop_button = self.button("Crop", sel!(toggleCrop:));
        let whole = self.button("Whole Picture", sel!(cropNothing:));
        let above = stack(
            &[&shape_name, &shape, &crop_button, &whole],
            true,
            10.0,
            mtm,
        );

        let stage = Page::new(mtm);
        color_view(&stage, &grey(0.03), 0.0);
        if let Some(layer) = stage.layer() {
            layer.addSublayer(&self.ivars().preview.borrow().layer);
        }
        let crop = Crop::new(mtm);
        crop.setWantsLayer(true);
        stage.addSubview(&crop);

        // Below the video.
        let zoom = self.icon("plus.magnifyingglass", "Add a zoom", sel!(addZoom:));
        let split = self.icon("scissors", "Split here", sel!(splitVideo:));
        let wand = self.icon("wand.and.stars", "Zoom to all clicks", sel!(suggestZooms:));
        let captions = self.button("Make Captions", sel!(makeCaptions:));
        let left = stack(&[&zoom, &split, &wand, &captions], true, 6.0, mtm);
        let time = label("0:00.0", 12.0, false, 0.75, mtm);
        let length = label("0:00.0", 12.0, false, 0.45, mtm);
        for text in [&time, &length] {
            // SAFETY: a constant.
            let weight = unsafe { NSFontWeightRegular };
            text.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
                12.0, weight,
            )));
        }
        let first = self.icon("backward.end.fill", "Go to the start", sel!(goToStart:));
        let last = self.icon("forward.end.fill", "Go to the end", sel!(goToEnd:));
        let play = self.icon("play.fill", "Play", sel!(togglePlay:));
        color_view(&play, &grey(1.0), 16.0);
        play.setContentTintColor(Some(&grey(0.05)));
        let player = stack(&[&time, &first, &play, &last, &length], true, 12.0, mtm);
        let remove = self.icon("trash", "Remove what is selected", sel!(removeSelected:));

        let tracks = Tracks::new(mtm);
        color_view(&tracks, &grey(0.07), 12.0);

        let all = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, SIZE));
        color_view(&all, &grey(0.03), 0.0);
        let parts: [&NSView; 9] = [
            &head.row, &rail, &side, &above, &stage, &left, &player, &remove, &tracks,
        ];
        for part in parts {
            part.setTranslatesAutoresizingMaskIntoConstraints(false);
            all.addSubview(part);
        }
        let (top, bottom) = (all.topAnchor(), all.bottomAnchor());
        let (start, end) = (all.leadingAnchor(), all.trailingAnchor());
        let constraints = [
            head.row
                .centerYAnchor()
                .constraintEqualToAnchor_constant(&top, HEAD / 2.0),
            // Next to the buttons that close and resize the window.
            head.row
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&start, 86.0),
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
            tracks
                .heightAnchor()
                .constraintEqualToConstant(tracks::HEIGHT),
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
            player
                .centerXAnchor()
                .constraintEqualToAnchor(&stage.centerXAnchor()),
            player
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&tracks.topAnchor(), -10.0),
            left.leadingAnchor()
                .constraintEqualToAnchor(&stage.leadingAnchor()),
            left.centerYAnchor()
                .constraintEqualToAnchor(&player.centerYAnchor()),
            remove
                .trailingAnchor()
                .constraintEqualToAnchor(&stage.trailingAnchor()),
            remove
                .centerYAnchor()
                .constraintEqualToAnchor(&player.centerYAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints));

        let window = crate::home::dark_window(&self.name(), &all, SIZE, MIN_SIZE, mtm);
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        all.layoutSubtreeIfNeeded();
        let options = NSPopover::new(mtm);
        options.setBehavior(NSPopoverBehavior::Transient);
        // SAFETY: a constant.
        let dark = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) };
        options.setAppearance(dark.as_deref());
        options.setContentViewController(Some(&NSViewController::new(mtm)));
        Views {
            window,
            stage: Retained::into_super(stage),
            crop,
            tracks,
            panels,
            rail,
            shape,
            crop_button,
            whole,
            play,
            time,
            length,
            remove,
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
