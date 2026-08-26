//! The settings window. Everything in it takes effect right away, or with the next recording.

use std::cell::OnceCell;

use capture::{Permission, Sense};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSDictionary, NSError, NSNotification, NSNumber, NSObject, NSPoint, NSRect, NSSize, NSString,
    NSURL, ns_string,
};

use crate::app::{self, App};
use crate::controller::sentence;
use crate::home::{color_view, dark_window, grey, label, pin};
use crate::library;
use crate::look;
use crate::widgets::{scrolling, spacer, stack};

/// These are kept between launches, and off at first. A name that starts with `no` turns off what
/// is on at first.
pub const FIXED_POINTER: &str = "fixedPointer";
pub const HIDE_CONTROLS: &str = "hideControlsFromRecordings";
pub const SYSTEM_AUDIO: &str = "systemAudio";
pub const NO_EDITOR: &str = "noEditorAfterwards";
pub const NO_LIBRARY: &str = "noLibraryAtLaunch";
pub const HOT_KEY: &str = "startStopShortcut";
/// Frames per second, and the format, as text.
pub const RATE: &str = "frameRate";
pub const FORMAT: &str = "videoFormat";
pub const H264: &str = "h264";

const SIZE: NSSize = NSSize::new(560.0, 640.0);
const MIN_SIZE: NSSize = NSSize::new(520.0, 380.0);
const WIDTH: f64 = 480.0;
const PADDING: f64 = 16.0;

/// The switches, by their tag: the text, the setting, and whether the setting is the opposite.
const SWITCHES: [(&str, &str, bool); 8] = [
    ("Open the library when the app starts", NO_LIBRARY, true),
    ("Open the editor after each recording", NO_EDITOR, true),
    ("Start and stop with ⌥⌘R in every app", HOT_KEY, false),
    ("Record the sound of the Mac", SYSTEM_AUDIO, false),
    ("Leave the controls out of recordings", HIDE_CONTROLS, false),
    ("Record the pointer into the picture", FIXED_POINTER, false),
    ("Zoom to clicks in new recordings", look::NO_ZOOMS, true),
    ("Open the app when you log in", "", false),
];
const LOGIN: usize = SWITCHES.len() - 1;

const RATES: [(&str, &str); 2] = [("60 per second", "60"), ("30 per second", "30")];
const FORMATS: [(&str, &str); 2] = [
    ("HEVC, smaller files", "hevc"),
    ("H.264, plays everywhere", H264),
];

const PRIVACY: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_";
/// Name, what it is for, and its page in System Settings.
const PERMISSIONS: [(&str, &str, &str); 5] = [
    (
        "Screen recording",
        "To record anything at all",
        "ScreenCapture",
    ),
    ("Microphone", "To record your voice", "Microphone"),
    ("Camera", "To record your face", "Camera"),
    (
        "Speech recognition",
        "To make captions",
        "SpeechRecognition",
    ),
    (
        "Accessibility",
        "Optional, for exact pointer shapes",
        "Accessibility",
    ),
];

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    safe fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: &NSDictionary<NSString, NSNumber>) -> bool;
}

/// The app as something that macOS opens after the login.
fn login_item() -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"SMAppService")?;
    // SAFETY: a class method that returns an object.
    unsafe { msg_send![class, mainAppService] }
}

fn opens_at_login() -> bool {
    const ENABLED: isize = 1;
    // SAFETY: a plain property read.
    let status = login_item().map(|item| -> isize { unsafe { msg_send![&*item, status] } });
    status == Some(ENABLED)
}

