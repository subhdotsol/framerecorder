//! The settings page of the library window. Everything on it takes effect right away, or with the
//! next recording.

use std::cell::{Cell, OnceCell, RefCell};

use capture::{Permission, Sense};
use editor::scene::Pace;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObjectProtocol, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSNumber, NSObject, NSPoint, NSRect, NSSize, NSString, NSURL,
    NSValue, ns_string,
};
use objc2_quartz_core::{
    CAAnimation, CAKeyframeAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction,
};

use crate::app::{self, App};
use crate::controller::sentence;
use crate::home::{color_view, fade, grey, label, pin};
use crate::hotkey::HotKey;
use crate::lang::{LANGUAGE, LANGUAGES, fill, later, t};
use crate::library;
use crate::look;
use crate::rail::{self, Rail};
use crate::shortcuts::{self, Global, GlobalKeys, Keys, Owner, Refusal, describe};
use crate::theme::{self, APPEARANCE, DARK, LIGHT, accent, color_layer, white};
use crate::widgets::{mark, scrolling, spacer, stack, text_button};

/// These are kept between launches, and off at first. A name that starts with `no` turns off what
/// is on at first.
pub const FIXED_POINTER: &str = "fixedPointer";
pub const HIDE_CONTROLS: &str = "hideControlsFromRecordings";
pub const SYSTEM_AUDIO: &str = "systemAudio";
pub const NO_EDITOR: &str = "noEditorAfterwards";
pub const NO_LIBRARY: &str = "noLibraryAtLaunch";
pub const NOT_IN_DOCK: &str = "notInDock";
pub const NOT_IN_DOCK_WHILE_RECORDING: &str = "notInDockWhileRecording";
pub const NO_CONNECTED_ZOOMS: &str = "noConnectedZooms";
pub const HOT_KEY: &str = "startStopShortcut";
/// Not saved by the app: macOS knows it.
const LOGIN: &str = "login";
/// Frames per second, and the format, as text.
pub const RATE: &str = "frameRate";
pub const FORMAT: &str = "videoFormat";
pub const H264: &str = "h264";
/// How zooms move, as text. The first one is the standard.
pub const MOTION: &str = "motionPreset";

const WIDTH: f64 = 500.0;
const PADDING: f64 = 16.0;
/// Above and below everything.
const MARGIN: f64 = 28.0;
/// The key code of Escape.
const ESCAPE: u16 = 53;
const TAB_HEIGHT: f64 = 30.0;
/// A button that shows a shortcut.
const KEYS: NSSize = NSSize::new(120.0, 26.0);
/// Around what is on a card for a motion, and between the two cards.
const CARD_PADDING: f64 = 8.0;
const CARD_GAP: f64 = 12.0;
/// The picture on a card.
const PREVIEW: NSSize = NSSize::new(
    (WIDTH - 2.0 * PADDING - CARD_GAP) / 2.0 - 2.0 * CARD_PADDING,
    110.0,
);

/// The parts of the page, by their tab.
#[derive(Clone, Copy, PartialEq)]
enum Section {
    General,
    Recording,
    Motion,
    Shortcuts,
    Permissions,
}

const SECTIONS: [(Section, &str); 5] = [
    (Section::General, later("General")),
    (Section::Recording, later("Recording")),
    (Section::Motion, later("Motion")),
    (Section::Shortcuts, later("Shortcuts")),
    (Section::Permissions, later("Permissions")),
];

/// The switches, by their tag: the text, the setting, and whether the setting is the opposite.
const SWITCHES: [(&str, &str, bool); 11] = [
    (
        later("Open the library when the app starts"),
        NO_LIBRARY,
        true,
    ),
    (later("Open the app when you log in"), LOGIN, false),
    (later("Show the app in the Dock"), NOT_IN_DOCK, true),
    (
        later("Hide from the Dock while recording"),
        NOT_IN_DOCK_WHILE_RECORDING,
        false,
    ),
    (
        later("Open the editor after each recording"),
        NO_EDITOR,
        true,
    ),
    (later("Record the sound of the Mac"), SYSTEM_AUDIO, false),
    (
        later("Leave the controls out of recordings"),
        HIDE_CONTROLS,
        false,
    ),
    (
        later("Record the pointer into the picture"),
        FIXED_POINTER,
        false,
    ),
    (
        later("Zoom to clicks in new recordings"),
        look::NO_ZOOMS,
        true,
    ),
    (later("Connect neighboring zooms"), NO_CONNECTED_ZOOMS, true),
    (later("Start and stop in every app"), HOT_KEY, false),
];

const RATES: [(&str, &str); 2] = [
    (later("60 per second"), "60"),
    (later("30 per second"), "30"),
];
const FORMATS: [(&str, &str); 2] = [
    (later("HEVC, smaller files"), "hevc"),
    (later("H.264, plays everywhere"), H264),
];
const APPEARANCES: [(&str, Option<&str>); 3] = [
    (later("Light"), Some(LIGHT)),
    (later("Dark"), Some(DARK)),
    (later("System"), None),
];

