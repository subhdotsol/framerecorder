//! The recordings on disk: where they are, what belongs to them, and how to change them.
//!
//! Next to `NAME.mp4` there can be `NAME.json` with details, `NAME.cursor.jsonl` with the pointer,
//! and `NAME.system.m4a` and `NAME.mic.m4a` with separate sound. While a recording is running,
//! `NAME.unfinished.json` is there and locked. One that is not locked is from a crash.

use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use objc2_foundation::{
    NSDate, NSDateFormatter, NSFileManager, NSString, NSURL, NSUserDefaults, ns_string,
};
use serde::{Deserialize, Serialize};

use crate::lang::{self, fill, t};

const DETAILS: &str = "json";
const UNFINISHED: &str = "unfinished.json";
/// Everything that can belong to a video, by what replaces its extension.
const COMPANIONS: [&str; 7] = [
    DETAILS,
    UNFINISHED,
    "cursor.jsonl",
    "system.m4a",
    "mic.m4a",
    "camera.mov",
    "edit.json",
];

/// The setting for a folder that the user chose.
const FOLDER: &str = "recordingsFolder";

fn default_folder() -> io::Result<PathBuf> {
    let home = std::env::home_dir().ok_or_else(|| io::Error::other("no home folder"))?;
    Ok(home.join("Movies/Frame Recorder"))
}

/// Where recordings are: a folder that the user chose, or `Frame Recorder` in Movies.
pub fn folder() -> io::Result<PathBuf> {
    let chosen = NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str(FOLDER));
    let Some(chosen) = chosen else {
        let folder = default_folder()?;
        fs::create_dir_all(&folder)?;
        return Ok(folder);
    };
    let folder = PathBuf::from(chosen.to_string());
    if !folder.is_dir() {
        let message = fill(
            t("the recordings folder {} is not there"),
            &[&folder.to_string_lossy()],
        );
        return Err(io::Error::new(io::ErrorKind::NotFound, message));
    }
    Ok(folder)
}

/// Uses another folder from now on, or the default one. Older recordings stay where they are.
pub fn choose_folder(folder: Option<&Path>) {
    let defaults = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str(FOLDER);
    match folder {
        Some(folder) => {
            let folder = NSString::from_str(&folder.to_string_lossy());
            // SAFETY: a string is a valid setting.
            unsafe { defaults.setObject_forKey(Some(&folder), &key) };
        }
        None => defaults.removeObjectForKey(&key),
    }
}

/// Seconds since 1970 as a date for the user, in the order that is usual in their language.
pub fn format_date(created: u64) -> String {
    let formatter = NSDateFormatter::new();
    formatter.setLocale(Some(&lang::locale()));
    formatter.setLocalizedDateFormatFromTemplate(ns_string!("d MMM yyyy HH:mm"));
    let date = NSDate::dateWithTimeIntervalSince1970(created as f64);
    formatter.stringFromDate(&date).to_string()
}

/// A path for a new recording, named after the current time.
pub fn new_path() -> io::Result<PathBuf> {
    let now = NSDate::now();
    let formatter = NSDateFormatter::new();
    let [date, time] = [ns_string!("yyyy-MM-dd"), ns_string!("HH.mm.ss")].map(|format| {
        formatter.setDateFormat(Some(format));
        formatter.stringFromDate(&now).to_string()
    });
    let name = fill(t("Recording {} at {}"), &[&date, &time]);
    let folder = folder()?;
    let mut path = folder.join(format!("{name}.mp4"));
    let mut copy = 2;
    while path.exists() {
        path = folder.join(format!("{name} {copy}.mp4"));
        copy += 1;
    }
    Ok(path)
}

/// What `NAME.json` says about a recording.
#[derive(Debug, Serialize, Deserialize)]
struct Details {
    version: u32,
    /// The display or window that was recorded.
    source: String,
    /// Seconds since 1970.
    created: u64,
    /// Seconds. Zero until the recording is finished.
    length: f64,
}

impl Details {
    fn read(path: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    /// Replaces the file in one step, so that it is never half written.
    fn write(&self, path: &Path) -> io::Result<()> {
        let draft = path.with_extension("draft");
        fs::write(&draft, serde_json::to_vec_pretty(self)?)?;
        fs::rename(draft, path)
    }
}

/// Marks a recording as running for as long as this exists.
pub struct Running {
    video: PathBuf,
    details: Details,
    /// Locked. macOS releases the lock when the process ends, however that happens.
    _file: File,
}

impl Running {
    pub fn start(video: &Path, source: &str) -> io::Result<Self> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let details = Details {
            version: 1,
            source: source.into(),
            created: now.unwrap_or_default().as_secs(),
            length: 0.0,
        };
        let mut file = File::create(video.with_extension(UNFINISHED))?;
        // Some network disks cannot lock files. Recording there is still fine.
        let _ = file.lock();
        file.write_all(&serde_json::to_vec_pretty(&details)?)?;
        Ok(Self {
            video: video.into(),
            details,
            _file: file,
        })
    }

