//! The app: its menu bar item, its controls and what they do.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc::Sender;

use capture::{Camera, Codec, Microphone, Permission, RecordSettings, Sense};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSNotification, NSNumber, NSObject, NSString, NSURL, NSUserDefaults, ns_string,
};

use crate::area::{Area, Selection};
use crate::bubble::Bubble;
use crate::controller::{self, Command as Order, Event, Request, State, Target, sentence};
use crate::home::Home;
use crate::hotkey::HotKey;
use crate::lang::{self, fill, t};
use crate::library;
use crate::panel::{Panel, View, clock, symbol};
use crate::settings::{
    FIXED_POINTER, FORMAT, H264, HIDE_CONTROLS, HOT_KEY, NO_EDITOR, NO_LIBRARY, NOT_IN_DOCK,
    NOT_IN_DOCK_WHILE_RECORDING, RATE, SYSTEM_AUDIO, Settings,
};
use crate::shortcuts::{self, Global};
use crate::studio::Studio;

const SCREEN_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";
const MICROPHONE_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";

const CAMERA_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera";

/// Settings that are kept between launches. These are off at first.
const MICROPHONE: &str = "microphone";
const CAMERA: &str = "camera";

/// The ID of the chosen microphone. Not set for the system's default.
const MICROPHONE_ID: &str = "microphoneID";
/// The ID of the chosen camera. Not set for the one macOS prefers.
const CAMERA_ID: &str = "cameraID";
/// Seconds, as text.
const COUNTDOWN: &str = "countdown";
const COUNTDOWNS: [u64; 4] = [0, 3, 5, 10];
const DEFAULT_COUNTDOWN: u64 = 3;

const MICROPHONE_MENU: &str = "Microphone";
const CAMERA_MENU: &str = "Camera";
const COUNTDOWN_MENU: &str = "Countdown";

pub fn setting(name: &str) -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(name))
}

pub fn set_setting(name: &str, value: bool) {
    NSUserDefaults::standardUserDefaults().setBool_forKey(value, &NSString::from_str(name));
}

fn toggle_setting(name: &str) {
    set_setting(name, !setting(name));
}

/// The ID that a menu item for a microphone or a camera carries.
fn chosen_id(item: &NSMenuItem) -> Option<String> {
    let id = item.representedObject()?.downcast::<NSString>().ok()?;
    Some(id.to_string())
}

pub fn text_setting(name: &str) -> Option<String> {
    let defaults = NSUserDefaults::standardUserDefaults();
    let text = defaults.stringForKey(&NSString::from_str(name))?;
    Some(text.to_string())
}

pub fn set_text_setting(name: &str, text: Option<&str>) {
    let defaults = NSUserDefaults::standardUserDefaults();
    let name = NSString::from_str(name);
    match text {
        // SAFETY: a string is a valid setting.
        Some(text) => unsafe {
            defaults.setObject_forKey(Some(&NSString::from_str(text)), &name);
        },
        None => defaults.removeObjectForKey(&name),
    }
}

fn countdown() -> u64 {
    let chosen = text_setting(COUNTDOWN).and_then(|text| text.parse().ok());
    chosen.unwrap_or(DEFAULT_COUNTDOWN)
}

