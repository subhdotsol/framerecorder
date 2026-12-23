//! Fonts for texts and captions: those of this Mac, and files that the user adds to the app.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Once;
use std::{fs, io};

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSFontDescriptor, NSFontFamilyAttribute, NSFontManager};
use objc2_foundation::{NSArray, NSString, NSURL};

use crate::lang::t;
use crate::library;

/// Where more fonts can be found. The browser opens it, and not the app.
pub const MORE: &str = "https://fonts.google.com";

/// Only this app sees the font.
const THIS_PROCESS: u32 = 1;

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontManagerRegisterFontsForURL(url: &NSURL, scope: u32, error: *mut *mut c_void) -> bool;
    fn CTFontManagerCreateFontDescriptorsFromURL(url: &NSURL) -> *mut NSArray<NSFontDescriptor>;
}

fn folder() -> io::Result<PathBuf> {
    Ok(library::support_folder()?.join("Fonts"))
}

/// Makes the files that the user has added known to macOS, once.
pub fn load() {
    static LOADED: Once = Once::new();
    LOADED.call_once(|| {
        // There is no folder until a font is added.
        let files = folder().and_then(fs::read_dir).into_iter().flatten();
        for file in files.flatten() {
            register(&file.path());
        }
    });
}

fn register(file: &Path) {
    if let Some(url) = NSURL::from_file_path(file) {
        // One that is known already stays as it is, which is fine.
        // SAFETY: a URL can be used as one of Core Foundation, and the error is optional.
        unsafe { CTFontManagerRegisterFontsForURL(&url, THIS_PROCESS, ptr::null_mut()) };
    }
}

/// The families that can be chosen, by name.
pub fn families(mtm: MainThreadMarker) -> Vec<String> {
    let families = NSFontManager::sharedFontManager(mtm).availableFontFamilies();
    let families = families.iter().map(|family| family.to_string());
    // Those with a dot are only for macOS itself.
    let mut families: Vec<_> = families.filter(|name| !name.starts_with('.')).collect();
    families.sort_by_key(|name| name.to_lowercase());
    families
}

/// The family in a font file. Nothing if it is none.
fn family_of(file: &Path) -> Option<String> {
    let url = NSURL::from_file_path(file)?;
    // SAFETY: the array is ours to release, and its descriptors can be used as those of AppKit.
    let fonts = unsafe { Retained::from_raw(CTFontManagerCreateFontDescriptorsFromURL(&url)) }?;
    // SAFETY: a constant.
    let family = fonts
        .firstObject()?
        .objectForKey(unsafe { NSFontFamilyAttribute })?;
    Some(family.downcast::<NSString>().ok()?.to_string())
}

/// Copies a font file into the app, so that it is there even if the original goes away. Returns
/// its family.
pub fn add(file: &Path) -> io::Result<String> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, t("this is not a font"));
    let family = family_of(file).ok_or_else(invalid)?;
    let name = file.file_name().ok_or_else(invalid)?;
    let folder = folder()?;
    fs::create_dir_all(&folder)?;
    let to = folder.join(name);
    if to != file {
        fs::copy(file, &to)?;
    }
    register(&to);
    Ok(family)
}
