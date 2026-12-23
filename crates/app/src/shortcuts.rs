//! The keyboard shortcuts that the user can change, and the ones that are fixed.

use std::collections::BTreeMap;

use objc2_app_kit::{NSEvent, NSEventModifierFlags};
use serde::{Deserialize, Serialize};

use crate::app::{set_text_setting, text_setting};
use crate::lang::{later, t};

/// What differs from the standard, as JSON.
const SHORTCUTS: &str = "shortcuts";
/// The ones that work in every app, as JSON, if they were changed.
const START_STOP: &str = "startStopKeys";
const MARK_ZOOM: &str = "markZoomKeys";

const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;
const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
const OPTION: NSEventModifierFlags = NSEventModifierFlags::Option;
const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;
const NONE: NSEventModifierFlags = NSEventModifierFlags(0);

/// What a shortcut does in the editor.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum Action {
    PlayPause,
    AddZoom,
    Split,
    TrimStart,
    TrimEnd,
    AddText,
    Duplicate,
    Remove,
}

impl Action {
    pub const ALL: [Self; 8] = [
        Self::PlayPause,
        Self::AddZoom,
        Self::Split,
        Self::TrimStart,
        Self::TrimEnd,
        Self::AddText,
        Self::Duplicate,
        Self::Remove,
    ];

    /// In English.
    pub fn name(self) -> &'static str {
        match self {
            Self::PlayPause => later("Play or pause"),
            Self::AddZoom => later("Add zoom"),
            Self::Split => later("Split"),
            Self::TrimStart => later("Trim start to the red line"),
            Self::TrimEnd => later("Trim end to the red line"),
            Self::AddText => later("Add text"),
            Self::Duplicate => later("Duplicate"),
            Self::Remove => later("Remove"),
        }
    }

    fn standard(self) -> Keys {
        match self {
            Self::PlayPause => Keys::new(" ", NONE),
            Self::AddZoom => Keys::new("z", NONE),
            Self::Split => Keys::new("b", COMMAND),
            Self::TrimStart => Keys::new("q", NONE),
            Self::TrimEnd => Keys::new("w", NONE),
            Self::AddText => Keys::new("a", NONE),
            Self::Duplicate => Keys::new("d", SHIFT | COMMAND),
            Self::Remove => Keys::new(BACKSPACE, NONE),
        }
    }
}

/// A key as the key equivalents of menu items have it, in lower case, and what is held with it.
#[derive(Clone, PartialEq, Debug)]
pub struct Keys {
    pub key: String,
    pub modifiers: NSEventModifierFlags,
}

/// A shortcut that works in every app.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Global {
    StartStop,
    /// Only while recording.
    MarkZoom,
}

impl Global {
    pub const ALL: [Self; 2] = [Self::StartStop, Self::MarkZoom];

    fn setting(self) -> &'static str {
        match self {
            Self::StartStop => START_STOP,
            Self::MarkZoom => MARK_ZOOM,
        }
    }

    fn standard(self) -> GlobalKeys {
        const R: u16 = 15;
        const Z: u16 = 6;
        let (code, key) = match self {
            Self::StartStop => (R, "r"),
            Self::MarkZoom => (Z, "z"),
        };
        GlobalKeys {
            code,
            keys: Keys::new(key, OPTION | COMMAND),
        }
    }
}

/// Its keys. macOS wants to know the place of the key on the keyboard.
#[derive(Clone, PartialEq, Debug)]
pub struct GlobalKeys {
    pub code: u16,
    pub keys: Keys,
}

/// How shortcuts are saved.
#[derive(Serialize, Deserialize)]
struct Saved {
    key: String,
    modifiers: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<u16>,
}

impl From<&Keys> for Saved {
    fn from(keys: &Keys) -> Self {
        Self {
            key: keys.key.clone(),
            modifiers: keys.modifiers.0,
            code: None,
        }
    }
}

impl From<Saved> for Keys {
    fn from(saved: Saved) -> Self {
        Self {
            key: saved.key,
            modifiers: NSEventModifierFlags(saved.modifiers),
        }
    }
}

type Changes = BTreeMap<Action, Saved>;

/// Shortcuts that cannot be changed, with their names in English.
const FIXED: [(&str, &str, NSEventModifierFlags); 10] = [
    (later("Undo"), "z", COMMAND),
    (later("Redo"), "z", SHIFT.union(COMMAND)),
    (later("Export"), "e", COMMAND),
    (later("Cut"), "x", COMMAND),
    (later("Copy"), "c", COMMAND),
    (later("Paste"), "v", COMMAND),
    (later("Select all"), "a", COMMAND),
    (later("Settings"), ",", COMMAND),
    (later("Close the window"), "w", COMMAND),
    (later("Quit"), "q", COMMAND),
];

/// The shortcuts that cannot be changed: their names in English and their keys.
pub fn fixed() -> impl Iterator<Item = (&'static str, Keys)> {
    let all = FIXED.iter();
    all.map(|(name, key, modifiers)| (*name, Keys::new(key, *modifiers)))
}

