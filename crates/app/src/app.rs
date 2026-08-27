//! The app: its menu bar item, its controls and what they do.

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::sync::mpsc::Sender;

use capture::RecordSettings;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSNotification, NSNumber, NSObject, NSString, NSURL, NSUserDefaults, ns_string,
};

use crate::controller::{self, Command, Event, State, Target};
use crate::files;
use crate::panel::{Panel, View, clock, symbol};

const SETTINGS_PAGE: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";

/// Settings that are kept between launches. All are off at first.
const SYSTEM_AUDIO: &str = "systemAudio";
const SHOW_POINTER: &str = "showPointer";
const HIDE_CONTROLS: &str = "hideControlsFromRecordings";

fn setting(name: &str) -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(name))
}

fn toggle_setting(name: &str) {
    let value = !setting(name);
    NSUserDefaults::standardUserDefaults().setBool_forKey(value, &NSString::from_str(name));
}

pub struct Ivars {
    panel: OnceCell<Panel>,
    item: OnceCell<Retained<NSStatusItem>>,
    commands: OnceCell<Sender<Command>>,
    state: Cell<State>,
    seconds: Cell<u64>,
    has_permission: Cell<bool>,
    /// What to record, and its name.
    target: RefCell<(Target, String)>,
    message: RefCell<Option<String>>,
    /// The last recording, while the message is about it.
    file: RefCell<Option<PathBuf>>,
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
            self.panel().show();
            false
        }

        // A recording in progress is saved first.
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            if self.ivars().state.get() == State::Idle {
                return NSApplicationTerminateReply::TerminateNow;
            }
            self.send(Command::Quit);
            NSApplicationTerminateReply::TerminateLater
        }
    }

    unsafe impl NSMenuDelegate for App {
        // Called right before a menu opens, so that it is always up to date.
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            let source = self.panel().source.menu();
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
            match self.ivars().state.get() {
                State::Idle => self.start(),
                State::Recording | State::Paused => self.send(Command::Stop),
                State::Starting | State::Saving => {}
            }
        }

        #[unsafe(method(togglePause:))]
        fn toggle_pause(&self, _: Option<&AnyObject>) {
            match self.ivars().state.get() {
                State::Recording => self.send(Command::Pause),
                State::Paused => self.send(Command::Resume),
                _ => {}
            }
        }

        #[unsafe(method(chooseSource:))]
        fn choose_source(&self, sender: &NSPopUpButton) {
            if let Some(item) = sender.selectedItem() {
                let target = target_of_tag(item.tag());
                *self.ivars().target.borrow_mut() = (target, item.title().to_string());
            }
        }

        #[unsafe(method(toggleAudio:))]
        fn toggle_audio(&self, _: Option<&AnyObject>) {
            toggle_setting(SYSTEM_AUDIO);
            self.update();
        }

        #[unsafe(method(togglePointer:))]
        fn toggle_pointer(&self, _: Option<&AnyObject>) {
            toggle_setting(SHOW_POINTER);
            self.update();
        }

        #[unsafe(method(toggleHiding:))]
        fn toggle_hiding(&self, _: Option<&AnyObject>) {
            toggle_setting(HIDE_CONTROLS);
        }

        #[unsafe(method(toggleControls:))]
        fn toggle_controls(&self, _: Option<&AnyObject>) {
            if self.panel().is_visible() {
                self.panel().hide();
            } else {
                self.panel().show();
            }
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _: Option<&AnyObject>) {
            // The first request adds the app to the list in System Settings.
            capture::request_permission();
            if let Some(url) = NSURL::URLWithString(&NSString::from_str(SETTINGS_PAGE)) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }

        #[unsafe(method(reopen:))]
        fn reopen(&self, _: Option<&AnyObject>) {
            self.reopen_app();
        }

        #[unsafe(method(showFile:))]
        fn show_file(&self, _: Option<&AnyObject>) {
            if let Some(file) = &*self.ivars().file.borrow()
                && let Some(url) = NSURL::from_file_path(file)
            {
                let urls = NSArray::from_retained_slice(&[url]);
                NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
            }
        }

        #[unsafe(method(openFolder:))]
        fn open_folder(&self, _: Option<&AnyObject>) {
            match files::folder() {
                Ok(folder) => {
                    if let Some(url) = NSURL::from_directory_path(folder) {
                        NSWorkspace::sharedWorkspace().openURL(&url);
                    }
                }
                Err(error) => self.say(format!("Could not open the folder: {error}."), None),
            }
        }
    }
);

