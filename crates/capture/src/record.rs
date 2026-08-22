//! Recording to a file. macOS encodes and writes the video, so no pixels pass through our code.

use std::ffi::CString;
use std::io;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use screencapturekit::prelude::{SCContentFilter, SCStream};
use screencapturekit::recording_output::{
    RecordingCallbacks, SCRecordingOutput, SCRecordingOutputCodec, SCRecordingOutputConfiguration,
    SCRecordingOutputFileType,
};

use crate::cursor::CursorLog;
use crate::{Error, FrameExt, FrameStatus, Rect, Settings, Source, open_stream};

/// How long macOS may take to start the file or to finish it.
const FILE_TIMEOUT: Duration = Duration::from_secs(10);
/// macOS does not report a full disk, and a file it cannot finish does not play. So we stop while
/// this many bytes are left.
const MIN_FREE_SPACE: u64 = 200_000_000;
/// Seconds without a new frame before we ask for one, and then before we call the capture stuck.
const STILL: f64 = 2.0;
const STUCK: f64 = 3.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Codec {
    /// Plays almost anywhere, but Apple's encoder needs over 250 MB for it at 4K.
    H264,
    /// About 50 MB less at 4K.
    #[default]
    Hevc,
}

#[derive(Clone, Copy, Debug)]
pub struct RecordSettings {
    pub capture: Settings,
    pub codec: Codec,
    pub system_audio: bool,
}

impl Default for RecordSettings {
    fn default() -> Self {
        Self {
            capture: Settings {
                // For a smooth 60. Asked for exactly 60, macOS skips frames on 120 Hz displays.
                fps: 90,
                // The most macOS allows. The encoder holds frames for a while: with 4, a third of
                // them were lost, and with 6, a half-second stall slowed the rest of the video.
                queue_depth: 8,
                size: None,
            },
            codec: Codec::default(),
            system_audio: false,
        }
    }
}