    pub fn finish(mut self, length: Duration) -> io::Result<()> {
        self.details.length = length.as_secs_f64();
        self.details.write(&self.video.with_extension(DETAILS))?;
        fs::remove_file(self.video.with_extension(UNFINISHED))
    }
}

/// What became of a recording that was not finished properly.
pub enum Recovered {
    Saved(PathBuf),
    /// Nothing could be played, so all of it was deleted.
    Lost,
}

/// Saves what there is of an unfinished recording, and deletes the rest.
pub fn recover(video: &Path) -> Recovered {
    let unfinished = video.with_extension(UNFINISHED);
    let Some(length) = capture::video_length(video) else {
        for file in files_of(video) {
            let _ = fs::remove_file(file);
        }
        return Recovered::Lost;
    };
    if let Some(mut details) = Details::read(&unfinished) {
        details.length = length.as_secs_f64();
        // Without its details, the recording is still in the list.
        let _ = details.write(&video.with_extension(DETAILS));
    }
    let _ = fs::remove_file(unfinished);
    Recovered::Saved(video.into())
}

/// Recovers all recordings that were interrupted by a crash.
pub fn recover_all() -> Vec<Recovered> {
    let Ok(entries) = folder().and_then(fs::read_dir) else {
        return Vec::new();
    };
    let paths = entries.filter_map(|entry| Some(entry.ok()?.path()));
    let videos = paths.filter_map(|path| {
        let name = path.file_name()?.to_str()?;
        let name = name.strip_suffix(UNFINISHED)?;
        // Locked means that another copy of the app is recording it right now.
        File::open(&path).ok()?.try_lock().ok()?;
        Some(path.with_file_name(format!("{name}mp4")))
    });
    videos.map(|video| recover(&video)).collect()
}

/// A finished recording in the list.
#[derive(Clone, Debug)]
pub struct Entry {
    pub video: PathBuf,
    pub name: String,
    /// Seconds since 1970.
    pub created: u64,
    pub length: Option<Duration>,
    /// Bytes, with everything that belongs to it.
    pub size: u64,
}

/// All finished recordings, the newest first.
pub fn list() -> io::Result<Vec<Entry>> {
    let paths = fs::read_dir(folder()?)?.filter_map(|entry| Some(entry.ok()?.path()));
    let videos = paths.filter(|path| {
        let extension = path.extension().unwrap_or_default();
        (extension == "mp4" || extension == "mov") && !path.with_extension(UNFINISHED).exists()
    });
    // The facecam belongs to another video.
    let videos = videos.filter(|video| !video.to_string_lossy().ends_with(".camera.mov"));
    let mut entries: Vec<Entry> = videos.filter_map(|video| entry(&video)).collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.created));
    Ok(entries)
}

fn entry(video: &Path) -> Option<Entry> {
    let details = Details::read(&video.with_extension(DETAILS));
    let created = match &details {
        Some(details) => details.created,
        None => {
            let created = fs::metadata(video).ok()?.created().ok()?;
            created.duration_since(UNIX_EPOCH).ok()?.as_secs()
        }
    };
    let sizes = files_of(video);
    let sizes = sizes.iter().filter_map(|file| fs::metadata(file).ok());
    Some(Entry {
        name: video.file_stem()?.to_string_lossy().into(),
        created,
        length: match details {
            Some(details) => Some(Duration::from_secs_f64(details.length.max(0.0))),
            None => capture::video_length(video),
        },
        size: sizes.map(|file| file.len()).sum(),
        video: video.into(),
    })
}

/// The user's own wallpapers. Pictures that are put here can be chosen in the editor.
pub fn wallpaper_folder() -> io::Result<PathBuf> {
    let folder = support_folder()?.join("Wallpapers");
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Where the app keeps what belongs to it and not to a recording.
pub fn support_folder() -> io::Result<PathBuf> {
    let home = std::env::home_dir().ok_or_else(|| io::Error::other("no home folder"))?;
    let folder = home.join("Library/Application Support/Frame Recorder");
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Where the small picture of `video` is kept. A video that has changed gets another one.
pub fn picture_file(video: &Path) -> io::Result<PathBuf> {
    let details = fs::metadata(video)?;
    let mut hash = DefaultHasher::new();
    (video, details.len(), details.modified()?).hash(&mut hash);
    let folder = picture_folder()?;
    fs::create_dir_all(&folder)?;
    Ok(folder.join(format!("{:016x}.jpg", hash.finish())))
}

fn picture_folder() -> io::Result<PathBuf> {
    let home = std::env::home_dir().ok_or_else(|| io::Error::other("no home folder"))?;
    Ok(home.join("Library/Caches/com.subhdotsol.framerecorder/Pictures"))
}

/// Deletes the small pictures of all videos but these.
pub fn remove_other_pictures(videos: &[PathBuf]) -> io::Result<()> {
    let used: Vec<_> = videos.iter().filter_map(|v| picture_file(v).ok()).collect();
    for file in fs::read_dir(picture_folder()?)? {
        let file = file?.path();
        if !used.contains(&file) {
            fs::remove_file(file)?;
        }
    }
    Ok(())
}

/// The user's own wallpapers, and then those of macOS that are on this Mac in full size.
pub fn wallpapers() -> Vec<PathBuf> {
    let mut all = wallpaper_folder().map_or_else(|_| Vec::new(), |folder| pictures(&folder));
    all.extend(pictures(Path::new("/System/Library/Desktop Pictures")));
    all
}

/// The pictures in `folder`, by name.
pub fn pictures(folder: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).into_iter().flatten();
    let files = files.filter_map(|file| Some(file.ok()?.path()));
    let mut files: Vec<_> = files.filter(|file| is_picture(file)).collect();
    files.sort();
    files
}

fn is_picture(file: &Path) -> bool {
    let kind = file.extension().unwrap_or_default().to_ascii_lowercase();
    let kinds = ["jpg", "jpeg", "png", "heic", "webp", "tiff"];
    let is_hidden = file
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('.'));
    !is_hidden && kinds.iter().any(|known| kind == *known)
}

