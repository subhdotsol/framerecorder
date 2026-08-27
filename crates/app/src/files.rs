//! Where recordings go.

use std::io;
use std::path::PathBuf;

use objc2_foundation::{NSDate, NSDateFormatter, ns_string};

/// `Frame Recorder` in the user's Movies folder. Created if it does not exist.
pub fn folder() -> io::Result<PathBuf> {
    let home = std::env::home_dir().ok_or_else(|| io::Error::other("no home folder"))?;
    let folder = home.join("Movies/Frame Recorder");
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// A path for a new recording, named after the current time.
pub fn new_recording() -> io::Result<PathBuf> {
    let format = NSDateFormatter::new();
    format.setDateFormat(Some(ns_string!("yyyy-MM-dd 'at' HH.mm.ss")));
    let name = format!("Recording {}", format.stringFromDate(&NSDate::now()));
    let folder = folder()?;
    let mut path = folder.join(format!("{name}.mp4"));
    let mut copy = 2;
    while path.exists() {
        path = folder.join(format!("{name} {copy}.mp4"));
        copy += 1;
    }
    Ok(path)
}