/// How zooms can move.
pub struct Motion {
    pub pace: Pace,
    pub name: &'static str,
    text: &'static str,
    /// The setting.
    value: &'static str,
}

/// The first one is the standard.
pub const MOTIONS: [Motion; 5] = [
    Motion {
        pace: Pace::Focused,
        name: later("Focused"),
        text: later("Quick zooms that get to the point"),
        value: "focused",
    },
    Motion {
        pace: Pace::Cinematic,
        name: later("Cinematic"),
        text: later("Slow and gentle, like a film"),
        value: "cinematic",
    },
    Motion {
        pace: Pace::Snappy,
        name: later("Snappy"),
        text: later("There at once"),
        value: "snappy",
    },
    Motion {
        pace: Pace::Floating,
        name: later("Floating"),
        text: later("Starts as softly as it stops"),
        value: "floating",
    },
    Motion {
        pace: Pace::Steady,
        name: later("Steady"),
        text: later("At the same speed all the way"),
        value: "steady",
    },
];

/// How zooms in new recordings move.
pub fn motion() -> &'static Motion {
    let value = app::text_setting(MOTION);
    let mut motions = MOTIONS.iter();
    let known = motions.find(|motion| value.as_deref() == Some(motion.value));
    known.unwrap_or(&MOTIONS[0])
}

const PRIVACY: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_";
/// Name, what it is for, and its page in System Settings.
const PERMISSIONS: [(&str, &str, &str); 5] = [
    (
        later("Screen recording"),
        later("To record anything at all"),
        "ScreenCapture",
    ),
    (
        later("Microphone"),
        later("To record your voice"),
        "Microphone",
    ),
    (later("Camera"), later("To record your face"), "Camera"),
    (
        later("Speech recognition"),
        later("To make captions"),
        "SpeechRecognition",
    ),
    (
        later("Accessibility"),
        later("Optional, for exact pointer shapes"),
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
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderSettingsPage"]
    /// Gets the keys: for a new shortcut, or Escape to go back to the recordings.
    pub struct SettingsPage;

    impl SettingsPage {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if take_keys(event) {
                return;
            }
            if event.keyCode() == ESCAPE {
                app::on_main(|app| app.home().show());
            } else {
                // SAFETY: `keyDown:` of NSView.
                unsafe { msg_send![super(self), keyDown: event] }
            }
        }

        // Keys with Command come here first, before the menu gets them.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // SAFETY: the same method of NSView.
            take_keys(event) || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }
    }
);

/// Says whether the settings have waited for these keys.
fn take_keys(event: &NSEvent) -> bool {
    app::with(|app| app.settings().take_keys(event)) == Some(true)
}

/// What is on the page while it is open.
struct Parts {
    tabs: Retained<Rail>,
    /// Holds the chosen section.
    body: Retained<NSView>,
}

pub struct Ivars {
    page: OnceCell<Retained<SettingsPage>>,
    parts: RefCell<Option<Parts>>,
    section: Cell<Section>,
    /// Whose shortcut the next keys become.
    waiting: Cell<Option<Owner>>,
    /// Why the last keys were not taken.
    refusal: RefCell<Option<String>>,
    previews: RefCell<Vec<Preview>>,
    /// Whether to leave the Dock while recording, which only matters for an app that is in it.
    while_recording: RefCell<Option<Retained<NSSwitch>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderSettings"]
    #[ivars = Ivars]
    pub struct Settings;

    unsafe impl NSObjectProtocol for Settings {}

    impl Settings {
        #[unsafe(method(chooseSection:))]
        fn choose_section(&self, button: &NSButton) {
            let Some((section, _)) = SECTIONS.get(button.tag() as usize) else {
                return;
            };
            if self.ivars().section.replace(*section) == *section {
                return;
            }
            self.forget_keys();
            if let Some(parts) = &*self.ivars().parts.borrow() {
                fade(&parts.body);
            }
            self.fill();
        }

        #[unsafe(method(flip:))]
        fn flip(&self, switch: &NSSwitch) {
            let is_on = switch.state() == NSControlStateValueOn;
            let Some((_, setting, is_opposite)) = SWITCHES.get(switch.tag() as usize) else {
                return;
            };
            if *setting == LOGIN {
                if let Err(error) = set_opens_at_login(is_on) {
                    self.alert(&error.localizedDescription().to_string());
                    self.fill();
                }
                return;
            }
            app::set_setting(setting, is_on != *is_opposite);
            app::with(App::settings_changed);
            match *setting {
                NOT_IN_DOCK => {
                    if let Some(other) = &*self.ivars().while_recording.borrow() {
                        allow(other, is_on);
                    }
                    app::with(|app| app.home().bring_to_front());
                }
                HOT_KEY => {
                    self.stop_waiting();
                    if app::with(App::update_hot_key) == Some(false) {
                        app::set_setting(HOT_KEY, false);
                        let keys = shortcuts::global(Global::StartStop).keys;
                        self.alert(&is_taken(&keys));
                        self.fill();
                    }
                }
                _ => {}
            }
        }

