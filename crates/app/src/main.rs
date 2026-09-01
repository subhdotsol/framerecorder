//! The AppKit recorder: menu bar, controls and source picker. The GPUI editor is a separate program.
//!
//! The UI sends commands and shows state. It never owns the recording pipeline.

mod app;
mod area;
mod awake;
mod controller;
mod library;
mod panel;
mod recordings;

use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

fn main() {
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    let application = NSApplication::sharedApplication(mtm);
    // In the menu bar only, without a Dock icon.
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    // The application does not keep its delegate alive, so this function does.
    let app = app::App::new(mtm);
    application.setDelegate(Some(ProtocolObject::from_ref(&*app)));
    application.run();
}
