//! The app: menu bar, controls, library and editor.
//!
//! The UI sends commands and shows state. It never owns the recording pipeline.

mod app;
mod area;
mod awake;
mod bubble;
mod controller;
mod crop;
mod export;
mod fonts;
mod home;
mod hotkey;
mod lang;
mod library;
mod look;
mod panel;
mod panels;
mod rail;
mod settings;
mod shortcuts;
mod stage;
mod studio;
mod theme;
mod tracks;
mod widgets;

use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

fn main() {
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    let application = NSApplication::sharedApplication(mtm);
    // In the menu bar only, without a Dock icon, until a window opens.
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    theme::apply(&application);
    // The application does not keep its delegate alive, so this function does.
    let app = app::App::new(mtm);
    application.setDelegate(Some(ProtocolObject::from_ref(&*app)));
    application.run();
}