        #[unsafe(method(chooseLanguage:))]
        fn choose_language(&self, choice: &NSPopUpButton) {
            // The first one is the language of the Mac.
            let number = (choice.indexOfSelectedItem() as usize).checked_sub(1);
            let language = number.and_then(|number| LANGUAGES.get(number));
            app::set_text_setting(LANGUAGE, language.map(|language| language.code));
            // Later, because this removes the menu that the choice came from.
            app::on_main(App::language_changed);
        }

        #[unsafe(method(chooseAppearance:))]
        fn choose_appearance(&self, button: &NSButton) {
            let chosen = APPEARANCES.get(button.tag() as usize);
            app::set_text_setting(APPEARANCE, chosen.and_then(|(_, value)| *value));
            theme::apply(&NSApplication::sharedApplication(self.mtm()));
            self.fill();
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

        #[unsafe(method(chooseMotion:))]
        fn choose_motion(&self, button: &NSButton) {
            let chosen = MOTIONS.get(button.tag() as usize);
            app::set_text_setting(MOTION, chosen.map(|motion| motion.value));
            self.fill();
        }

        /// Waits for the next keys, or no longer does.
        #[unsafe(method(changeKeys:))]
        fn change_keys(&self, button: &NSButton) {
            let all = shortcuts::all();
            let owner = all.get(button.tag() as usize).map(|(owner, _)| *owner);
            let was_waiting = self.ivars().waiting.get();
            self.forget_keys();
            if owner != was_waiting {
                self.ivars().waiting.set(owner);
                app::with(App::pause_hot_key);
            }
            self.fill();
            if let Some(window) = self.view().window() {
                window.makeFirstResponder(Some(self.view()));
            }
        }

        #[unsafe(method(resetKeys:))]
        fn reset_keys(&self, _: Option<&AnyObject>) {
            self.forget_keys();
            shortcuts::reset();
            app::with(App::update_hot_key);
            self.fill();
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

/// Dims the row of a switch that has no effect now.
fn allow(switch: &NSSwitch, is_useful: bool) {
    switch.setEnabled(is_useful);
    // SAFETY: a row keeps what is in it, so it is still there.
    if let Some(row) = unsafe { switch.superview() } {
        row.setAlphaValue(if is_useful { 1.0 } else { 0.4 });
    }
}

/// The tag of the switch for `setting`.
fn tag_of(setting: &str) -> isize {
    let number = SWITCHES.iter().position(|(_, own, _)| *own == setting);
    number.expect("every setting has a switch") as isize
}

fn is_taken(keys: &Keys) -> String {
    fill(t("Another app already uses {}."), &[&describe(keys)])
}

/// The width of the longest text on a button.
fn widest(texts: &[&str], mtm: MainThreadMarker) -> f64 {
    let widths = texts
        .iter()
        .map(|text| label(text, 12.0, false, 1.0, mtm).fittingSize().width);
    widths.fold(0.0, f64::max).ceil()
}

impl Settings {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            page: OnceCell::new(),
            parts: RefCell::default(),
            section: Cell::new(Section::General),
            waiting: Cell::default(),
            refusal: RefCell::default(),
            previews: RefCell::default(),
            while_recording: RefCell::default(),
        });
        // SAFETY: `init` of NSObject.
        unsafe { msg_send![super(this), init] }
    }

    /// Empty until `fill`.
    pub fn view(&self) -> &NSView {
        self.ivars().page.get_or_init(|| {
            // SAFETY: `init` of NSView.
            unsafe { msg_send![SettingsPage::alloc(self.mtm()), init] }
        })
    }

    /// Shows a change that was made somewhere else.
    pub fn refresh(&self) {
        if self.view().window().is_some() && !self.view().isHiddenOrHasHiddenAncestor() {
            self.fill();
        }
    }

    pub fn clear(&self) {
        self.forget_keys();
        self.ivars().previews.take();
        self.ivars().while_recording.take();
        self.ivars().parts.take();
        for view in self.view().subviews() {
            view.removeFromSuperview();
        }
    }

    /// The next time, the page starts with its first section.
    pub fn close(&self) {
        self.clear();
        self.ivars().section.set(Section::General);
    }

    fn alert(&self, reason: &str) {
        let alert = NSAlert::new(self.mtm());
        let title = t("This setting was not changed");
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(&sentence(reason)));
        alert.runModal();
    }

    /// Takes `event` as the new shortcut that the user was asked for. Says whether there was one to
    /// ask for.
    fn take_keys(&self, event: &NSEvent) -> bool {
        let Some(owner) = self.ivars().waiting.get() else {
            return false;
        };
        if event.keyCode() == ESCAPE {
            self.stop_waiting();
            return true;
        }
        let Some(keys) = Keys::of(event) else {
            return true;
        };
        let result = match shortcuts::check(owner, &keys, &shortcuts::all()) {
            Ok(()) => self.save_keys(owner, event.keyCode(), keys),
            Err(Refusal::Used(name)) => Err(fill(
                t("{} is already used for “{}”."),
                &[&describe(&keys), t(name)],
            )),
            Err(Refusal::NeedsModifier) => Err(t("Hold ⌘, ⌥ or ⌃ with the key.").into()),
        };
        match result {
            Ok(()) => self.stop_waiting(),
            // Still waits, for other keys.
            Err(reason) => {
                self.ivars().refusal.replace(Some(reason));
                self.fill();
            }
        }
        true
    }