pub fn open_settings_page(page: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(page)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

pub struct Ivars {
    /// Built again for another language.
    panel: RefCell<Option<Rc<Panel>>>,
    home: OnceCell<Retained<Home>>,
    hot_key: RefCell<Option<HotKey>>,
    /// The one that marks a zoom, while something is recorded.
    zoom_key: RefCell<Option<HotKey>>,
    /// The editor, while a recording is open in it.
    studio: RefCell<Option<Retained<Studio>>>,
    /// The controls were hidden for the editor, and come back when it is closed.
    is_hidden_for_editor: Cell<bool>,
    /// The menu of the menu bar item and of the options button.
    menu: OnceCell<Retained<NSMenu>>,
    item: OnceCell<Retained<NSStatusItem>>,
    commands: OnceCell<Sender<Order>>,
    state: Cell<State>,
    seconds: Cell<u64>,
    has_permission: Cell<bool>,
    /// What to record, and its name.
    target: RefCell<(Target, String)>,
    /// The area that was selected last, to come back to.
    area: Cell<Option<Area>>,
    selection: RefCell<Option<Selection>>,
    /// The camera and its floating picture, while it is on.
    bubble: RefCell<Option<Bubble>>,
    message: RefCell<Option<String>>,
    /// The last recording, while the message is about it.
    last: RefCell<Option<PathBuf>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderApp"]
    #[ivars = Ivars]
    pub struct App;

    unsafe impl NSObjectProtocol for App {}

    unsafe impl NSApplicationDelegate for App {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _: &NSNotification) {
            self.launch();
        }

        #[unsafe(method(applicationDidChangeScreenParameters:))]
        fn did_change_screens(&self, _: &NSNotification) {
            self.check_screens();
        }

        // Opening the app again brings the controls back.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _: &NSApplication, _: bool) -> bool {
            self.show_controls();
            false
        }

        // A recording in progress is saved first.
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            if let Some(studio) = self.studio() {
                if !studio.may_close() {
                    return NSApplicationTerminateReply::TerminateCancel;
                }
                studio.save();
            }
            if self.ivars().state.get() == State::Idle {
                return NSApplicationTerminateReply::TerminateNow;
            }
            self.send(Order::Quit);
            NSApplicationTerminateReply::TerminateLater
        }
    }

    unsafe impl NSMenuDelegate for App {
        // Called right before a menu opens, so that it is always up to date.
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            let panel = self.panel();
            let source = panel.source.menu();
            if source.is_some_and(|source| std::ptr::eq(&*source, menu)) {
                self.fill_source_menu(menu);
            } else {
                self.fill_main_menu(menu);
            }
        }
    }

    impl App {
        #[unsafe(method(toggleRecording:))]
        fn toggle_recording(&self, _: Option<&AnyObject>) {
            self.start_or_stop();
        }

        #[unsafe(method(stopRecording:))]
        fn stop_recording(&self, _: Option<&AnyObject>) {
            self.send(Order::Stop);
        }

        #[unsafe(method(discardRecording:))]
        fn discard_recording(&self, _: Option<&AnyObject>) {
            self.send(Order::Discard);
        }

        #[unsafe(method(togglePause:))]
        fn toggle_pause(&self, _: Option<&AnyObject>) {
            match self.ivars().state.get() {
                State::Recording => self.send(Order::Pause),
                State::Paused => self.send(Order::Resume),
                _ => {}
            }
        }

        #[unsafe(method(chooseSource:))]
        fn choose_source(&self, sender: &NSPopUpButton) {
            let Some(item) = sender.selectedItem() else {
                return;
            };
            if item.tag() == SELECT_AREA {
                // The choice stays as it was until an area is selected.
                self.show_target();
                self.select_area();
            } else if let Some(area) = self.ivars().area.get().filter(|_| item.tag() == LAST_AREA) {
                self.choose_area(area);
            } else {
                let target = target_of_tag(item.tag());
                *self.ivars().target.borrow_mut() = (target, item.title().to_string());
                self.show_target();
            }
        }

        #[unsafe(method(showMicrophones:))]
        fn show_microphones(&self, button: &NSButton) {
            self.open_menu(MICROPHONE_MENU, button);
        }

        #[unsafe(method(showCameras:))]
        fn show_cameras(&self, button: &NSButton) {
            self.open_menu(CAMERA_MENU, button);
        }

        #[unsafe(method(showCountdowns:))]
        fn show_countdowns(&self, button: &NSButton) {
            self.open_menu(COUNTDOWN_MENU, button);
        }

        #[unsafe(method(turnMicrophoneOff:))]
        fn turn_microphone_off(&self, _: Option<&AnyObject>) {
            set_setting(MICROPHONE, false);
            self.update();
        }

        /// The item carries the ID, or nothing for the system's default.
        #[unsafe(method(chooseMicrophone:))]
        fn choose_microphone(&self, item: &NSMenuItem) {
            set_text_setting(MICROPHONE_ID, chosen_id(item).as_deref());
            self.turn_on(Sense::Microphone);
        }

        #[unsafe(method(turnCameraOff:))]
        fn turn_camera_off(&self, _: Option<&AnyObject>) {
            set_setting(CAMERA, false);
            self.update_camera();
            self.update();
        }

        #[unsafe(method(chooseCamera:))]
        fn choose_camera(&self, item: &NSMenuItem) {
            set_text_setting(CAMERA_ID, chosen_id(item).as_deref());
            self.ivars().bubble.take();
            self.turn_on(Sense::Camera);
        }

        #[unsafe(method(chooseCountdown:))]
        fn choose_countdown(&self, item: &NSMenuItem) {
            set_text_setting(COUNTDOWN, Some(&item.tag().to_string()));
            self.update();
        }

        #[unsafe(method(showOptions:))]
        fn show_options(&self, _: Option<&AnyObject>) {
            let menu = NSMenu::new(self.mtm());
            // Its height is only known once it is filled.
            self.add_options(&menu);
            self.panel().open_menu(&menu, &self.panel().options);
        }

        #[unsafe(method(showRecordings:))]
        fn show_recordings(&self, _: Option<&AnyObject>) {
            // Later, because a button of the editor may be what caused this.
            on_main(|app| {
                if app.leave_editor() {
                    app.home().show();
                }
            });
        }

        /// Makes room for whatever will be recorded.
        #[unsafe(method(newRecording:))]
        fn new_recording(&self, _: Option<&AnyObject>) {
            self.home().close();
            self.show_controls();
        }

        #[unsafe(method(showSettings:))]
        fn show_settings(&self, _: Option<&AnyObject>) {
            if self.leave_editor() {
                self.home().show_settings();
            }
        }

        #[unsafe(method(editLast:))]
        fn edit_last(&self, _: Option<&AnyObject>) {
            let last = self.ivars().last.borrow().clone();
            if let Some(last) = last {
                self.edit(&last);
            }
        }

        #[unsafe(method(chooseFolder:))]
        fn choose_folder(&self, _: Option<&AnyObject>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            panel.setCanChooseFiles(false);
            panel.setCanChooseDirectories(true);
            panel.setCanCreateDirectories(true);
            let message = t("Choose where new recordings are saved.");
            panel.setMessage(Some(&NSString::from_str(message)));
            panel.setPrompt(Some(&NSString::from_str(t("Choose"))));
            NSApplication::sharedApplication(self.mtm()).activate();
            if panel.runModal() == NSModalResponseOK
                && let Some(folder) = panel.URL().and_then(|url| url.to_file_path())
            {
                library::choose_folder(Some(&folder));
                self.home().refresh();
                self.update();
            }
        }

        #[unsafe(method(useDefaultFolder:))]
        fn use_default_folder(&self, _: Option<&AnyObject>) {
            library::choose_folder(None);
            self.home().refresh();
            self.update();
        }

        #[unsafe(method(toggleAudio:))]
        fn toggle_audio(&self, _: Option<&AnyObject>) {
            toggle_setting(SYSTEM_AUDIO);
            self.update();
        }

        #[unsafe(method(togglePointer:))]
        fn toggle_pointer(&self, _: Option<&AnyObject>) {
            toggle_setting(FIXED_POINTER);
            self.update();
        }

        #[unsafe(method(toggleHiding:))]
        fn toggle_hiding(&self, _: Option<&AnyObject>) {
            toggle_setting(HIDE_CONTROLS);
            self.update();
        }

        #[unsafe(method(toggleControls:))]
        fn toggle_controls(&self, _: Option<&AnyObject>) {
            if self.panel().is_visible() {
                self.panel().hide();
                self.update_camera();
            } else {
                self.show_controls();
            }
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _: Option<&AnyObject>) {
            // The first request adds the app to the list in System Settings.
            capture::request_permission();
            open_settings_page(SCREEN_SETTINGS);
        }

        #[unsafe(method(reopen:))]
        fn reopen(&self, _: Option<&AnyObject>) {
            self.reopen_app();
        }

        #[unsafe(method(openFolder:))]
        fn open_folder(&self, _: Option<&AnyObject>) {
            match library::folder() {
                Ok(folder) => {
                    if let Some(url) = NSURL::from_directory_path(folder) {
                        NSWorkspace::sharedWorkspace().openURL(&url);
                    }
                }
                Err(error) => self.say(sentence(&error.to_string()), None),
            }
        }
    }
);

