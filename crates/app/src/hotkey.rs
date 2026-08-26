//! One keyboard shortcut that works in every app: ⌥⌘R starts and stops a recording.
//!
//! This is the only way to get one without the permission to watch all keys.

use std::ffi::c_void;
use std::ptr;

use crate::app;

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
const R: u32 = 15;
const COMMAND: u32 = 1 << 8;
const OPTION: u32 = 1 << 11;

/// The shortcut works for as long as this exists.
pub struct HotKey {
    key: *mut c_void,
    handler: *mut c_void,
}

extern "C" fn pressed(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
    app::on_main(app::App::start_or_stop);
    0
}

impl HotKey {
    /// Fails if another app already has the shortcut.
    pub fn new() -> Option<Self> {
        let kinds = EventKind {
            class: KEYBOARD,
            kind: PRESSED,
        };
        let id = KeyId {
            signature: u32::from_be_bytes(*b"FRec"),
            id: 1,
        };
        let (mut key, mut handler) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: the arguments have the types that Carbon documents, and `pressed` does not use
        // its own.
        unsafe {
            let target = GetApplicationEventTarget();
            if InstallEventHandler(target, pressed, 1, &kinds, ptr::null_mut(), &mut handler) != 0 {
                return None;
            }
            if RegisterEventHotKey(R, COMMAND | OPTION, id, target, 0, &mut key) != 0 {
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