    fn save_keys(&self, owner: Owner, code: u16, keys: Keys) -> Result<(), String> {
        let which = match owner {
            Owner::Global(which) => which,
            Owner::Editor(action) => {
                shortcuts::set(action, &keys);
                return Ok(());
            }
        };
        let old = shortcuts::global(which);
        let new = GlobalKeys { code, keys };
        // Only tried out, because that is the only way to know whether it is free.
        let is_free = HotKey::new(which, &new).is_some();
        shortcuts::set_global(which, if is_free { &new } else { &old });
        if is_free {
            Ok(())
        } else {
            Err(is_taken(&new.keys))
        }
    }

    /// Leaves all shortcuts as they are now.
    pub fn stop_waiting(&self) {
        if self.forget_keys() {
            self.refresh();
        }
    }

    /// No longer waits for a shortcut. Says whether it did.
    fn forget_keys(&self) -> bool {
        self.ivars().refusal.take();
        let was_waiting = self.ivars().waiting.take().is_some();
        if was_waiting {
            app::with(App::update_hot_key);
        }
        was_waiting
    }

    /// Moves the previews while they can be seen, unless the user prefers less motion.
    pub fn play_previews(&self) {
        let window = self.view().window();
        let is_seen = window.is_some_and(|window| {
            let state = window.occlusionState();
            state.contains(NSWindowOcclusionState::Visible)
        });
        let is_calm = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        for preview in &*self.ivars().previews.borrow() {
            if is_seen && !is_calm {
                preview.play();
            } else {
                preview.stop();
            }
        }
    }