/// The start of a title that would make a menu too wide.
fn shortened(title: &str) -> String {
    const LONGEST: usize = 60;
    match title.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", title[..end].trim_end()),
        None => title.into(),
    }
}

/// Menu items carry their target as a number: displays as their ID, windows as its negative, and
/// these two.
const SELECT_AREA: isize = isize::MAX;
const LAST_AREA: isize = isize::MAX - 1;

fn tag_of_target(target: Target) -> isize {
    match target {
        Target::Display(id) => id as isize,
        Target::Window(id) => -(id as isize),
        Target::Area(_) => LAST_AREA,
    }
}

/// The display or window of a menu item.
fn target_of_tag(tag: isize) -> Target {
    let id = tag.unsigned_abs() as u32;
    if tag < 0 {
        Target::Window(id)
    } else {
        Target::Display(id)
    }
}

fn name_of_area(area: Area) -> String {
    fill(
        t("Area, {} × {}"),
        &[&area.width.to_string(), &area.height.to_string()],
    )
}

fn display_of(screen: &NSScreen) -> Option<u32> {
    let number = screen
        .deviceDescription()
        .objectForKey(ns_string!("NSScreenNumber"))?;
    Some(number.downcast::<NSNumber>().ok()?.as_u32())
}

/// The connected screens with their names. Unlike `capture::displays`, this needs no permission.
fn screens(mtm: MainThreadMarker) -> Vec<(Target, String)> {
    let screens = NSScreen::screens(mtm);
    let screens = screens.iter().filter_map(|screen| {
        let name = screen.localizedName().to_string();
        Some((Target::Display(display_of(&screen)?), name))
    });
    screens.collect()
}

/// Runs `action` with the app, if this is its main thread.
pub fn with<T>(action: impl FnOnce(&App) -> T) -> Option<T> {
    let mtm = MainThreadMarker::new()?;
    let delegate = NSApplication::sharedApplication(mtm).delegate()?;
    let delegate: &AnyObject = (*delegate).as_ref();
    delegate.downcast_ref::<App>().map(action)
}

/// Runs `action` with the app on the main thread, soon.
pub fn on_main(action: impl FnOnce(&App) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        with(action);
    });
}

