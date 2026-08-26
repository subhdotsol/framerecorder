//! The app: menu bar, controls, library and editor.
//!
//! The UI sends commands and shows state. It never owns the recording pipeline. The editor is the
//! same program in a process of its own, started as `framerecorder --edit VIDEO`.

mod app;
mod area;
mod awake;
mod bubble;
mod controller;
mod crop;
mod export;
mod home;
mod hotkey;
mod library;
mod look;
mod panel;
mod panels;
mod rail;
mod settings;
mod studio;
mod tracks;
mod widgets;

use std::path::Path;

use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSAlert, NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::{NSString, ns_string};

fn main() {
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    let application = NSApplication::sharedApplication(mtm);
    // In the menu bar only, without a Dock icon, until a window opens.
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let mut arguments = std::env::args_os().skip(1);
    if arguments
        .next()
        .is_some_and(|argument| argument == "--edit")
        && let Some(video) = arguments.next()
    {
        return edit(Path::new(&video), &application, mtm);
    }
    // The application does not keep its delegate alive, so this function does.
    let app = app::App::new(mtm);
    application.setDelegate(Some(ProtocolObject::from_ref(&*app)));
    application.run();
}

fn edit(video: &Path, application: &NSApplication, mtm: MainThreadMarker) {
    match studio::Studio::open(video, mtm) {
        Ok(studio) => {
            application.setDelegate(Some(ProtocolObject::from_ref(&*studio)));
            application.run();
        }
        Err(reason) => {
            let alert = NSAlert::new(mtm);
            alert.setMessageText(ns_string!("The recording cannot be edited"));
            alert.setInformativeText(&NSString::from_str(&controller::sentence(&reason)));
            application.activate();
            alert.runModal();
        }
    }
}