/// Menu items carry their target as a number: displays as their ID, windows as its negative.
fn tag_of_target(target: Target) -> isize {
    match target {
        Target::Display(id) => id as isize,
        Target::Window(id) => -(id as isize),
    }
}

fn target_of_tag(tag: isize) -> Target {
    let id = tag.unsigned_abs() as u32;
    if tag < 0 {
        Target::Window(id)
    } else {
        Target::Display(id)
    }
}

/// The connected screens with their names. Unlike `capture::displays`, this needs no permission.
fn screens(mtm: MainThreadMarker) -> Vec<(Target, String)> {
    let screens = NSScreen::screens(mtm);
    let screens = screens.iter().filter_map(|screen| {
        let id = screen
            .deviceDescription()
            .objectForKey(ns_string!("NSScreenNumber"))?
            .downcast::<NSNumber>()
            .ok()?;
        let name = screen.localizedName().to_string();
        Some((Target::Display(id.as_u32()), name))
    });
    screens.collect()
}

/// Runs `action` with the app on the main thread, soon.
fn on_main(action: impl FnOnce(&App) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let delegate = NSApplication::sharedApplication(mtm).delegate();
        let delegate = delegate.as_deref().map(AsRef::<AnyObject>::as_ref);
        if let Some(app) = delegate.and_then(|delegate| delegate.downcast_ref::<App>()) {
            action(app);
        }
    });
}