/// Whose shortcut the user changes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Owner {
    Global(Global),
    Editor(Action),
}

impl Owner {
    /// In English.
    pub fn name(self) -> &'static str {
        match self {
            Self::Global(Global::StartStop) => later("Start or stop recording"),
            Self::Global(Global::MarkZoom) => later("Mark a zoom while recording"),
            Self::Editor(action) => action.name(),
        }
    }
}

/// Why a shortcut cannot be used.
#[derive(PartialEq, Debug)]
pub enum Refusal {
    /// This one has it already. The name is in English.
    Used(&'static str),
    /// Without one of these, a letter could not be typed in any app any more.
    NeedsModifier,
}

/// Backspace as menu items have it. Events have another character for the same key.
const BACKSPACE: &str = "\u{8}";
const DELETE: &str = "\u{7f}";

/// Keys without a letter, and how macOS shows them in menus.
const SIGNS: [(&str, &str); 14] = [
    (BACKSPACE, "⌫"),
    ("\u{f728}", "⌦"),
    ("\r", "↩"),
    ("\u{3}", "⌤"),
    ("\t", "⇥"),
    ("\u{f700}", "↑"),
    ("\u{f701}", "↓"),
    ("\u{f702}", "←"),
    ("\u{f703}", "→"),
    ("\u{f729}", "↖"),
    ("\u{f72b}", "↘"),
    ("\u{f72c}", "⇞"),
    ("\u{f72d}", "⇟"),
    ("\u{f739}", "⌧"),
];
/// F1 to F20.
const FUNCTION_KEYS: std::ops::RangeInclusive<u32> = 0xf704..=0xf717;

impl Keys {
    fn new(key: &str, modifiers: NSEventModifierFlags) -> Self {
        Self {
            key: key.into(),
            modifiers,
        }
    }