    /// A row with a name on the left and a control on the right.
    fn row(&self, name: &str, control: &NSView) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let name = label(name, 13.0, false, 0.9, mtm);
        // A long one takes a second line instead of pushing the control away.
        name.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        name.setMaximumNumberOfLines(2);
        name.setContentCompressionResistancePriority_forOrientation(
            NSLayoutPriorityDefaultLow,
            NSLayoutConstraintOrientation::Horizontal,
        );
        self.wide(&[&name, &spacer(mtm), control])
    }

    /// `views` in a row that is as wide as its section.
    fn wide(&self, views: &[&NSView]) -> Retained<NSStackView> {
        let row = stack(views, true, 8.0, self.mtm());
        row.widthAnchor()
            .constraintEqualToConstant(WIDTH - 2.0 * PADDING)
            .setActive(true);
        row
    }

    fn bare_switch(&self, setting: &str) -> Retained<NSSwitch> {
        let tag = tag_of(setting);
        let (name, _, is_opposite) = SWITCHES[tag as usize];
        let switch = NSSwitch::initWithFrame(NSSwitch::alloc(self.mtm()), NSRect::ZERO);
        let is_on = if setting == LOGIN {
            opens_at_login()
        } else {
            app::setting(setting) != is_opposite
        };
        switch.setState(if is_on {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        switch.setTag(tag);
        switch.setAccessibilityLabel(Some(&NSString::from_str(t(name))));
        // SAFETY: `self` implements the action, and lives as long as the app.
        unsafe {
            switch.setTarget(Some(self));
            switch.setAction(Some(sel!(flip:)));
        }
        switch
    }

    fn switch(&self, setting: &str) -> Retained<NSStackView> {
        let (name, _, _) = SWITCHES[tag_of(setting) as usize];
        self.row(t(name), &self.bare_switch(setting))
    }

    fn popup(&self) -> Retained<NSPopUpButton> {
        let mtm = self.mtm();
        NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false)
    }

    /// A menu with these texts, of which one is chosen.
    fn choice<'a>(
        &self,
        name: &str,
        titles: impl Iterator<Item = &'a str>,
        chosen: usize,
        action: Sel,
    ) -> Retained<NSStackView> {
        let popup = self.popup();
        for title in titles {
            popup.addItemWithTitle(&NSString::from_str(title));
        }
        popup.selectItemAtIndex(chosen as isize);
        popup.setAccessibilityLabel(Some(&NSString::from_str(name)));
        // SAFETY: `self` implements the action, and lives as long as the app.
        unsafe {
            popup.setTarget(Some(self));
            popup.setAction(Some(action));
        }
        self.row(name, &popup)
    }

    /// A choice that is saved as text. The first one is the standard.
    fn text_choice(
        &self,
        name: &str,
        setting: &str,
        choices: &[(&'static str, &str)],
        action: Sel,
    ) -> Retained<NSStackView> {
        let current = app::text_setting(setting);
        let chosen = choices
            .iter()
            .position(|(_, value)| current.as_deref() == Some(value));
        let titles = choices.iter().map(|(title, _)| t(title));
        self.choice(name, titles, chosen.unwrap_or_default(), action)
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
        popup.setAccessibilityLabel(Some(&NSString::from_str(name)));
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
        let title = label(t(name), 13.0, false, 0.9, mtm);
        let text = label(t(purpose), 11.0, false, 0.5, mtm);
        let texts = stack(&[&title, &text], false, 2.0, mtm);
        let control: Retained<NSView> = if is_allowed(number) {
            let allowed = label(t("Allowed"), 12.0, true, 0.9, mtm);
            allowed.setTextColor(Some(&NSColor::systemGreenColor()));
            Retained::into_super(Retained::into_super(allowed))
        } else {
            let button = self.button(t("Allow…"), self, sel!(openPage:));
            button.setTag(number as isize);
            Retained::into_super(Retained::into_super(button))
        };
        self.wide(&[&texts, &spacer(mtm), &control])
    }

    /// A box with a title above it.
    fn boxed(&self, name: &str, rows: &[Retained<NSStackView>]) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let rows: Vec<&NSView> = rows.iter().map(|row| -> &NSView { row }).collect();
        let list = stack(&rows, false, 14.0, mtm);
        let back = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        color_view(&back, &grey(0.145), 12.0);
        pin(&list, &back, [PADDING; 4]);
        stack(
            &[&label(name, 13.0, true, 0.6, mtm), &back],
            false,
            8.0,
            mtm,
        )
    }

    fn language(&self) -> Retained<NSStackView> {
        let current = app::text_setting(LANGUAGE);
        let chosen = LANGUAGES
            .iter()
            .position(|language| current.as_deref() == Some(language.code));
        let names = LANGUAGES.iter().map(|language| language.name);
        let titles = std::iter::once(t("System")).chain(names);
        // The language of the Mac comes before the others.
        let chosen = chosen.map_or(0, |number| number + 1);
        self.choice(t("Language"), titles, chosen, sel!(chooseLanguage:))
    }

    fn appearance(&self) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let current = app::text_setting(APPEARANCE);
        let known = APPEARANCES.iter();
        let chosen = known
            .map(|(_, value)| *value)
            .find(|value| *value == current.as_deref())
            .flatten();
        let names = APPEARANCES.map(|(name, _)| t(name));
        let size = NSSize::new(widest(&names, mtm).max(56.0) + 20.0, 28.0);
        let buttons = APPEARANCES.iter().enumerate().map(|(i, (_, value))| {
            let button = text_button(names[i], size, self, sel!(chooseAppearance:), mtm);
            button.setTag(i as isize);
            color_view(&button, &grey(0.2), 7.0);
            mark(&button, *value == chosen);
            button
        });
        let buttons: Vec<_> = buttons.collect();
        let views: Vec<&NSView> = buttons.iter().map(|button| -> &NSView { button }).collect();
        self.row(t("Appearance"), &stack(&views, true, 8.0, mtm))
    }

    fn general(&self, app: &App) -> Vec<Retained<NSStackView>> {
        let mtm = self.mtm();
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
        let choose = self.button(t("Choose…"), app, sel!(chooseFolder:));
        let standard = self.button(t("Use Movies"), app, sel!(useDefaultFolder:));
        let show = self.button(t("Show"), app, sel!(openFolder:));
        let buttons = stack(&[&show, &standard, &choose], true, 8.0, mtm);
        let wallpapers = self.button(t("Show"), self, sel!(openWallpapers:));
        let while_recording = self.bare_switch(NOT_IN_DOCK_WHILE_RECORDING);
        let (name, _, _) = SWITCHES[tag_of(NOT_IN_DOCK_WHILE_RECORDING) as usize];
        let while_recording_row = self.row(t(name), &while_recording);
        allow(&while_recording, !app::setting(NOT_IN_DOCK));
        self.ivars().while_recording.replace(Some(while_recording));
        vec![
            self.boxed(t("Display"), &[self.language(), self.appearance()]),
            self.boxed(
                t("Behavior"),
                &[
                    self.switch(NO_LIBRARY),
                    self.switch(LOGIN),
                    self.switch(NOT_IN_DOCK),
                    while_recording_row,
                    self.switch(NO_EDITOR),
                ],
            ),
            self.boxed(
                t("Storage"),
                &[
                    self.row(t("Recordings"), &path),
                    self.row("", &buttons),
                    self.row(t("Your own wallpapers"), &wallpapers),
                ],
            ),
        ]
    }

    fn recording(&self, app: &App) -> Vec<Retained<NSStackView>> {
        vec![
            self.boxed(
                t("Video"),
                &[
                    self.menu(t("Countdown"), &app.countdown_menu()),
                    self.text_choice(t("Pictures"), RATE, &RATES, sel!(chooseRate:)),
                    self.text_choice(t("Format"), FORMAT, &FORMATS, sel!(chooseFormat:)),
                    self.switch(HIDE_CONTROLS),
                    self.switch(FIXED_POINTER),
                ],
            ),
            self.boxed(
                t("Sound and camera"),
                &[
                    self.menu(t("Microphone"), &app.microphone_menu()),
                    self.switch(SYSTEM_AUDIO),
                    self.menu(t("Camera"), &app.camera_menu()),
                ],
            ),
        ]
    }

    /// A card with a moving picture, a name and a text. All of it is one button.
    fn motion(&self, number: usize) -> Retained<NSView> {
        let mtm = self.mtm();
        let Motion {
            pace, name, text, ..
        } = MOTIONS[number];
        let (preview, picture) = Preview::new(pace, mtm);
        self.ivars().previews.borrow_mut().push(preview);
        let text = label(t(text), 11.0, false, 0.5, mtm);
        text.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        text.setMaximumNumberOfLines(2);
        text.widthAnchor()
            .constraintLessThanOrEqualToConstant(PREVIEW.width)
            .setActive(true);
        let title = label(t(name), 13.0, true, 0.9, mtm);
        let content = stack(&[&picture, &title, &text], false, 6.0, mtm);
        content.setCustomSpacing_afterView(2.0, &title);
        let card = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        color_view(&card, &grey(0.18), 10.0);
        pin(&content, &card, [CARD_PADDING; 4]);
        // Above everything else, so that a click anywhere on the card is one on the button.
        let button = self.button("", self, sel!(chooseMotion:));
        button.setBordered(false);
        button.setTag(number as isize);
        button.setAccessibilityLabel(Some(&NSString::from_str(t(name))));
        color_view(&button, &NSColor::clearColor(), 10.0);
        mark(&button, pace == motion().pace);
        pin(&button, &card, [0.0; 4]);
        card
    }

    fn motions(&self) -> Vec<Retained<NSStackView>> {
        let mtm = self.mtm();
        let cards: Vec<_> = (0..MOTIONS.len()).map(|i| self.motion(i)).collect();
        let rows: Vec<_> = cards
            .chunks(2)
            .map(|row| {
                let row: Vec<&NSView> = row.iter().map(|card| &**card).collect();
                stack(&row, true, CARD_GAP, mtm)
            })
            .collect();
        let rows: Vec<&NSView> = rows.iter().map(|row| -> &NSView { row }).collect();
        let row = stack(&rows, false, CARD_GAP, mtm);
        // A longer text on one of them makes all higher. They have to be in the same view by now.
        for card in &cards[1..] {
            card.heightAnchor()
                .constraintEqualToAnchor(&cards[0].heightAnchor())
                .setActive(true);
        }
        vec![
            self.boxed(
                t("New recordings"),
                &[self.switch(look::NO_ZOOMS), self.switch(NO_CONNECTED_ZOOMS)],
            ),
            self.boxed(t("How zooms move"), &[row]),
        ]
    }

    fn shortcut_list(&self) -> Vec<Retained<NSStackView>> {
        let mtm = self.mtm();
        let waiting = self.ivars().waiting.get();
        let all = shortcuts::all();
        let buttons = all.iter().enumerate().map(|(i, (owner, keys))| {
            let is_waiting = waiting == Some(*owner);
            let text = if is_waiting {
                t("Press keys…").to_string()
            } else {
                describe(keys)
            };
            let button = text_button(&text, KEYS, self, sel!(changeKeys:), mtm);
            button.setTag(i as isize);
            color_view(&button, &grey(0.2), 7.0);
            mark(&button, is_waiting);
            button.setToolTip(Some(&NSString::from_str(t("Click to change"))));
            let name = format!("{}: {text}", t(owner.name()));
            button.setAccessibilityLabel(Some(&NSString::from_str(&name)));
            // The reason is below the shortcut that it is about.
            let refusal = self.ivars().refusal.borrow();
            let refusal = refusal.as_ref().filter(|_| is_waiting).map(|reason| {
                let reason = label(reason, 11.0, false, 0.9, mtm);
                reason.setTextColor(Some(&NSColor::systemRedColor()));
                self.wide(&[&spacer(mtm), &reason])
            });
            (*owner, button, refusal)
        });
        let (mut everywhere, mut editor) = (Vec::new(), Vec::new());
        for (owner, button, refusal) in buttons {
            let (rows, row) = match owner {
                Owner::Editor(action) => (&mut editor, self.row(t(action.name()), &button)),
                Owner::Global(Global::MarkZoom) => {
                    (&mut everywhere, self.row(t(owner.name()), &button))
                }
                Owner::Global(Global::StartStop) => {
                    let switch = self.bare_switch(HOT_KEY);
                    let both = stack(&[&button, &switch], true, 12.0, mtm);
                    let (name, _, _) = SWITCHES[tag_of(HOT_KEY) as usize];
                    (&mut everywhere, self.row(t(name), &both))
                }
            };
            rows.push(row);
            rows.extend(refusal);
        }
        let reset = self.button(t("Reset to defaults"), self, sel!(resetKeys:));
        editor.push(self.row("", &reset));
        let fixed: Vec<_> = shortcuts::fixed()
            .map(|(name, keys)| self.row(t(name), &label(&describe(&keys), 12.0, false, 0.6, mtm)))
            .collect();
        vec![
            self.boxed(t("Recording"), &everywhere),
            self.boxed(t("Editor"), &editor),
            self.boxed(t("Fixed"), &fixed),
        ]
    }

    fn permissions(&self) -> Vec<Retained<NSStackView>> {
        let rows: Vec<_> = (0..PERMISSIONS.len()).map(|i| self.permission(i)).collect();
        vec![self.boxed(t("What macOS allows"), &rows)]
    }

    /// The title and the tabs, above the space for the sections.
    fn build(&self) -> Parts {
        let mtm = self.mtm();
        let names = SECTIONS.map(|(_, name)| t(name));
        let widths = names.map(|name| widest(&[name], mtm));
        // Closer together in languages with long words.
        let gaps = rail::GAP * (names.len() - 1) as f64;
        let free = WIDTH - gaps - widths.iter().sum::<f64>();
        let padding = (free / names.len() as f64).clamp(6.0, 26.0);
        let buttons = (0..names.len()).map(|i| {
            let size = NSSize::new(widths[i] + padding, TAB_HEIGHT);
            let button = text_button(names[i], size, self, sel!(chooseSection:), mtm);
            button.setTag(i as isize);
            // The lights are below the buttons.
            color_view(&button, &NSColor::clearColor(), 0.0);
            button
        });
        let tabs = Rail::row(buttons.collect(), mtm);
        let title = label(t("Settings"), 18.0, true, 1.0, mtm);
        let body = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        body.setWantsLayer(true);
        let page = self.view();
        for view in [&*title as &NSView, &tabs, &body] {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
            page.addSubview(view);
        }
        let constraints = [
            title
                .topAnchor()
                .constraintEqualToAnchor_constant(&page.topAnchor(), MARGIN),
            // In line with the sections, which are in the middle.
            title
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&page.centerXAnchor(), -WIDTH / 2.0),
            tabs.topAnchor()
                .constraintEqualToAnchor_constant(&title.bottomAnchor(), 14.0),
            tabs.leadingAnchor()
                .constraintEqualToAnchor(&title.leadingAnchor()),
            body.topAnchor()
                .constraintEqualToAnchor_constant(&tabs.bottomAnchor(), 10.0),
            body.leadingAnchor()
                .constraintEqualToAnchor(&page.leadingAnchor()),
            body.trailingAnchor()
                .constraintEqualToAnchor(&page.trailingAnchor()),
            body.bottomAnchor()
                .constraintEqualToAnchor(&page.bottomAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints));
        Parts { tabs, body }
    }

    /// Builds the section again from what is set now.
    pub fn fill(&self) {
        let mtm = self.mtm();
        let section = self.ivars().section.get();
        self.ivars().previews.take();
        let boxes = app::with(|app| match section {
            Section::General => self.general(app),
            Section::Recording => self.recording(app),
            Section::Motion => self.motions(),
            Section::Shortcuts => self.shortcut_list(),
            Section::Permissions => self.permissions(),
        });
        let Some(boxes) = boxes else {
            return;
        };
        let boxes: Vec<&NSView> = boxes.iter().map(|view| -> &NSView { view }).collect();
        let list = stack(&boxes, false, 24.0, mtm);
        let parts = &mut *self.ivars().parts.borrow_mut();
        let Parts { tabs, body } = parts.get_or_insert_with(|| self.build());
        let number = SECTIONS.iter().position(|(own, _)| *own == section);
        let is_same = tabs.choice() == number;
        tabs.choose(number);
        // Stays where the user has scrolled to.
        let old = body.subviews().firstObject();
        let old = old.and_then(|view| view.downcast::<NSScrollView>().ok());
        let place = old.as_ref().filter(|_| is_same);
        let place = place.map(|scroll| scroll.contentView().bounds().origin);
        if let Some(old) = old {
            old.removeFromSuperview();
        }
        let scroll = scrolling(&list, 14.0, mtm);
        pin(&scroll, body, [0.0; 4]);
        if let Some(place) = place {
            body.layoutSubtreeIfNeeded();
            scroll.contentView().scrollToPoint(place);
        }
        self.play_previews();
    }
}