fn set_opens_at_login(is_on: bool) -> Result<(), Retained<NSError>> {
    let Some(item) = login_item() else {
        return Ok(());
    };
    // SAFETY: both methods only take a place for an error.
    unsafe {
        if is_on {
            msg_send![&*item, registerAndReturnError: _]
        } else {
            msg_send![&*item, unregisterAndReturnError: _]
        }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderSettings"]
    #[ivars = OnceCell<Retained<NSWindow>>]
    pub struct Settings;

    unsafe impl NSObjectProtocol for Settings {}

    unsafe impl NSWindowDelegate for Settings {
        // Permissions may have changed in System Settings, and devices may be new.
        #[unsafe(method(windowDidBecomeKey:))]
        fn did_become_key(&self, _: &NSNotification) {
            self.fill();
        }

        #[unsafe(method(windowWillClose:))]
        fn will_close(&self, _: &NSNotification) {
            app::on_main(App::windows_changed);
        }
    }

    impl Settings {
        #[unsafe(method(flip:))]
        fn flip(&self, switch: &NSSwitch) {
            let number = switch.tag() as usize;
            let is_on = switch.state() == NSControlStateValueOn;
            if number == LOGIN {
                if let Err(error) = set_opens_at_login(is_on) {
                    self.alert(&error.localizedDescription().to_string());
                    self.fill();
                }
                return;
            }
            let Some((_, setting, is_opposite)) = SWITCHES.get(number) else {
                return;
            };
            app::set_setting(setting, is_on != *is_opposite);
            let is_done = app::with(App::settings_changed).unwrap_or(true);
            if !is_done {
                self.alert("Another app already uses ⌥⌘R.");
                self.fill();
            }
        }

        #[unsafe(method(chooseRate:))]
        fn choose_rate(&self, choice: &NSPopUpButton) {
            let chosen = RATES.get(choice.indexOfSelectedItem().max(0) as usize);
            app::set_text_setting(RATE, chosen.map(|(_, value)| *value));
        }

        #[unsafe(method(chooseFormat:))]
        fn choose_format(&self, choice: &NSPopUpButton) {
            let chosen = FORMATS.get(choice.indexOfSelectedItem().max(0) as usize);
            app::set_text_setting(FORMAT, chosen.map(|(_, value)| *value));
        }

        #[unsafe(method(openPage:))]
        fn open_page(&self, button: &NSButton) {
            let Some((_, _, page)) = PERMISSIONS.get(button.tag() as usize) else {
                return;
            };
            // macOS asks once. After that, only System Settings can change the answer.
            let is_asked = match *page {
                "Microphone" => ask(Sense::Microphone),
                "Camera" => ask(Sense::Camera),
                "SpeechRecognition" if editor::captions::can_ask() => {
                    editor::captions::ask(|_| refresh_soon());
                    true
                }
                "ScreenCapture" => {
                    // Adds the app to the list.
                    capture::request_permission();
                    false
                }
                "Accessibility" => {
                    // Its own message has a button that opens the page.
                    let options = NSDictionary::from_slices(
                        &[ns_string!("AXTrustedCheckOptionPrompt")],
                        &[&*NSNumber::new_bool(true)],
                    );
                    // SAFETY: a dictionary with the one option that exists.
                    unsafe { AXIsProcessTrustedWithOptions(&options) };
                    true
                }
                _ => false,
            };
            if is_asked {
                return;
            }
            app::open_settings_page(&format!("{PRIVACY}{page}"));
        }

        #[unsafe(method(openWallpapers:))]
        fn open_wallpapers(&self, _: Option<&AnyObject>) {
            let folder = library::wallpaper_folder().ok();
            if let Some(url) = folder.and_then(NSURL::from_directory_path) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }
    }
);

fn refresh_soon() {
    app::on_main(|app| app.settings().refresh());
}

/// Says whether macOS asks the user, which it does only once.
fn ask(sense: Sense) -> bool {
    let can_ask = sense.permission() == Permission::NotAsked;
    if can_ask {
        sense.request(|_| refresh_soon());
    }
    can_ask
}

fn is_allowed(number: usize) -> bool {
    match number {
        0 => capture::has_permission(),
        1 => Sense::Microphone.permission() == Permission::Allowed,
        2 => Sense::Camera.permission() == Permission::Allowed,
        3 => editor::captions::is_allowed(),
        _ => AXIsProcessTrusted(),
    }
}

impl Settings {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(OnceCell::new());
        // SAFETY: `init` of NSObject.
        unsafe { msg_send![super(this), init] }
    }

    pub fn show(&self) {
        let window = self.ivars().get_or_init(|| {
            let mtm = self.mtm();
            let content =
                NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, SIZE));
            let window = dark_window("Settings", &content, SIZE, MIN_SIZE, mtm);
            window.setTitleVisibility(NSWindowTitleVisibility::Visible);
            window.setDelegate(Some(ProtocolObject::from_ref(self)));
            window
        });
        self.fill();
        window.makeKeyAndOrderFront(None);
        NSApplication::sharedApplication(self.mtm()).activate();
    }

    pub fn is_visible(&self) -> bool {
        self.ivars().get().is_some_and(|window| window.isVisible())
    }

    /// Shows a change that was made somewhere else.
    pub fn refresh(&self) {
        if self.is_visible() {
            self.fill();
        }
    }

    fn alert(&self, reason: &str) {
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(ns_string!("This setting was not changed"));
        alert.setInformativeText(&NSString::from_str(&sentence(reason)));
        alert.runModal();
    }

    /// A row with a name on the left and a control on the right.
    fn row(&self, name: &str, control: &NSView) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let name = label(name, 13.0, false, 0.9, mtm);
        let row = stack(&[&name, &spacer(mtm), control], true, 8.0, mtm);
        row.widthAnchor()
            .constraintEqualToConstant(WIDTH - 2.0 * PADDING)
            .setActive(true);
        row
    }

    fn switch(&self, number: usize) -> Retained<NSStackView> {
        let (name, setting, is_opposite) = SWITCHES[number];
        let switch = NSSwitch::initWithFrame(NSSwitch::alloc(self.mtm()), NSRect::ZERO);
        let is_on = if number == LOGIN {
            opens_at_login()
        } else {
            app::setting(setting) != is_opposite
        };
        switch.setState(if is_on {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        switch.setTag(number as isize);
        switch.setAccessibilityLabel(Some(&NSString::from_str(name)));
        // SAFETY: `self` implements the action, and lives as long as the app.
        unsafe {
            switch.setTarget(Some(self));
            switch.setAction(Some(sel!(flip:)));
        }
        self.row(name, &switch)
    }

    fn popup(&self) -> Retained<NSPopUpButton> {
        let mtm = self.mtm();
        NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false)
    }

    /// A choice that is saved as text. The first one is the standard.
    fn choice(
        &self,
        name: &str,
        setting: &str,
        choices: &[(&str, &str)],
        action: Sel,
    ) -> Retained<NSStackView> {
        let popup = self.popup();
        let current = app::text_setting(setting);
        for (title, value) in choices {
            popup.addItemWithTitle(&NSString::from_str(title));
            if current.as_deref() == Some(value) {
                popup.selectItemAtIndex(popup.numberOfItems() - 1);
            }
        }
        // SAFETY: `self` implements the action, and lives as long as the app.
        unsafe {
            popup.setTarget(Some(self));
            popup.setAction(Some(action));
        }
        self.row(name, &popup)
    }

    /// The same menu as in the control bar. Its items do the work.
    fn menu(&self, name: &str, menu: &NSMenu) -> Retained<NSStackView> {
        let popup = self.popup();
        popup.setMenu(Some(menu));
        let items = menu.itemArray();
        let chosen = items
            .iter()
            .position(|item| item.state() == NSControlStateValueOn);
        popup.selectItemAtIndex(chosen.unwrap_or_default() as isize);
        popup
            .widthAnchor()
            .constraintLessThanOrEqualToConstant(260.0)
            .setActive(true);
        self.row(name, &popup)
    }

    fn button(&self, title: &str, target: &AnyObject, action: Sel) -> Retained<NSButton> {
        // SAFETY: `target` implements the action, and lives as long as the app.
        unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(title),
                Some(target),
                Some(action),
                self.mtm(),
            )
        }
    }

    fn permission(&self, number: usize) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let (name, purpose, _) = PERMISSIONS[number];
        let title = label(name, 13.0, false, 0.9, mtm);
        let text = label(purpose, 11.0, false, 0.5, mtm);
        let texts = stack(&[&title, &text], false, 2.0, mtm);
        let control: Retained<NSView> = if is_allowed(number) {
            let allowed = label("Allowed", 12.0, true, 0.9, mtm);
            allowed.setTextColor(Some(&NSColor::systemGreenColor()));
            Retained::into_super(Retained::into_super(allowed))
        } else {
            let button = self.button("Allow…", self, sel!(openPage:));
            button.setTag(number as isize);
            Retained::into_super(Retained::into_super(button))
        };
        let row = stack(&[&texts, &spacer(mtm), &control], true, 8.0, mtm);
        row.widthAnchor()
            .constraintEqualToConstant(WIDTH - 2.0 * PADDING)
            .setActive(true);
        row
    }

    /// A box with a title above it.
    fn section(&self, name: &str, rows: &[Retained<NSStackView>]) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let rows: Vec<&NSView> = rows.iter().map(|row| -> &NSView { row }).collect();
        let list = stack(&rows, false, 14.0, mtm);
        let back = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        color_view(&back, &grey(0.11), 12.0);
        pin(&list, &back, [PADDING; 4]);
        stack(
            &[&label(name, 13.0, true, 0.6, mtm), &back],
            false,
            8.0,
            mtm,
        )
    }

    /// Builds everything again from what is set now.
    fn fill(&self) {
        let Some(content) = self.ivars().get().and_then(|window| window.contentView()) else {
            return;
        };
        let mtm = self.mtm();
        let sections = app::with(|app| {
            let folder = library::folder().map_or_else(
                |error| sentence(&error.to_string()),
                |folder| folder.to_string_lossy().into_owned(),
            );
            let path = label(&folder, 12.0, false, 0.6, mtm);
            path.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
            path.setToolTip(Some(&NSString::from_str(&folder)));
            path.widthAnchor()
                .constraintLessThanOrEqualToConstant(290.0)
                .setActive(true);
            let choose = self.button("Choose…", app, sel!(chooseFolder:));
            let standard = self.button("Use Movies", app, sel!(useDefaultFolder:));
            let show = self.button("Show", app, sel!(openFolder:));
            let buttons = stack(&[&show, &standard, &choose], true, 8.0, mtm);
            let wallpapers = self.button("Show", self, sel!(openWallpapers:));
            [
                self.section(
                    "General",
                    &[
                        self.switch(0),
                        self.switch(LOGIN),
                        self.switch(1),
                        self.switch(2),
                    ],
                ),
                self.section(
                    "Recording",
                    &[
                        self.menu("Countdown", &app.countdown_menu()),
                        self.choice("Pictures", RATE, &RATES, sel!(chooseRate:)),
                        self.choice("Format", FORMAT, &FORMATS, sel!(chooseFormat:)),
                        self.switch(4),
                        self.switch(5),
                    ],
                ),
                self.section(
                    "Sound and camera",
                    &[
                        self.menu("Microphone", &app.microphone_menu()),
                        self.switch(3),
                        self.menu("Camera", &app.camera_menu()),
                    ],
                ),
                self.section(
                    "Editor",
                    &[self.switch(6), self.row("Your own wallpapers", &wallpapers)],
                ),
                self.section(
                    "Storage",
                    &[self.row("Recordings", &path), self.row("", &buttons)],
                ),
                self.section(
                    "Permissions",
                    &(0..PERMISSIONS.len())
                        .map(|i| self.permission(i))
                        .collect::<Vec<_>>(),
                ),
            ]
        });
        let Some(sections) = sections else {
            return;
        };
        let views: Vec<&NSView> = sections
            .iter()
            .map(|section| -> &NSView { section })
            .collect();
        let list = stack(&views, false, 24.0, mtm);
        // Stays where the user has scrolled to.
        let old = content.subviews().firstObject();
        let old = old.and_then(|view| view.downcast::<NSScrollView>().ok());
        let place = old.map(|scroll| scroll.contentView().bounds().origin);
        for view in content.subviews() {
            view.removeFromSuperview();
        }
        let scroll = scrolling(&list, WIDTH + 2.0 * 24.0, 24.0, mtm);
        // Below the title.
        pin(&scroll, &content, [34.0, 16.0, 8.0, 16.0]);
        if let Some(place) = place {
            content.layoutSubtreeIfNeeded();
            scroll.contentView().scrollToPoint(place);
        }
    }
}