impl App {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let main = screens(mtm).into_iter().next();
        let app = Self::alloc(mtm).set_ivars(Ivars {
            panel: RefCell::default(),
            home: OnceCell::new(),
            hot_key: RefCell::default(),
            zoom_key: RefCell::default(),
            studio: RefCell::default(),
            is_hidden_for_editor: Cell::default(),
            menu: OnceCell::new(),
            item: OnceCell::new(),
            commands: OnceCell::new(),
            state: Cell::default(),
            seconds: Cell::default(),
            has_permission: Cell::new(true),
            target: RefCell::new(main.unwrap_or((Target::Display(0), t("No display").into()))),
            area: Cell::default(),
            selection: RefCell::default(),
            bubble: RefCell::default(),
            message: RefCell::default(),
            last: RefCell::default(),
        });
        // SAFETY: `init` of NSObject.
        unsafe { msg_send![super(app), init] }
    }

    fn panel(&self) -> Rc<Panel> {
        let panel = &mut *self.ivars().panel.borrow_mut();
        let panel = panel.get_or_insert_with(|| {
            let panel = Panel::new(self, self.mtm());
            if let Some(menu) = panel.source.menu() {
                menu.setDelegate(Some(ProtocolObject::from_ref(self)));
            }
            Rc::new(panel)
        });
        panel.clone()
    }

    pub fn studio(&self) -> Option<Retained<Studio>> {
        self.ivars().studio.borrow().clone()
    }

    /// Opens `video` in the editor, which takes the place of the library in its window.
    pub fn edit(&self, video: &Path) {
        if self.studio().is_some_and(|studio| studio.video() == video) {
            return self.home().bring_to_front();
        }
        if !self.leave_editor() {
            return;
        }
        match Studio::open(video, self.mtm()) {
            Ok(studio) => {
                *self.ivars().studio.borrow_mut() = Some(studio.clone());
                self.home().show_editor(&studio);
                self.update_dock(true);
                self.home().bring_to_front();
            }
            Err(reason) => {
                let alert = NSAlert::new(self.mtm());
                let title = NSString::from_str(t("The recording cannot be edited"));
                alert.setMessageText(&title);
                alert.setInformativeText(&NSString::from_str(&sentence(&reason)));
                NSApplication::sharedApplication(self.mtm()).activate();
                alert.runModal();
            }
        }
    }

    /// Closes the editor, if one is open. Says no if the user wants to wait for an export.
    fn leave_editor(&self) -> bool {
        let may_leave = self.studio().is_none_or(|studio| studio.may_close());
        if may_leave {
            self.close_editor();
        }
        may_leave
    }

    /// Puts the library back into the window, whether it is still open or not.
    pub fn close_editor(&self) {
        let Some(studio) = self.ivars().studio.take() else {
            return;
        };
        studio.close();
        self.home().hide_editor();
        self.add_shortcuts();
        self.windows_changed();
        if self.ivars().is_hidden_for_editor.take() {
            self.show_controls();
        }
    }

    /// Goes straight from a recording to its editor. The controls would cover its timeline.
    fn edit_new(&self, video: &Path) {
        self.say(None, None);
        // Closes the editor before, which brings the controls back.
        self.edit(video);
        if self.studio().is_some() {
            self.panel().hide();
            self.update_camera();
            self.ivars().is_hidden_for_editor.set(true);
        }
    }

    pub fn settings(&self) -> &Settings {
        self.home().settings()
    }

    pub fn windows_changed(&self) {
        let home = self.ivars().home.get();
        self.update_dock(home.is_some_and(|home| home.is_visible()));
    }

    /// Without a window, the app lives in the menu bar only.
    pub fn update_dock(&self, has_window: bool) {
        let is_recording = self.ivars().state.get() != State::Idle;
        let is_hidden =
            setting(NOT_IN_DOCK) || is_recording && setting(NOT_IN_DOCK_WHILE_RECORDING);
        let policy = if has_window && !is_hidden {
            NSApplicationActivationPolicy::Regular
        } else {
            NSApplicationActivationPolicy::Accessory
        };
        let app = NSApplication::sharedApplication(self.mtm());
        if app.activationPolicy() != policy {
            app.setActivationPolicy(policy);
        }
    }

    /// Applies what was changed in the settings window.
    pub fn settings_changed(&self) {
        self.update_controls();
        self.windows_changed();
    }

    /// Registers the shortcut that starts and stops a recording again, as it is set now. Says
    /// whether that worked.
    pub fn update_hot_key(&self) -> bool {
        let hot_key = &mut *self.ivars().hot_key.borrow_mut();
        // The old one goes first, because it may have the same keys.
        *hot_key = None;
        let is_wanted = setting(HOT_KEY);
        if is_wanted {
            let which = Global::StartStop;
            *hot_key = HotKey::new(which, &shortcuts::global(which));
        }
        hot_key.is_some() == is_wanted
    }

    /// Other apps can use its keys whenever nothing is recorded.
    fn update_zoom_key(&self) {
        let is_wanted = self.ivars().state.get() == State::Recording;
        let zoom_key = &mut *self.ivars().zoom_key.borrow_mut();
        if zoom_key.is_some() != is_wanted {
            let which = Global::MarkZoom;
            let new = || HotKey::new(which, &shortcuts::global(which));
            *zoom_key = is_wanted.then(new).flatten();
        }
    }

    /// The user wants a zoom to where the pointer is now.
    pub fn mark_zoom(&self) {
        self.send(Order::MarkZoom);
        self.panel().flash();
    }

    /// Until the next update, its keys reach the settings, which wait for some.
    pub fn pause_hot_key(&self) {
        self.ivars().hot_key.take();
    }

    /// Shows everything that is open in the language that is set now.
    pub fn language_changed(&self) {
        if !lang::update() {
            return;
        }
        self.add_shortcuts();
        let target = self.ivars().target.borrow().0;
        if let Target::Area(area) = target {
            self.choose_area(area);
        }
        let old = self.ivars().panel.take();
        if let Some(old) = old {
            self.show_target();
            self.update_controls();
            self.panel().replace(&old);
        }
        self.home().rebuild();
    }

    pub fn start_or_stop(&self) {
        match self.ivars().state.get() {
            State::Idle => self.start(),
            State::Starting | State::Saving => {}
            _ => self.send(Order::Stop),
        }
    }

    pub fn countdown_menu(&self) -> Retained<NSMenu> {
        let menu = NSMenu::new(self.mtm());
        self.fill_countdown_menu(&menu);
        menu
    }

    pub fn microphone_menu(&self) -> Retained<NSMenu> {
        let menu = NSMenu::new(self.mtm());
        self.fill_microphone_menu(&menu);
        menu
    }

    pub fn camera_menu(&self) -> Retained<NSMenu> {
        let menu = NSMenu::new(self.mtm());
        self.fill_camera_menu(&menu);
        menu
    }

    pub fn home(&self) -> &Home {
        let home = &self.ivars().home;
        home.get_or_init(|| Home::new(self.mtm()))
    }

    fn menu(&self) -> &NSMenu {
        self.ivars().menu.get_or_init(|| {
            let menu = NSMenu::new(self.mtm());
            menu.setDelegate(Some(ProtocolObject::from_ref(self)));
            menu
        })
    }

    /// Asks for the permission if necessary.
    fn turn_on(&self, sense: Sense) {
        let (name, request, settings) = match sense {
            Sense::Microphone => (
                MICROPHONE,
                t("Allow the microphone for Frame Recorder in System Settings."),
                MICROPHONE_SETTINGS,
            ),
            Sense::Camera => (
                CAMERA,
                t("Allow the camera for Frame Recorder in System Settings."),
                CAMERA_SETTINGS,
            ),
        };
        match sense.permission() {
            Permission::Allowed => {
                set_setting(name, true);
                self.say(None, None);
                self.update_camera();
            }
            Permission::NotAsked => {
                sense.request(move |_| on_main(move |app| app.turn_on(sense)));
            }
            Permission::Refused => {
                set_setting(name, false);
                self.say(request.to_string(), None);
                open_settings_page(settings);
            }
        }
    }

    /// Turns the camera on or off. It is only on while its picture can be seen or is recorded.
    fn update_camera(&self) {
        let is_used = self.panel().is_visible() || self.ivars().state.get() != State::Idle;
        let is_on = setting(CAMERA) && is_used && Sense::Camera.permission() == Permission::Allowed;
        if !is_on {
            self.ivars().bubble.take();
        } else if self.ivars().bubble.borrow().is_none() {
            match Camera::start(text_setting(CAMERA_ID).as_deref()) {
                Ok(camera) => {
                    let bubble = Bubble::new(camera, self.mtm());
                    *self.ivars().bubble.borrow_mut() = Some(bubble);
                }
                Err(reason) => {
                    set_setting(CAMERA, false);
                    self.say(sentence(&reason), None);
                }
            }
        }
    }

    fn show_controls(&self) {
        self.panel().show();
        self.update_camera();
    }

    fn open_menu(&self, title: &str, button: &NSButton) {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(self.mtm()), &NSString::from_str(title));
        // Filled right away, because its height is needed to put it above the button.
        match title {
            MICROPHONE_MENU => self.fill_microphone_menu(&menu),
            CAMERA_MENU => self.fill_camera_menu(&menu),
            _ => self.fill_countdown_menu(&menu),
        }
        self.panel().open_menu(&menu, button);
    }

    fn send(&self, command: Order) {
        let commands = self
            .ivars()
            .commands
            .get_or_init(|| controller::spawn(|event| on_main(move |app| app.handle(event))));
        // The controller only stops when this sender is gone.
        let _ = commands.send(command);
    }

    /// Shows the controls first. Everything else waits until they are on screen.
    fn launch(&self) {
        // Nobody wants a camera that turns itself on.
        set_setting(CAMERA, false);
        let panel = self.panel();
        self.show_target();
        self.update();
        panel.place(self.mtm());
        panel.show();
        on_main(|app| {
            app.add_menu_bar_item();
            app.add_shortcuts();
            app.check_permission();
            app.update_camera();
            if !setting(NO_LIBRARY) {
                app.home().show();
            }
            if !app.update_hot_key() {
                set_setting(HOT_KEY, false);
            }
            app.send(Order::Recover);
        });
    }

    fn add_menu_bar_item(&self) {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        item.setMenu(Some(self.menu()));
        if let Some(button) = item.button(self.mtm()) {
            button.setImagePosition(NSCellImagePosition::ImageLeading);
        }
        let _ = self.ivars().item.set(item);
        self.update_menu_bar_item();
    }

    /// The menu of the library window, with its keyboard shortcuts.
    fn add_shortcuts(&self) {
        let mtm = self.mtm();
        let bar = NSMenu::new(mtm);
        let menu = self.add_submenu(&bar, "Frame Recorder");
        for (title, action, key) in [
            (t("Settings…"), sel!(showSettings:), ","),
            (t("Quit"), sel!(terminate:), "q"),
            (t("Close"), sel!(performClose:), "w"),
            (t("Play"), sel!(playRecording:), "o"),
            (t("Move to Trash"), sel!(trashRecording:), "\u{8}"),
            (t("Cut"), sel!(cut:), "x"),
            (t("Copy"), sel!(copy:), "c"),
            (t("Paste"), sel!(paste:), "v"),
            (t("Select All"), sel!(selectAll:), "a"),
        ] {
            // No target: the action goes to whatever has the keyboard.
            // SAFETY: every one of these actions takes the sender.
            unsafe {
                menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(title),
                    Some(action),
                    &NSString::from_str(key),
                );
            }
        }
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&bar));
    }

    fn check_permission(&self) {
        let has_permission = capture::has_permission();
        if self.ivars().has_permission.replace(has_permission) != has_permission {
            self.update();
        }
    }

    /// Puts things right after a screen was connected or disconnected.
    fn check_screens(&self) {
        let screens = screens(self.mtm());
        // The overlays no longer fit the screens.
        self.ivars().selection.take();
        let is_gone = |display: u32| {
            let display = Target::Display(display);
            !screens.iter().any(|(target, _)| *target == display)
        };
        if self.ivars().area.get().is_some_and(|a| is_gone(a.display)) {
            self.ivars().area.set(None);
        }
        let is_gone = match self.ivars().target.borrow().0 {
            Target::Display(display) | Target::Area(Area { display, .. }) => is_gone(display),
            Target::Window(_) => false,
        };
        if is_gone && let Some(main) = screens.into_iter().next() {
            *self.ivars().target.borrow_mut() = main;
            self.show_target();
        }
        if self.panel().is_visible() && !self.panel().is_on_screen() {
            self.panel().place(self.mtm());
        }
    }

    fn start(&self) {
        self.check_permission();
        if !self.ivars().has_permission.get() {
            return self.panel().show();
        }
        self.say(None, None);
        let microphone = setting(MICROPHONE)
            .then(|| text_setting(MICROPHONE_ID).map_or(Microphone::Default, Microphone::Device));
        let camera = self
            .ivars()
            .bubble
            .borrow()
            .as_ref()
            .map(|b| b.camera.clone());
        let settings = RecordSettings {
            microphone,
            system_audio: setting(SYSTEM_AUDIO),
            show_cursor: setting(FIXED_POINTER),
            // The floating picture would be in the video as well as in its own file.
            hide_app: setting(HIDE_CONTROLS) || camera.is_some(),
            camera,
            codec: match text_setting(FORMAT).as_deref() {
                Some(H264) => Codec::H264,
                _ => Codec::Hevc,
            },
            ..RecordSettings::default()
        };
        let mut settings = settings;
        if text_setting(RATE).as_deref() == Some("30") {
            settings.capture.fps = 30;
        }
        let (target, name) = self.ivars().target.borrow().clone();
        self.send(Order::Start(Request {
            target,
            name,
            settings,
            countdown: countdown(),
        }));
    }

    fn handle(&self, event: Event) {
        let ivars = self.ivars();
        match event {
            Event::State(state) => {
                ivars.state.set(state);
                self.update_zoom_key();
                self.update();
                self.update_camera();
                self.windows_changed();
            }
            Event::Elapsed(seconds) => {
                ivars.seconds.set(seconds);
                // Only the time is redrawn, and nothing else.
                self.panel().set_time(seconds);
                self.update_menu_bar_item();
            }
            Event::Saved(file, reason) => {
                let name = file.file_stem().unwrap_or_default().to_string_lossy();
                match reason {
                    // Nothing to tell, so the video itself comes next, unless an export would end.
                    None if !setting(NO_EDITOR)
                        && self.studio().is_none_or(|studio| !studio.is_exporting()) =>
                    {
                        self.edit_new(&file);
                    }
                    None => self.say(fill(t("Saved {}"), &[&name]), Some(file)),
                    Some(problem) => {
                        self.say(fill(t("{} Saved {}"), &[&problem, &name]), Some(file));
                    }
                }
                self.home().refresh();
            }
            Event::Discarded => {
                self.say(t("Moved the recording to the Trash.").to_string(), None);
                self.home().refresh();
            }
            Event::Warning(warning) => self.say(warning, None),
            Event::Failed(reason) => self.say(reason, None),
            Event::Finished => {
                NSApplication::sharedApplication(self.mtm())
                    .replyToApplicationShouldTerminate(true);
            }
        }
    }

    /// Shows a message below the controls, or removes it. An important one brings them back.
    fn say(&self, message: impl Into<Option<String>>, recording: Option<PathBuf>) {
        let message = message.into();
        let has_message = message.is_some();
        *self.ivars().message.borrow_mut() = message;
        *self.ivars().last.borrow_mut() = recording;
        self.update();
        if has_message {
            self.show_controls();
        }
    }

    fn update(&self) {
        self.update_controls();
        if self
            .ivars()
            .home
            .get()
            .is_some_and(|home| home.is_visible())
        {
            // Later, because one of its own menus may be what caused this.
            on_main(|app| app.settings().refresh());
        }
    }

    fn update_controls(&self) {
        let ivars = self.ivars();
        self.panel().update(&View {
            state: ivars.state.get(),
            has_permission: ivars.has_permission.get(),
            seconds: ivars.seconds.get(),
            microphone: setting(MICROPHONE),
            system_audio: setting(SYSTEM_AUDIO),
            camera: setting(CAMERA),
            countdown: countdown(),
            message: ivars.message.borrow().as_deref(),
            has_recording: ivars.last.borrow().is_some(),
        });
        self.update_menu_bar_item();
    }

    fn update_menu_bar_item(&self) {
        let Some(item) = self.ivars().item.get() else {
            return;
        };
        let Some(button) = item.button(self.mtm()) else {
            return;
        };
        let state = self.ivars().state.get();
        let (icon, title) = match state {
            State::Recording => ("record.circle.fill", clock(self.ivars().seconds.get())),
            State::Countdown(seconds) => ("record.circle", seconds.to_string()),
            State::Paused => ("pause.circle", clock(self.ivars().seconds.get())),
            _ => ("record.circle", String::new()),
        };
        button.setImage(Some(&symbol(icon, "Frame Recorder")));
        button.setTitle(&NSString::from_str(&title));
    }

    fn add_item(&self, menu: &NSMenu, title: &str, action: Option<Sel>) -> Retained<NSMenuItem> {
        // SAFETY: `self` implements every action used here, and lives as long as the app.
        unsafe {
            let title = NSString::from_str(title);
            let item = menu.addItemWithTitle_action_keyEquivalent(&title, action, ns_string!(""));
            if action.is_some() && action != Some(sel!(terminate:)) {
                item.setTarget(Some(self));
            }
            item
        }
    }

    fn fill_main_menu(&self, menu: &NSMenu) {
        menu.removeAllItems();
        let state = self.ivars().state.get();
        match state {
            State::Idle => {
                self.add_item(menu, t("Start Recording"), Some(sel!(toggleRecording:)));
            }
            State::Countdown(_) => {
                self.add_item(menu, t("Cancel"), Some(sel!(stopRecording:)));
            }
            State::Starting | State::Saving => {
                self.add_item(menu, t("Please wait…"), None);
            }
            State::Recording | State::Paused => {
                self.add_item(menu, t("Stop Recording"), Some(sel!(toggleRecording:)));
                let title = if state == State::Paused {
                    t("Resume")
                } else {
                    t("Pause")
                };
                self.add_item(menu, title, Some(sel!(togglePause:)));
                self.add_item(menu, t("Discard Recording"), Some(sel!(discardRecording:)));
            }
        }
        menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
        self.add_item(menu, t("Library…"), Some(sel!(showRecordings:)));
        let title = if self.panel().is_visible() {
            t("Hide Controls")
        } else {
            t("Show Controls")
        };
        self.add_item(menu, title, Some(sel!(toggleControls:)));
        menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
        self.add_options(menu);
    }

    /// What has no button of its own in the controls.
    fn add_options(&self, menu: &NSMenu) {
        let folder = self.add_submenu(menu, t("Recordings Folder"));
        self.add_item(&folder, t("Open in Finder"), Some(sel!(openFolder:)));
        self.add_item(&folder, t("Choose…"), Some(sel!(chooseFolder:)));
        self.add_item(
            &folder,
            t("Use Movies Folder"),
            Some(sel!(useDefaultFolder:)),
        );
        // Takes effect with the next recording.
        let can_change = self.ivars().state.get() == State::Idle;
        let action = can_change.then_some(sel!(toggleHiding:));
        let hide = self.add_item(menu, t("Hide Controls from Recordings"), action);
        if setting(HIDE_CONTROLS) {
            hide.setState(NSControlStateValueOn);
        }
        let action = can_change.then_some(sel!(togglePointer:));
        let pointer = self.add_item(menu, t("Pointer Fixed in the Video"), action);
        pointer.setToolTip(Some(&NSString::from_str(t(
            "Off keeps the pointer separate, so that it can be changed or hidden afterwards",
        ))));
        if setting(FIXED_POINTER) {
            pointer.setState(NSControlStateValueOn);
        }
        menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
        self.add_item(menu, t("Settings…"), Some(sel!(showSettings:)));
        self.add_item(menu, t("Quit Frame Recorder"), Some(sel!(terminate:)));
    }

    fn add_submenu(&self, menu: &NSMenu, title: &str) -> Retained<NSMenu> {
        let submenu = NSMenu::initWithTitle(NSMenu::alloc(self.mtm()), &NSString::from_str(title));
        let item = self.add_item(menu, title, None);
        item.setSubmenu(Some(&submenu));
        submenu
    }

    fn fill_microphone_menu(&self, menu: &NSMenu) {
        let actions = [sel!(turnMicrophoneOff:), sel!(chooseMicrophone:)];
        let devices = capture::microphones();
        self.fill_device_menu(menu, devices, actions, (MICROPHONE, MICROPHONE_ID));
    }

    fn fill_camera_menu(&self, menu: &NSMenu) {
        let actions = [sel!(turnCameraOff:), sel!(chooseCamera:)];
        self.fill_device_menu(menu, capture::cameras(), actions, (CAMERA, CAMERA_ID));
    }

    fn fill_device_menu(
        &self,
        menu: &NSMenu,
        devices: Vec<(String, String)>,
        [turn_off, choose]: [Sel; 2],
        (is_on, chosen): (&str, &str),
    ) {
        menu.removeAllItems();
        // A camera cannot be changed while it is being recorded.
        let can_change = self.ivars().state.get() == State::Idle;
        let (is_on, chosen) = (setting(is_on), text_setting(chosen));
        let add = |title: &str, action: Sel, is_chosen: bool| {
            let item = self.add_item(menu, title, can_change.then_some(action));
            if is_chosen {
                item.setState(NSControlStateValueOn);
            }
            item
        };
        add(t("Off"), turn_off, !is_on);
        menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
        add(t("System Default"), choose, is_on && chosen.is_none());
        for (id, name) in devices {
            let item = add(&name, choose, is_on && chosen.as_ref() == Some(&id));
            // SAFETY: a string, as both actions expect.
            unsafe { item.setRepresentedObject(Some(&NSString::from_str(&id))) };
        }
    }

    fn fill_countdown_menu(&self, menu: &NSMenu) {
        menu.removeAllItems();
        for seconds in COUNTDOWNS {
            let title = match seconds {
                0 => t("Off").into(),
                _ => fill(t("{} Seconds"), &[&seconds.to_string()]),
            };
            let item = self.add_item(menu, &title, Some(sel!(chooseCountdown:)));
            item.setTag(seconds as isize);
            if seconds == countdown() {
                item.setState(NSControlStateValueOn);
            }
        }
    }

    /// Lists the displays and the windows that are open now.
    fn fill_source_menu(&self, menu: &NSMenu) {
        menu.removeAllItems();
        let current = self.ivars().target.borrow().clone();
        let add = |target: Target, name: &str| {
            let item = self.add_item(menu, name, None);
            item.setTag(tag_of_target(target));
        };
        menu.addItem(&NSMenuItem::sectionHeaderWithTitle(
            &NSString::from_str(t("Displays")),
            self.mtm(),
        ));
        for (target, name) in screens(self.mtm()) {
            add(target, &name);
        }
        menu.addItem(&NSMenuItem::sectionHeaderWithTitle(
            &NSString::from_str(t("Area")),
            self.mtm(),
        ));
        if let Some(area) = self.ivars().area.get() {
            add(Target::Area(area), &name_of_area(area));
        }
        let select = self.add_item(menu, t("Select Area…"), None);
        select.setTag(SELECT_AREA);
        let mut windows = capture::windows().unwrap_or_default();
        windows.retain(|window| window.process_id != std::process::id());
        // All windows of an app next to each other.
        windows.sort_by_cached_key(|w| (w.app.to_lowercase(), w.title.to_lowercase()));
        let (here, elsewhere): (Vec<_>, Vec<_>) =
            windows.into_iter().partition(|window| window.is_on_screen);
        for (title, windows) in [
            (t("Windows"), here),
            (t("Windows on Other Desktops"), elsewhere),
        ] {
            if !windows.is_empty() {
                let title = NSString::from_str(title);
                menu.addItem(&NSMenuItem::sectionHeaderWithTitle(&title, self.mtm()));
            }
            for window in windows {
                let name = match &*window.title {
                    "" => window.app.clone(),
                    title => format!("{}: {}", window.app, shortened(title)),
                };
                add(Target::Window(window.id), &name);
            }
        }
        // A window that was closed stays chosen. Recording it then explains the problem.
        if !self
            .panel()
            .source
            .selectItemWithTag(tag_of_target(current.0))
        {
            add(current.0, &current.1);
            self.panel()
                .source
                .selectItemWithTag(tag_of_target(current.0));
        }
    }

    fn select_area(&self) {
        let mtm = self.mtm();
        let screens = NSScreen::screens(mtm);
        let screens = screens.iter();
        let screens: Vec<_> = screens
            .filter_map(|screen| Some((display_of(&screen)?, screen)))
            .collect();
        // Later, because the overlay cannot be removed while it handles a click.
        let done = |area| {
            on_main(move |app| {
                app.ivars().selection.take();
                if let Some(area) = area {
                    app.choose_area(area);
                }
            });
        };
        let selection = Selection::start(self.ivars().area.get(), &screens, done, mtm);
        *self.ivars().selection.borrow_mut() = Some(selection);
    }

    fn choose_area(&self, area: Area) {
        self.ivars().area.set(Some(area));
        *self.ivars().target.borrow_mut() = (Target::Area(area), name_of_area(area));
        self.show_target();
    }

    /// Shows the chosen source without listing the others.
    fn show_target(&self) {
        let panel = self.panel();
        let source = &panel.source;
        let (target, name) = &*self.ivars().target.borrow();
        source.removeAllItems();
        if let Some(menu) = source.menu() {
            let item = self.add_item(&menu, name, None);
            item.setTag(tag_of_target(*target));
            let icon = match target {
                Target::Display(_) => "display",
                Target::Window(_) => "macwindow",
                Target::Area(_) => "rectangle.dashed",
            };
            item.setImage(Some(&symbol(icon, "")));
        }
        panel.fit();
    }

    /// macOS applies a new screen recording permission only to a new process.
    fn reopen_app(&self) {
        let Ok(program) = std::env::current_exe() else {
            return;
        };
        // In an app bundle, the bundle has to be opened, or macOS does not know the app.
        let bundle = program
            .ancestors()
            .find(|path| path.extension().is_some_and(|e| e == "app"));
        let started = match bundle {
            Some(bundle) => Command::new("/usr/bin/open").arg("-n").arg(bundle).spawn(),
            None => Command::new(program).spawn(),
        };
        match started {
            Ok(_) => NSApplication::sharedApplication(self.mtm()).terminate(None),
            Err(error) => {
                let text = t("Could not open the app again: {}.");
                self.say(fill(text, &[&error.to_string()]), None);
            }
        }
    }
}