    /// What is pressed. Nothing for a key that only changes the next one.
    pub fn of(event: &NSEvent) -> Option<Self> {
        let modifiers = event.modifierFlags() & (COMMAND | SHIFT | OPTION | CONTROL);
        // Some keyboards have Latin letters only while Command is held.
        let key = event.charactersByApplyingModifiers(modifiers & COMMAND)?;
        let key = key.to_string().to_lowercase();
        let key = if key == DELETE { BACKSPACE.into() } else { key };
        (!key.is_empty()).then_some(Self { key, modifiers })
    }
}

/// Like `⇧⌘D`.
pub fn describe(keys: &Keys) -> String {
    let signs = [(CONTROL, "⌃"), (OPTION, "⌥"), (SHIFT, "⇧"), (COMMAND, "⌘")];
    let signs = signs
        .iter()
        .filter(|(modifier, _)| keys.modifiers.contains(*modifier));
    let mut text: String = signs.map(|(_, sign)| *sign).collect();
    let letter = keys.key.chars().next().map_or(0, u32::from);
    if keys.key == " " {
        text.push_str(t("Space"));
    } else if let Some((_, sign)) = SIGNS.iter().find(|(key, _)| *key == keys.key) {
        text.push_str(sign);
    } else if FUNCTION_KEYS.contains(&letter) {
        text.push_str(&format!("F{}", letter - FUNCTION_KEYS.start() + 1));
    } else {
        text.push_str(&keys.key.to_uppercase());
    }
    text
}

/// What the user has changed. Settings that cannot be read count as none.
fn changes() -> Changes {
    let saved = text_setting(SHORTCUTS);
    let saved = saved.and_then(|text| serde_json::from_str(&text).ok());
    saved.unwrap_or_default()
}

fn save_changes(changes: &Changes) {
    let text = (!changes.is_empty()).then(|| serde_json::to_string(changes));
    let text = text.map(|text| text.expect("only text and numbers"));
    set_text_setting(SHORTCUTS, text.as_deref());
}

/// The shortcut of an action now.
pub fn keys(action: Action) -> Keys {
    let changed = changes().remove(&action);
    changed.map_or_else(|| action.standard(), Keys::from)
}

/// The keys of a shortcut that works in every app now.
pub fn global(which: Global) -> GlobalKeys {
    let saved = text_setting(which.setting());
    let saved = saved.and_then(|text| serde_json::from_str::<Saved>(&text).ok());
    let saved = saved.and_then(|saved| {
        Some(GlobalKeys {
            code: saved.code?,
            keys: saved.into(),
        })
    });
    saved.unwrap_or_else(|| which.standard())
}

pub fn set_global(which: Global, new: &GlobalKeys) {
    let saved = Saved {
        code: Some(new.code),
        ..Saved::from(&new.keys)
    };
    let text = serde_json::to_string(&saved).expect("only text and numbers");
    let text = (*new != which.standard()).then_some(text);
    set_text_setting(which.setting(), text.as_deref());
}

pub fn set(action: Action, new: &Keys) {
    let mut changes = changes();
    if *new == action.standard() {
        changes.remove(&action);
    } else {
        changes.insert(action, new.into());
    }
    save_changes(&changes);
}

/// Gives every shortcut its standard keys again.
pub fn reset() {
    set_text_setting(SHORTCUTS, None);
    for global in Global::ALL {
        set_text_setting(global.setting(), None);
    }
}

/// Every shortcut that can be changed, with its keys now.
pub fn all() -> Vec<(Owner, Keys)> {
    let globals = Global::ALL.map(|which| (Owner::Global(which), global(which).keys));
    let editor = Action::ALL.map(|action| (Owner::Editor(action), keys(action)));
    globals.into_iter().chain(editor).collect()
}

/// Whether `owner` can have `new`, while `all` are as they are.
pub fn check(owner: Owner, new: &Keys, all: &[(Owner, Keys)]) -> Result<(), Refusal> {
    let has_modifier = new.modifiers.intersects(COMMAND | OPTION | CONTROL);
    if matches!(owner, Owner::Global(_)) && !has_modifier {
        return Err(Refusal::NeedsModifier);
    }
    let others = all.iter().filter(|(other, _)| *other != owner);
    let others = others.map(|(other, keys)| (other.name(), keys.clone()));
    let user = others.chain(fixed()).find(|(_, keys)| keys == new);
    user.map_or(Ok(()), |(name, _)| Err(Refusal::Used(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard() -> Vec<(Owner, Keys)> {
        let globals = Global::ALL.map(|which| (Owner::Global(which), which.standard().keys));
        let editor = Action::ALL.map(|action| (Owner::Editor(action), action.standard()));
        globals.into_iter().chain(editor).collect()
    }

    #[test]
    fn the_standard_shortcuts_have_no_conflicts() {
        let all = standard();
        for (owner, keys) in &all {
            assert_eq!(check(*owner, keys, &all), Ok(()));
        }
    }

    #[test]
    fn taken_keys_are_refused_with_their_user() {
        let all = standard();
        let split = Owner::Editor(Action::Split);
        let try_out = |key, modifiers| check(split, &Keys::new(key, modifiers), &all);
        assert_eq!(try_out("z", NONE), Err(Refusal::Used("Add zoom")));
        assert_eq!(try_out("z", COMMAND), Err(Refusal::Used("Undo")));
        assert_eq!(try_out("z", SHIFT | COMMAND), Err(Refusal::Used("Redo")));
        let start = Err(Refusal::Used("Start or stop recording"));
        assert_eq!(try_out("r", OPTION | COMMAND), start);
        let mark = Err(Refusal::Used("Mark a zoom while recording"));
        assert_eq!(try_out("z", OPTION | COMMAND), mark);
        assert_eq!(try_out("z", OPTION), Ok(()));
        // Its own keys are fine.
        assert_eq!(try_out("b", COMMAND), Ok(()));
    }

    #[test]
    fn a_changed_shortcut_frees_its_old_keys() {
        let mut all = standard();
        all[3].1 = Keys::new("s", NONE);
        assert_eq!(all[3].0, Owner::Editor(Action::AddZoom));
        let split = Owner::Editor(Action::Split);
        assert_eq!(check(split, &Keys::new("z", NONE), &all), Ok(()));
        let used = Err(Refusal::Used("Add zoom"));
        assert_eq!(check(split, &Keys::new("s", NONE), &all), used);
    }

    #[test]
    fn the_shortcut_for_every_app_needs_a_modifier() {
        let all = standard();
        let owner = Owner::Global(Global::StartStop);
        let try_out = |modifiers| check(owner, &Keys::new("k", modifiers), &all);
        assert_eq!(try_out(NONE), Err(Refusal::NeedsModifier));
        assert_eq!(try_out(SHIFT), Err(Refusal::NeedsModifier));
        assert_eq!(try_out(CONTROL), Ok(()));
    }

    #[test]
    fn shortcuts_are_described_like_in_menus() {
        let text = |key, modifiers| describe(&Keys::new(key, modifiers));
        assert_eq!(text("d", COMMAND | SHIFT), "⇧⌘D");
        assert_eq!(text("r", COMMAND | OPTION | CONTROL), "⌃⌥⌘R");
        assert_eq!(text(BACKSPACE, NONE), "⌫");
        assert_eq!(text("\u{f702}", SHIFT), "⇧←");
        assert_eq!(text("\u{f708}", NONE), "F5");
    }

    #[test]
    fn changes_are_saved_by_name() {
        let changes = Changes::from([(Action::Split, Saved::from(&Keys::new("x", NONE)))]);
        let text = serde_json::to_string(&changes).unwrap();
        assert_eq!(text, r#"{"Split":{"key":"x","modifiers":0}}"#);
        let mut read: Changes = serde_json::from_str(&text).unwrap();
        let keys = read.remove(&Action::Split).map(Keys::from);
        assert_eq!(keys, Some(Keys::new("x", NONE)));
    }
}