/// The clock ScreenCaptureKit uses for its timestamps, in seconds.
pub(crate) fn now() -> f64 {
    const CLOCK_UPTIME_RAW: u32 = 8;
    unsafe extern "C" {
        safe fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    clock_gettime_nsec_np(CLOCK_UPTIME_RAW) as f64 / 1e9
}

/// Free space for the file at `path`, which does not have to exist yet.
fn free_space(path: &Path) -> io::Result<u64> {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    let folder = CString::new(folder.unwrap_or(Path::new(".")).as_os_str().as_bytes())?;
    let mut info = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the path ends with a null byte, and `info` is only read after a successful call.
    unsafe {
        if libc::statfs(folder.as_ptr(), info.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        let info = info.assume_init();
        Ok(info.f_bavail * u64::from(info.f_bsize))
    }
}

fn check_space(path: &Path) -> Result<(), Error> {
    if free_space(path).map_err(Error::File)? < MIN_FREE_SPACE {
        let message = "less than 200 MB left on the disk";
        return Err(Error::File(io::Error::new(
            io::ErrorKind::StorageFull,
            message,
        )));
    }
    Ok(())
}

/// What the frame callback learns from the frames before dropping them.
#[derive(Default)]
pub(crate) struct Progress {
    /// When the first frame was shown. This is time zero of the video.
    pub first_frame: OnceLock<f64>,
    /// When the last new frame arrived, as `f64` bits. A still screen sends none.
    last_frame: AtomicU64,
    frames: AtomicU64,
    /// Where the captured content is on the screen, in points.
    pub area: Mutex<Option<Rect>>,
}

enum Event {
    Started,
    /// The file is complete, or could not be written. Nothing follows this.
    Ended(Result<(), Error>),
    /// The capture stopped by itself. macOS still finishes the file after this.
    Interrupted(Error),
}

/// A recording in progress. Dropping it without `stop` leaves an unfinished file.
pub struct Recording {
    stream: SCStream,
    refresh: Option<[SCContentFilter; 2]>,
    refreshes: usize,
    /// When we asked for a frame that has not arrived yet.
    asked: Option<f64>,
    output: SCRecordingOutput,
    events: Receiver<Event>,
    /// How writing the file ended, once it has.
    end: Option<Result<(), Error>>,
    /// Why the recording has to end early.
    interrupted: Option<Error>,
    progress: Arc<Progress>,
    cursor: CursorLog,
    path: PathBuf,
}

/// A finished recording.
pub struct Finished {
    pub video: PathBuf,
    /// The cursor log next to the video. It can fail without harming the video.
    pub cursor: io::Result<PathBuf>,
    /// Why the recording ended before `stop`, if it did. The video is complete up to that point.
    pub ended_early: Option<Error>,
}

fn wait_for_start(events: &Receiver<Event>) -> Result<(), Error> {
    match events.recv_timeout(FILE_TIMEOUT) {
        Ok(Event::Started) => Ok(()),
        Ok(Event::Ended(Err(error)) | Event::Interrupted(error)) => Err(error),
        Ok(Event::Ended(Ok(()))) | Err(_) => {
            Err(Error::Recording("macOS did not start the file".into()))
        }
    }
}

impl Recording {
    /// Records `source` to `path` and returns once macOS is writing the file.
    ///
    /// The extension picks the file type: `mov`, or MP4 for anything else.
    /// The cursor log goes next to it, as `NAME.cursor.jsonl`.
    pub fn start(source: Source, settings: RecordSettings, path: &Path) -> Result<Self, Error> {
        if path.exists() {
            let message = format!("{} already exists", path.display());
            return Err(Error::File(io::Error::new(
                io::ErrorKind::AlreadyExists,
                message,
            )));
        }
        check_space(path)?;
        let file_type = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mov"))
        {
            SCRecordingOutputFileType::MOV
        } else {
            SCRecordingOutputFileType::MP4
        };
        let config = SCRecordingOutputConfiguration::new()?
            .with_output_url(path)
            .map_err(|e| Error::File(io::Error::new(io::ErrorKind::InvalidInput, e)))?
            .with_video_codec(match settings.codec {
                Codec::H264 => SCRecordingOutputCodec::H264,
                Codec::Hevc => SCRecordingOutputCodec::HEVC,
            })
            .with_output_file_type(file_type);

        let (sender, events) = channel();
        let (started, failed, stopped) = (sender.clone(), sender.clone(), sender.clone());
        let callbacks = RecordingCallbacks::new()
            .on_start(move || drop(started.send(Event::Started)))
            .on_fail(move |e| drop(failed.send(Event::Ended(Err(Error::Recording(e))))))
            .on_finish(move || drop(sender.send(Event::Ended(Ok(())))));
        let output = SCRecordingOutput::new_with_delegate(&config, callbacks)
            .ok_or_else(|| Error::Recording("macOS did not create the recording".into()))?;

        let progress = Arc::new(Progress::default());
        let frames = progress.clone();
        let stream = open_stream(
            source,
            settings.capture,
            settings.system_audio,
            move |frame| {
                if frame.frame_status() != Some(FrameStatus::Complete) {
                    return;
                }
                if let Some(shown) = frame.presentation_timestamp().as_seconds() {
                    frames.first_frame.get_or_init(|| shown);
                }
                *frames.area.lock().unwrap() = frame.screen_rect();
                frames.last_frame.store(now().to_bits(), Ordering::Relaxed);
                frames.frames.fetch_add(1, Ordering::Release);
            },
            move |error| drop(stopped.send(Event::Interrupted(error.into()))),
        )?;
        let refresh = source.refresh_filters()?;
        // Added before the start, so the first frame is in the file.
        stream.add_recording_output(&output)?;
        let cursor_path = path.with_extension("cursor.jsonl");
        // This also finds a missing or read-only folder, which macOS reports only at the end.
        let cursor =
            CursorLog::start(cursor_path.clone(), progress.clone()).map_err(Error::File)?;
        let started = stream
            .start_capture()
            .map_err(Error::from)
            .and_then(|()| wait_for_start(&events));
        if let Err(error) = started {
            drop(cursor);
            let _ = std::fs::remove_file(cursor_path);
            return Err(error);
        }
        Ok(Self {
            stream,
            refresh,
            refreshes: 0,
            asked: None,
            output,
            events,
            end: None,
            interrupted: None,
            progress,
            cursor,
            path: path.to_owned(),
        })
    }

    /// Length of the video so far.
    pub fn elapsed(&self) -> Duration {
        let seconds = self.output.recorded_duration().as_seconds();
        Duration::try_from_secs_f64(seconds.unwrap_or(0.0)).unwrap_or_default()
    }

    /// New frames macOS delivered so far.
    pub fn frames(&self) -> u64 {
        self.progress.frames.load(Ordering::Acquire)
    }

    /// Whether the recording ended by itself or has to end: no new pictures, or a full disk.
    /// Call this about once a second. Once it returns true, call `stop` to get the file or the
    /// error.
    pub fn has_ended(&mut self) -> bool {
        while let Ok(event) = self.events.try_recv() {
            self.note(event);
        }
        if self.interrupted.is_none() {
            self.interrupted = check_space(&self.path).err();
        }
        self.check_frames();
        self.end.is_some() || self.interrupted.is_some()
    }

    /// Finds a capture that is stuck without an error. Silence alone proves nothing, because a
    /// still screen sends no frames, so this asks for one.
    fn check_frames(&mut self) {
        if self.refresh.is_none() || self.interrupted.is_some() {
            return;
        }
        if self.since_last_frame() < STILL {
            self.asked = None;
        } else if let Some(asked) = self.asked {
            if now() - asked > STUCK {
                let stuck = "macOS stopped sending pictures of the screen";
                self.interrupted = Some(Error::Recording(stuck.into()));
            }
        } else {
            self.request_frame();
            self.asked = Some(now());
        }
    }

    fn since_last_frame(&self) -> f64 {
        now() - f64::from_bits(self.progress.last_frame.load(Ordering::Relaxed))
    }

    /// Makes macOS send a frame even if the screen is still.
    fn request_frame(&mut self) -> bool {
        let Some(filters) = &self.refresh else {
            return false;
        };
        self.refreshes += 1;
        let filter = &filters[self.refreshes % 2];
        self.stream.update_content_filter(filter).is_ok()
    }

    fn note(&mut self, event: Event) {
        match event {
            Event::Started => {}
            Event::Ended(end) => self.end = Some(end),
            Event::Interrupted(error) => self.interrupted = Some(error),
        }
    }

    /// Stops recording and waits until the file is complete.
    pub fn stop(mut self) -> Result<Finished, Error> {
        if self.has_ended() {
            let ended = Error::Recording("macOS ended the recording".into());
            self.interrupted.get_or_insert(ended);
        } else {
            self.extend_to_now();
        }
        if let Err(error) = self.stream.stop_capture() {
            self.interrupted.get_or_insert(error.into());
        }
        while self.end.is_none() {
            let Ok(event) = self.events.recv_timeout(FILE_TIMEOUT) else {
                let unfinished = Error::Recording("macOS did not finish the file".into());
                return Err(self.interrupted.unwrap_or(unfinished));
            };
            self.note(event);
        }
        let cursor = self.cursor.stop();
        self.end.unwrap_or(Ok(()))?;
        Ok(Finished {
            video: self.path,
            cursor,
            ended_early: self.interrupted,
        })
    }

    /// The video ends at its last frame, and a still screen sends no frames. Asks for one more
    /// frame, so the video keeps a still ending.
    fn extend_to_now(&mut self) {
        let frames = self.frames();
        if self.since_last_frame() < 0.05 || !self.request_frame() {
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while self.frames() == frames && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