/// A small screen that zooms to a click over and over, the way a preset does it.
struct Preview {
    screen: Retained<CALayer>,
    pointer: Retained<CALayer>,
    pace: Pace,
}

/// Where the pointer comes from, and what it clicks.
const START: NSPoint = NSPoint::new(0.2 * PREVIEW.width, 0.2 * PREVIEW.height);
const CLICK: NSPoint = NSPoint::new(0.68 * PREVIEW.width, 0.4 * PREVIEW.height);
/// Seconds from one start to the next.
const LOOP: f64 = 5.0;
const ZOOM: f64 = 1.9;

impl Preview {
    fn new(pace: Pace, mtm: MainThreadMarker) -> (Self, Retained<NSView>) {
        let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        color_view(&view, &grey(0.07), 7.0);
        for (anchor, length) in [
            (view.widthAnchor(), PREVIEW.width),
            (view.heightAnchor(), PREVIEW.height),
        ] {
            anchor.constraintEqualToConstant(length).setActive(true);
        }
        let screen = CALayer::new();
        // It grows around the click, which stays where it is.
        let (x, y) = (CLICK.x / PREVIEW.width, CLICK.y / PREVIEW.height);
        screen.setAnchorPoint(NSPoint::new(x, y));
        screen.setFrame(NSRect::new(NSPoint::ZERO, PREVIEW));
        if let Some(layer) = view.layer() {
            layer.setMasksToBounds(true);
            layer.addSublayer(&screen);
        }
        let add = |x: f64, y: f64, width: f64, height: f64, color: &NSColor| {
            let layer = CALayer::new();
            layer.setFrame(NSRect::new(
                NSPoint::new(x * PREVIEW.width, y * PREVIEW.height),
                NSSize::new(width, height),
            ));
            layer.setCornerRadius(height.min(8.0) / 2.0);
            color_layer(&layer, &view, color);
            screen.addSublayer(&layer);
            layer
        };
        // A page with a picture, some lines, and the button that is clicked.
        add(0.1, 0.36, 72.0, 48.0, &grey(0.2));
        for (y, width) in [(0.74, 70.0), (0.62, 86.0)] {
            add(0.52, y, width, 6.0, &grey(0.25));
        }
        let button = add(0.0, 0.0, 44.0, 18.0, &accent());
        button.setPosition(CLICK);
        let pointer = add(0.0, 0.0, 10.0, 10.0, &white());
        pointer.setCornerRadius(5.0);
        pointer.setBorderWidth(1.5);
        pointer.setBorderColor(Some(&NSColor::blackColor().CGColor()));
        pointer.setPosition(START);
        let preview = Self {
            screen,
            pointer,
            pace,
        };
        (preview, view)
    }

