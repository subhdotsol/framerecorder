//! Keyboard shortcuts that work in every app.
//!
//! This is the only way to get them without the permission to watch all keys.

use std::ffi::c_void;
use std::ptr;

use objc2_app_kit::NSEventModifierFlags;

use crate::app::{self, App};
use crate::shortcuts::{Global, GlobalKeys};

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[repr(C)]
struct EventKind {
    class: u32,
    kind: u32,
}

#[repr(C)]
struct KeyId {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: usize,
        kinds: *const EventKind,
        data: *mut c_void,
        reference: *mut *mut c_void,
    ) -> i32;
    fn RemoveEventHandler(reference: *mut c_void) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        wanted: u32,
        kind: *mut u32,
        size: usize,
        length: *mut usize,
        value: *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: KeyId,
        target: *mut c_void,
        options: u32,
        reference: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(reference: *mut c_void) -> i32;
}

const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const PRESSED: u32 = 5;
/// The parameter that says which shortcut an event is about, and its kind.
const DIRECT: u32 = u32::from_be_bytes(*b"----");
const KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
const SIGNATURE: u32 = u32::from_be_bytes(*b"FRec");
/// Lets the next handler have the event.
const NOT_HANDLED: i32 = -9874;
/// The modifiers, and what Carbon calls them.
const MODIFIERS: [(NSEventModifierFlags, u32); 4] = [
    (NSEventModifierFlags::Command, 1 << 8),
    (NSEventModifierFlags::Shift, 1 << 9),
    (NSEventModifierFlags::Option, 1 << 11),
    (NSEventModifierFlags::Control, 1 << 12),
];

/// The shortcut works for as long as this exists.
pub struct HotKey {
    key: *mut c_void,
    handler: *mut c_void,
}

/// `own` is the number of the shortcut that the handler is for.
extern "C" fn pressed(_: *mut c_void, event: *mut c_void, own: *mut c_void) -> i32 {
    let mut id = KeyId {
        signature: 0,
        id: 0,
    };
    // SAFETY: `id` has the size and the layout that this parameter has.
    unsafe {
        GetEventParameter(
            event,
            DIRECT,
            KEY_ID,
            ptr::null_mut(),
            size_of::<KeyId>(),
            ptr::null_mut(),
            ptr::from_mut(&mut id).cast(),
        );
    }
    if id.signature != SIGNATURE || id.id as usize != own.addr() {
        return NOT_HANDLED;
    }
    app::on_main(if id.id == Global::StartStop as u32 {
        App::start_or_stop
    } else {
        App::mark_zoom
    });
    0
}

impl HotKey {
    /// Fails if another app already has the shortcut.
    pub fn new(which: Global, shortcut: &GlobalKeys) -> Option<Self> {
        let held = MODIFIERS.iter();
        let held = held.filter(|(modifier, _)| shortcut.keys.modifiers.contains(*modifier));
        let modifiers = held.map(|(_, carbon)| carbon).sum();
        let kinds = EventKind {
            class: KEYBOARD,
            kind: PRESSED,
        };
        let id = KeyId {
            signature: SIGNATURE,
            id: which as u32,
        };
        // Not an address, only a number to compare.
        let own = ptr::without_provenance_mut(which as usize);
        let (mut key, mut handler) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: the arguments have the types that Carbon documents.
        unsafe {
            let target = GetApplicationEventTarget();
            if InstallEventHandler(target, pressed, 1, &kinds, own, &mut handler) != 0 {
                return None;
            }
            if RegisterEventHotKey(shortcut.code.into(), modifiers, id, target, 0, &mut key) != 0 {
                RemoveEventHandler(handler);
                return None;
            }
        }
        Some(Self { key, handler })
    }
}

impl Drop for HotKey {
    fn drop(&mut self) {
        // SAFETY: both come from `new`, and are released once.
        unsafe {
            UnregisterEventHotKey(self.key);
            RemoveEventHandler(self.handler);
        }
    }
}