/// Copies a picture to the user's wallpapers, so that it is there even if the original goes away.
pub fn add_wallpaper(file: &Path) -> io::Result<PathBuf> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, t("this is not a picture"));
    let name = file
        .file_name()
        .filter(|_| is_picture(file))
        .ok_or_else(invalid)?;
    let to = wallpaper_folder()?.join(name);
    if to != file {
        fs::copy(file, &to)?;
    }
    Ok(to)
}

/// Copies a video into the library. On most disks this takes no time and no space.
pub fn import(file: &Path) -> io::Result<()> {
    let invalid = |message: &str| io::Error::new(io::ErrorKind::InvalidInput, message);
    let extension = file.extension().unwrap_or_default().to_ascii_lowercase();
    if extension != "mp4" && extension != "mov" {
        return Err(invalid(t("only MP4 and MOV videos can be imported")));
    }
    if capture::video_length(file).is_none() {
        return Err(invalid(t("this video cannot be played")));
    }
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let extension = extension.to_string_lossy();
    let folder = folder()?;
    let mut to = folder.join(format!("{name}.{extension}"));
    let mut copy = 2;
    while to.exists() {
        to = folder.join(format!("{name} {copy}.{extension}"));
        copy += 1;
    }
    fs::copy(file, to).map(|_| ())
}

/// The video and everything that belongs to it, as far as it exists.
fn files_of(video: &Path) -> Vec<PathBuf> {
    let companions = COMPANIONS.map(|companion| video.with_extension(companion));
    let mut files: Vec<_> = companions.into();
    files.push(video.into());
    files.retain(|file| file.exists());
    files
}

/// Renames a recording with everything that belongs to it, and returns its new path.
pub fn rename(video: &Path, name: &str) -> io::Result<PathBuf> {
    let name = name.trim();
    let invalid = |message: &str| io::Error::new(io::ErrorKind::InvalidInput, message);
    if name.is_empty() || name.starts_with('.') {
        return Err(invalid(t("a name cannot be empty or start with a dot")));
    }
    if name.contains(['/', ':']) {
        return Err(invalid(t("a name cannot contain / or :")));
    }
    let old = video.file_stem().unwrap_or_default().to_string_lossy();
    if name == old {
        return Ok(video.into());
    }
    let moves: Vec<_> = files_of(video)
        .into_iter()
        .filter_map(|file| {
            let ending = file.file_name()?.to_str()?.strip_prefix(&*old)?.to_owned();
            Some((file.clone(), file.with_file_name(format!("{name}{ending}"))))
        })
        .collect();
    // On most disks, a change of case finds the file itself.
    let is_same = name.to_lowercase() == old.to_lowercase();
    if !is_same && moves.iter().any(|(_, new)| new.exists()) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            fill(t("there already is a recording named {}"), &[name]),
        ));
    }
    for (done, (from, to)) in moves.iter().enumerate() {
        if let Err(error) = fs::rename(from, to) {
            // All or nothing.
            for (from, to) in &moves[..done] {
                let _ = fs::rename(to, from);
            }
            return Err(error);
        }
    }
    let extension = video.extension().unwrap_or_default().to_string_lossy();
    Ok(video.with_file_name(format!("{name}.{extension}")))
}

/// Moves a recording to the Trash with everything that belongs to it.
pub fn trash(video: &Path) -> io::Result<()> {
    let manager = NSFileManager::defaultManager();
    // The video first. If that fails, nothing has changed.
    for file in files_of(video).iter().rev() {
        let url = NSURL::from_file_path(file).ok_or_else(|| io::Error::other("invalid path"))?;
        manager
            .trashItemAtURL_resultingItemURL_error(&url, None)
            .map_err(|error| io::Error::other(error.localizedDescription().to_string()))?;
    }
    Ok(())
}
