//! Keeps the display on. A display that goes to sleep sends no frames.

use objc2_foundation::{NSString, ns_string};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        kind: &NSString,
        level: u32,
        reason: &NSString,
        id: &mut u32,
    ) -> i32;
    safe fn IOPMAssertionRelease(id: u32) -> i32;
}

/// The display stays on while this exists.
pub struct Awake(u32);

impl Awake {
    pub fn new() -> Self {
        const ON: u32 = 255;
        let mut id = 0;
        // SAFETY: NSString is the same as the CFString this function takes.
        unsafe {
            IOPMAssertionCreateWithName(
                ns_string!("PreventUserIdleDisplaySleep"),
                ON,
                ns_string!("Recording the screen"),
                &mut id,
            );
        }
        Self(id)
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        IOPMAssertionRelease(self.0);
    }
}
