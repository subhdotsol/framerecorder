//! The look that new recordings start with.

use std::fs;
use std::io;
use std::path::PathBuf;

use editor::scene::{Pace, Scene};
use objc2_foundation::{NSString, NSUserDefaults};

use crate::app::{setting, text_setting};
use crate::library;
use crate::settings::{CINEMATIC, MOTION, NO_CONNECTED_ZOOMS};

/// Off by the user. New recordings get zooms unless this is set.
pub const NO_ZOOMS: &str = "noAutomaticZooms";

fn file() -> io::Result<PathBuf> {
    Ok(library::support_folder()?.join("look.json"))
}

/// Saves how `scene` looks, without what belongs to its recording.
pub fn keep(scene: &Scene) -> io::Result<()> {
    let mut look = Scene::default();
    apply(scene, &mut look);
    let (file, draft) = (file()?, file()?.with_extension("draft"));
    fs::write(&draft, serde_json::to_vec_pretty(&look)?)?;
    fs::rename(draft, file)
}

/// The saved look. A file that cannot be read counts as none.
pub fn kept() -> Option<Scene> {
    serde_json::from_slice(&fs::read(file().ok()?).ok()?).ok()
}

/// Gives `scene` the look of another one. What it is made of stays.
pub fn apply(look: &Scene, scene: &mut Scene) {
    let own = std::mem::replace(scene, look.clone());
    scene.zooms = own.zooms;
    scene.parts = own.parts;
    scene.captions = own.captions;
    scene.crop = own.crop;
    scene.extras = own.extras;
    scene.sounds = own.sounds;
    scene.notes = own.notes;
    scene.marks = own.marks;
}

pub fn adds_zooms() -> bool {
    // The editor may be a process without a bundle, and then has the same settings as the app.
    !NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(NO_ZOOMS))
}

/// Gives a new recording the movement that was chosen in the settings.
pub fn set_movement(scene: &mut Scene) {
    let is_cinematic = text_setting(MOTION).as_deref() == Some(CINEMATIC);
    scene.pace = if is_cinematic {
        Pace::Cinematic
    } else {
        Pace::Focused
    };
    scene.connects_zooms = !setting(NO_CONNECTED_ZOOMS);
}
