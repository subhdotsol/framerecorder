//! All videos of a project, one after the other: the recording first, and then what was added.
//! Clips are ranges of the reel.

use std::path::{Path, PathBuf};

use media::Reason;

use crate::export::Stored;
use crate::scene::Extra;

/// The facecam of a recording, next to its video.
const FACECAM: &str = "camera.mov";
/// The sounds of a recording on their own. They are only there if there are two.
const MICROPHONE: &str = "mic.m4a";
const SYSTEM: &str = "system.m4a";

#[derive(Clone, Debug)]
pub struct Facecam {
    pub path: PathBuf,
    pub(crate) stored: Stored,
}

impl Facecam {
    /// Nothing for a file that is missing or cannot be played.
    fn open(path: PathBuf) -> Option<Self> {
        let stored = path.exists().then(|| Stored::of(&path).ok())??;
        Some(Self { path, stored })
    }
}

/// The two sounds of a recording.
#[derive(Clone, Debug)]
pub struct Sounds {
    pub microphone: PathBuf,
    pub system: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Source {
    pub path: PathBuf,
    /// Where it is on the reel, in seconds.
    pub start: f64,
    pub length: f64,
    pub(crate) stored: Stored,
    pub facecam: Option<Facecam>,
    pub sounds: Option<Sounds>,
}

impl Source {
    /// Width and height in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.stored.upright()
    }
}

#[derive(Clone, Debug)]
pub struct Reel(Vec<Source>);

impl Reel {
    /// `facecam` replaces what the camera recorded, if there is one.
    pub fn open(video: &Path, extras: &[Extra], facecam: Option<&Path>) -> Result<Self, Reason> {
        let length = media::video_length(video).ok_or("the recording cannot be played")?;
        let mut sources: Vec<Source> = Vec::new();
        let first = Extra {
            path: video.into(),
            length: length.as_secs_f64(),
        };
        let mut start = 0.0;
        for extra in std::iter::once(&first).chain(extras) {
            let stored = Stored::of(&extra.path).map_err(|_| {
                let name = extra.path.file_name().unwrap_or_default().to_string_lossy();
                format!("the video {name} is missing or cannot be played")
            })?;
            let own = || extra.path.with_extension(FACECAM);
            let facecam = facecam.filter(|_| sources.is_empty());
            let facecam = Facecam::open(facecam.map_or_else(own, Path::to_path_buf));
            let sounds = Sounds {
                microphone: extra.path.with_extension(MICROPHONE),
                system: extra.path.with_extension(SYSTEM),
            };
            let has_sounds = sounds.microphone.exists() && sounds.system.exists();
            sources.push(Source {
                path: extra.path.clone(),
                start,
                length: extra.length,
                stored,
                facecam,
                sounds: has_sounds.then_some(sounds),
            });
            start += extra.length;
        }
        Ok(Self(sources))
    }

    pub fn sources(&self) -> &[Source] {
        &self.0
    }

    /// The recording itself.
    pub fn first(&self) -> &Source {
        &self.0[0]
    }

    pub fn lengths(&self) -> Vec<f64> {
        self.0.iter().map(|source| source.length).collect()
    }

    pub fn length(&self) -> f64 {
        self.0.iter().map(|source| source.length).sum()
    }

    /// The video that holds this moment.
    pub fn at(&self, moment: f64) -> &Source {
        let next = self.0.partition_point(|source| source.start <= moment);
        &self.0[next.max(1) - 1]
    }
}