impl App {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let main = screens(mtm).into_iter().next();
        let app = Self::alloc(mtm).set_ivars(Ivars {
            panel: OnceCell::new(),
            item: OnceCell::new(),
            commands: OnceCell::new(),
            state: Cell::default(),
            seconds: Cell::default(),
            has_permission: Cell::new(true),
            target: RefCell::new(main.unwrap_or((Target::Display(0), "No display".into()))),
            message: RefCell::default(),
            file: RefCell::default(),
        });
        // SAFETY: `init` of NSObject.
        unsafe { msg_send![super(app), init] }
    }

    fn panel(&self) -> &Panel {
        let ivars = self.ivars();
        ivars.panel.get_or_init(|| Panel::new(self, self.mtm()))
    }

    fn send(&self, command: Command) {
        let commands = self
            .ivars()
            .commands
            .get_or_init(|| controller::spawn(|event| on_main(move |app| app.handle(event))));
        // The controller only stops when this sender is gone.
        let _ = commands.send(command);
    }

    /// Shows the controls first. Everything else waits until they are on screen.
    fn launch(&self) {
        let panel = self.panel();
        let delegate = ProtocolObject::from_ref(self);
        if let Some(menu) = panel.source.menu() {
            menu.setDelegate(Some(delegate));
        }
        self.show_target();
        self.update();
        panel.place(self.mtm());
        panel.show();
        on_main(|app| {
            app.add_menu_bar_item();
            app.check_permission();
        });
    }

    fn add_menu_bar_item(&self) {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let menu = NSMenu::new(self.mtm());
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        item.setMenu(Some(&menu));
        if let Some(button) = item.button(self.mtm()) {
            button.setImagePosition(NSCellImagePosition::ImageLeading);
        }
        let _ = self.ivars().item.set(item);
        self.update_menu_bar_item();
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
        let is_gone = {
            let (target, _) = &*self.ivars().target.borrow();
            matches!(target, Target::Display(_)) && !screens.iter().any(|(id, _)| id == target)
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
        let settings = RecordSettings {
            system_audio: setting(SYSTEM_AUDIO),
            show_cursor: setting(SHOW_POINTER),
            hide_app: setting(HIDE_CONTROLS),
            ..RecordSettings::default()
        };
        let (target, _) = *self.ivars().target.borrow();
        self.send(Command::Start(target, settings));
    }

    fn handle(&self, event: Event) {
        let ivars = self.ivars();
        match event {
            Event::State(state) => {
                ivars.state.set(state);
                self.update();
            }
            Event::Elapsed(seconds) => {
                ivars.seconds.set(seconds);
                // Only the time is redrawn, and nothing else.
                self.panel().set_time(seconds);
                self.update_menu_bar_item();
            }
            Event::Saved(file, reason) => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                let message = match reason {
                    None => format!("Saved {name}"),
                    Some(reason) => format!("The recording ended early. {reason} Saved {name}"),
                };
                self.say(message, Some(file));
            }
            Event::Failed(reason) => self.say(reason, None),
            Event::Finished => {
                NSApplication::sharedApplication(self.mtm())
                    .replyToApplicationShouldTerminate(true);
            }
        }
    }

    /// Shows a message below the controls, or removes it. An important one brings them back.
    fn say(&self, message: impl Into<Option<String>>, file: Option<PathBuf>) {
        let message = message.into();
        let has_message = message.is_some();
        *self.ivars().message.borrow_mut() = message;
        *self.ivars().file.borrow_mut() = file;
        self.update();
        if has_message {
            self.panel().show();
        }
    }

    fn update(&self) {
        let ivars = self.ivars();
        self.panel().update(&View {
            state: ivars.state.get(),
            has_permission: ivars.has_permission.get(),
            seconds: ivars.seconds.get(),
            system_audio: setting(SYSTEM_AUDIO),
            show_pointer: setting(SHOW_POINTER),
            message: ivars.message.borrow().as_deref(),
            has_file: ivars.file.borrow().is_some(),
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
            State::Paused => ("pause.circle", clock(self.ivars().seconds.get())),
            _ => ("record.circle", String::new()),
        };
        button.setImage(Some(&symbol(icon, "Frame Recorder")));
        button.setTitle(&NSString::from_str(&title));
    }

    fn add_item(
        &self,
        menu: &NSMenu,
        title: &str,
        action: Option<objc2::runtime::Sel>,
    ) -> Retained<NSMenuItem> {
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
                self.add_item(menu, "Start Recording", Some(sel!(toggleRecording:)));
            }
            State::Starting | State::Saving => {
                self.add_item(menu, "Please wait…", None);
            }
            State::Recording | State::Paused => {
                self.add_item(menu, "Stop Recording", Some(sel!(toggleRecording:)));
                let title = if state == State::Paused {
                    "Resume"
                } else {
                    "Pause"
                };
                self.add_item(menu, title, Some(sel!(togglePause:)));
            }
        }
        menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
        let title = if self.panel().is_visible() {
            "Hide Controls"
        } else {
            "Show Controls"
        };
        self.add_item(menu, title, Some(sel!(toggleControls:)));
        // Takes effect with the next recording.
        let can_change = state == State::Idle;
        let action = can_change.then_some(sel!(toggleHiding:));
        let hide = self.add_item(menu, "Hide Controls from Recordings", action);
        if setting(HIDE_CONTROLS) {
            hide.setState(NSControlStateValueOn);
        }
        self.add_item(menu, "Open Recordings Folder", Some(sel!(openFolder:)));
        menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
        self.add_item(menu, "Quit Frame Recorder", Some(sel!(terminate:)));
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
            ns_string!("Displays"),
            self.mtm(),
        ));
        for (target, name) in screens(self.mtm()) {
            add(target, &name);
        }
        let own = std::process::id();
        let windows = capture::windows().unwrap_or_default();
        // Windows without a title are usually helpers of a window that has one.
        let has_title = |id| {
            windows
                .iter()
                .any(|w| w.process_id == id && !w.title.trim().is_empty())
        };
        let is_useful = |w: &&capture::Window| {
            w.process_id != own && (!w.title.trim().is_empty() || !has_title(w.process_id))
        };
        let windows: Vec<_> = windows.iter().filter(is_useful).collect();
        if !windows.is_empty() {
            menu.addItem(&NSMenuItem::sectionHeaderWithTitle(
                ns_string!("Windows"),
                self.mtm(),
            ));
        }
        for window in windows {
            let name = match window.title.trim() {
                "" => window.app.clone(),
                title => format!("{}: {title}", window.app),
            };
            add(Target::Window(window.id), &name);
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

    /// Shows the chosen source without listing the others.
    fn show_target(&self) {
        let source = &self.panel().source;
        let (target, name) = &*self.ivars().target.borrow();
        source.removeAllItems();
        if let Some(menu) = source.menu() {
            let item = self.add_item(&menu, name, None);
            item.setTag(tag_of_target(*target));
        }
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
            Some(bundle) => std::process::Command::new("/usr/bin/open")
                .arg("-n")
                .arg(bundle)
                .spawn(),
            None => std::process::Command::new(program).spawn(),
        };
        match started {
            Ok(_) => NSApplication::sharedApplication(self.mtm()).terminate(None),
            Err(error) => self.say(format!("Could not open the app again: {error}."), None),
        }
    }
}