    /// Does nothing new if it already moves.
    fn play(&self) {
        // Parts of the loop: the pointer arrives, then the zoom starts and ends, and goes back. The
        // curve says how gently it starts and stops.
        let (arrives, zoom, back, [a, b, c, d]) = match self.pace {
            Pace::Focused => (0.14, (0.15, 0.25), (0.66, 0.77), [0.2, 0.9, 0.25, 1.0]),
            Pace::Cinematic => (0.22, (0.14, 0.44), (0.62, 0.94), [0.45, 0.0, 0.25, 1.0]),
            Pace::Snappy => (0.13, (0.15, 0.2), (0.7, 0.76), [0.1, 0.9, 0.2, 1.0]),
            Pace::Floating => (0.2, (0.14, 0.34), (0.64, 0.86), [0.65, 0.0, 0.35, 1.0]),
            Pace::Steady => (0.18, (0.14, 0.3), (0.64, 0.82), [0.0, 0.0, 1.0, 1.0]),
        };
        let curve = CAMediaTimingFunction::functionWithControlPoints(a, b, c, d);
        let times = [0.0, zoom.0, zoom.1, back.0, back.1, 1.0];
        let sizes = [1.0, 1.0, ZOOM, ZOOM, 1.0, 1.0].map(NSNumber::new_f64);
        let sizes: Vec<&AnyObject> = sizes.iter().map(|size| -> &AnyObject { size }).collect();
        add_loop(&self.screen, "transform.scale", &sizes, &times, &curve);
        let times = [0.0, arrives, back.0, back.1, 1.0];
        let places = [START, CLICK, CLICK, START, START].map(NSValue::new);
        let places: Vec<&AnyObject> = places.iter().map(|place| -> &AnyObject { place }).collect();
        add_loop(&self.pointer, "position", &places, &times, &curve);
    }

    fn stop(&self) {
        self.screen.removeAllAnimations();
        self.pointer.removeAllAnimations();
    }
}

/// Lets a property of `layer` go through `values` at these parts of the loop, without an end.
fn add_loop(
    layer: &CALayer,
    property: &str,
    values: &[&AnyObject],
    times: &[f64],
    curve: &CAMediaTimingFunction,
) {
    let property = NSString::from_str(property);
    let motion = CAKeyframeAnimation::animationWithKeyPath(Some(&property));
    let times: Vec<_> = times.iter().map(|time| NSNumber::new_f64(*time)).collect();
    // SAFETY: numbers for a size, and points for a position.
    unsafe { motion.setValues(Some(&NSArray::from_slice(values))) };
    motion.setKeyTimes(Some(&NSArray::from_retained_slice(&times)));
    let curves = vec![curve; times.len() - 1];
    motion.setTimingFunctions(Some(&NSArray::from_slice(&curves)));
    motion.setDuration(LOOP);
    motion.setRepeatCount(f32::INFINITY);
    let motion: &CAAnimation = &motion;
    layer.addAnimation_forKey(motion, Some(&property));
}
