//! Recording to a file. A supervisor thread keeps the capture alive and finishes the file.

use std::ffi::CString;
use std::io;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use screencapturekit::error::{SCError, SCStreamErrorCode};
use screencapturekit::prelude::{SCContentFilter, SCShareableContent, SCStream};

use crate::camera::Camera;
use crate::cursor::CursorLog;
use crate::timeline::{Timeline, now};
use crate::writer::{SoundSource, Sources, Writer};
use crate::{Error, Frame, FrameExt, FrameStatus, Microphone, Plan, Rect, Settings, Source};
use media::Codec;

/// How often the supervisor looks after the recording.
const TICK: Duration = Duration::from_millis(250);
/// How long a new stream may take to send its first frame.
const FIRST_FRAME: Duration = Duration::from_secs(5);
/// Tries to replace a capture that ended or got stuck.
const RESTARTS: u32 = 3;
/// Without new frames for this long, we ask for one, and then restart the capture.
const STILL: i64 = 2_000_000_000;
const STUCK: i64 = 1_500_000_000;
/// A window cannot be asked for a frame, and rarely goes this long without one.
const STILL_WINDOW: i64 = 5_000_000_000;
/// A working microphone always sends sound, even if it is silent.
const SILENT_MICROPHONE: i64 = 3_000_000_000;
/// A file that runs out of space cannot be finished and does not play. So we stop while this many
/// bytes are left.
const MIN_FREE_SPACE: u64 = 200_000_000;

#[derive(Clone, Debug)]
pub struct RecordSettings {
    pub capture: Settings,
    pub codec: Codec,
    pub system_audio: bool,
    /// With system audio as well, both are mixed into the video, and each also gets its own file.
    pub microphone: Option<Microphone>,
    /// Writes the facecam to `NAME.camera.mov`.
    pub camera: Option<Camera>,
    /// Whether the pointer is part of the picture. The cursor log is written either way, so that
    /// the editor can draw the pointer itself.
    pub show_cursor: bool,
    /// Leaves out this app's own windows when recording a display.
    pub hide_app: bool,
}

impl Default for RecordSettings {
    fn default() -> Self {
        Self {
            capture: Settings {
                // For a smooth 60. Asked for exactly 60, macOS skips frames on 120 Hz displays.
                fps: 90,
                // The most macOS allows. The encoder holds frames for a while.
                queue_depth: 8,
                size: None,
            },
            codec: Codec::default(),
            system_audio: false,
            microphone: None,
            camera: None,
            show_cursor: false,
            hide_app: false,
        }
    }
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

/// What the capture callbacks, the supervisor and the cursor log share.
pub(crate) struct Shared {
    pub timeline: Arc<Timeline>,
    /// Where the captured content is on the screen, in points.
    pub area: Mutex<Option<Rect>>,
    writer: Mutex<Writer>,
    /// The number of the current stream. Callbacks of replaced streams are ignored.
    stream: AtomicU64,
    /// New frames macOS delivered, and when the last one came.
    delivered: AtomicU64,
    last_frame: AtomicI64,
    /// When the microphone last sent sound, and whether we gave up on it.
    last_microphone: AtomicI64,
    microphone_lost: AtomicBool,
    /// How many places the user has marked for a zoom.
    pub marks: AtomicU32,
    /// Why macOS ended the current stream.
    stream_error: Mutex<Option<SCError>>,
    stop: AtomicBool,
}

impl Shared {
    fn is_current(&self, stream: u64) -> bool {
        self.stream.load(Ordering::Acquire) == stream
    }

    fn add_frame(&self, stream: u64, frame: &Frame) {
        if !self.is_current(stream) || frame.frame_status() != Some(FrameStatus::Complete) {
            return;
        }
        let Some(shown) = timestamp(frame) else {
            return;
        };
        *self.area.lock().unwrap() = frame.screen_rect();
        self.writer.lock().unwrap().add_frame(frame, shown);
        self.last_frame.store(now(), Ordering::Release);
        self.delivered.fetch_add(1, Ordering::Release);
    }

    fn add_sound(&self, stream: u64, source: SoundSource, sound: &Frame) {
        if !self.is_current(stream) {
            return;
        }
        if let SoundSource::Microphone = source {
            self.last_microphone.store(now(), Ordering::Release);
        }
        if let Some(start) = timestamp(sound) {
            self.writer.lock().unwrap().add_sound(source, sound, start);
        }
    }

    fn quiet_for(&self) -> i64 {
        now() - self.last_frame.load(Ordering::Acquire)
    }

    fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

/// When a frame was shown or a piece of sound started, in nanoseconds of system time.
fn timestamp(sample: &Frame) -> Option<i64> {
    let time = sample.presentation_timestamp();
    let timescale = i128::from(time.timescale);
    (timescale > 0).then(|| (i128::from(time.value) * 1_000_000_000 / timescale) as i64)
}

/// A recording in progress. Dropping it finishes the file in the background.
pub struct Recording {
    shared: Arc<Shared>,
    supervisor: Option<JoinHandle<Result<Finished, Error>>>,
}

/// A finished recording.
#[derive(Debug)]
pub struct Finished {
    pub video: PathBuf,
    pub length: Duration,
    /// The cursor log next to the video. It can fail without harming the video.
    pub cursor: io::Result<PathBuf>,
    /// The sound of each source on its own, if there is more than one: `NAME.system.m4a` and
    /// `NAME.mic.m4a`.
    pub sound: Vec<PathBuf>,
    /// The facecam, if there is one and it sent a picture.
    pub camera: Option<PathBuf>,
    /// The microphone was disconnected during the recording. The sound before that is there.
    pub microphone_lost: bool,
    /// Why the recording ended before `stop`, if it did. The video is complete up to that point.
    pub ended_early: Option<Error>,
    /// How often the capture was replaced during the recording.
    pub restarts: u32,
    /// Frames in the video, and frames lost because the encoder was too busy.
    pub frames: u64,
    pub skipped: u64,
}

impl Recording {
    /// Records `source` to `path` and returns once the first frame is in the file.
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
        let plan = Plan::new(
            source,
            settings.capture,
            settings.system_audio,
            settings.microphone,
            settings.show_cursor,
            settings.hide_app,
        )?;
        let timeline = Arc::new(Timeline::default());
        let writer = Writer::create(
            path,
            plan.size,
            settings.codec,
            Sources {
                system: plan.system_audio,
                microphone: plan.microphone.is_some(),
            },
            timeline.clone(),
        )
        .map_err(Error::Recording)?;
        let shared = Arc::new(Shared {
            timeline,
            area: Mutex::default(),
            writer: Mutex::new(writer),
            stream: AtomicU64::new(0),
            delivered: AtomicU64::new(0),
            last_frame: AtomicI64::new(now()),
            last_microphone: AtomicI64::new(now()),
            microphone_lost: AtomicBool::new(false),
            marks: AtomicU32::new(0),
            stream_error: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let camera = settings.camera;
        if let Some(camera) = &camera {
            camera.record(path, shared.timeline.clone());
        }
        let cursor_path = path.with_extension("cursor.jsonl");
        let started = CursorLog::start(cursor_path.clone(), shared.clone(), settings.show_cursor)
            .map_err(Error::File)
            .and_then(|cursor| {
                let mut supervisor = Supervisor {
                    shared: shared.clone(),
                    other_filter: source.other_filter(settings.hide_app)?,
                    plan,
                    stream: None,
                    window: match source {
                        Source::Display(_) | Source::Area(..) => None,
                        Source::Window(window) => Some(window.id),
                    },
                    path: path.to_owned(),
                    cursor,
                    camera: camera.clone(),
                    asked: None,
                    space_checked: Instant::now(),
                    restarts: 0,
                    microphone_retried: false,
                };
                supervisor.open_stream()?;
                Ok(supervisor)
            });
        match started {
            Ok(supervisor) => Ok(Self {
                shared,
                supervisor: Some(thread::spawn(|| supervisor.run())),
            }),
            Err(error) => {
                // Nothing was recorded, so leave nothing behind.
                if let Some(camera) = camera {
                    camera.discard();
                }
                shared.writer.lock().unwrap().remove(path);
                let _ = std::fs::remove_file(cursor_path);
                Err(error)
            }
        }
    }

    /// Leaves out everything until `resume`: picture, sound and cursor.
    pub fn pause(&self) {
        self.shared.timeline.pause();
    }

    pub fn resume(&self) {
        self.shared.timeline.resume();
    }

    /// Remembers this moment and the place of the pointer, for a zoom.
    pub fn mark_zoom(&self) {
        self.shared.marks.fetch_add(1, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.shared.timeline.is_paused()
    }

    /// Length of the video so far, without pauses.
    pub fn elapsed(&self) -> Duration {
        Duration::from_nanos(self.shared.timeline.length().max(0) as u64)
    }

    /// Whether the microphone was disconnected. The recording continues without it.
    pub fn has_lost_microphone(&self) -> bool {
        self.shared.microphone_lost.load(Ordering::Acquire)
    }

    /// Whether the recording ended by itself. Its file is complete by then. Call `stop` to get it.
    pub fn has_ended(&self) -> bool {
        self.supervisor.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Stops recording and waits until the file is complete.
    pub fn stop(mut self) -> Result<Finished, Error> {
        self.request_stop();
        self.supervisor
            .take()
            .map(JoinHandle::join)
            .and_then(Result::ok)
            .unwrap_or_else(|| Err(Error::Recording("the recorder crashed".into())))
    }

    fn request_stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(supervisor) = &self.supervisor {
            supervisor.thread().unpark();
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.request_stop();
    }
}

struct Supervisor {
    shared: Arc<Shared>,
    plan: Plan,
    stream: Option<SCStream>,
    /// Set for a moment to make macOS send a frame. Shows the same picture as the plan's.
    other_filter: Option<SCContentFilter>,
    /// The window being recorded, if it is not a display.
    window: Option<u32>,
    path: PathBuf,
    cursor: CursorLog,
    camera: Option<Camera>,
    /// When we asked for a frame that has not come yet.
    asked: Option<i64>,
    space_checked: Instant,
    restarts: u32,
    microphone_retried: bool,
}

impl Supervisor {
    fn run(mut self) -> Result<Finished, Error> {
        let mut ended_early = None;
        while !self.shared.should_stop() && ended_early.is_none() {
            thread::park_timeout(TICK);
            ended_early = self.look_after().err();
        }
        self.finish(ended_early)
    }

    /// Fails when the recording has to end.
    fn look_after(&mut self) -> Result<(), Error> {
        {
            let mut writer = self.shared.writer.lock().unwrap();
            writer.repeat_if_still();
            if let Some(reason) = writer.failure() {
                return Err(Error::Recording(reason));
            }
        }
        if let Some(camera) = &self.camera {
            camera.look_after();
        }
        if self.space_checked.elapsed() > Duration::from_secs(1) {
            check_space(&self.path)?;
            self.space_checked = Instant::now();
        }
        let error = self.shared.stream_error.lock().unwrap().take();
        if let Some(error) = error {
            let code = error.stream_error_code();
            let by_user = matches!(
                code,
                Some(SCStreamErrorCode::UserStopped | SCStreamErrorCode::UserDeclined)
            );
            return if by_user {
                Err(error.into())
            } else {
                self.restart(error.into())
            };
        }
        if self.is_stuck()? {
            let stuck = "macOS stopped sending pictures of the screen";
            return self.restart(Error::Recording(stuck.into()));
        }
        self.check_microphone()
    }

    /// Continues without a microphone that was disconnected. One that is connected but sends
    /// nothing gets another chance first.
    fn check_microphone(&mut self) -> Result<(), Error> {
        let quiet = now() - self.shared.last_microphone.load(Ordering::Acquire);
        let Some(microphone) = &self.plan.microphone else {
            return Ok(());
        };
        if quiet < SILENT_MICROPHONE {
            return Ok(());
        }
        if microphone.exists() && !self.microphone_retried {
            self.microphone_retried = true;
            let silent = "the microphone stopped sending sound";
            return self.restart(Error::Recording(silent.into()));
        }
        self.lose_microphone();
        Ok(())
    }

    fn lose_microphone(&mut self) {
        self.plan.drop_microphone();
        self.shared.microphone_lost.store(true, Ordering::Release);
    }

    /// Finds a capture that ended or got stuck without an error. Silence alone proves nothing,
    /// because a still screen sends no frames.
    fn is_stuck(&mut self) -> Result<bool, Error> {
        let quiet = self.shared.quiet_for();
        if let Some(window) = self.window {
            if quiet < STILL_WINDOW {
                return Ok(false);
            }
            // A hidden window sends no frames. Look again after the same time.
            let is_visible = is_window_visible(window)?;
            self.shared.last_frame.store(now(), Ordering::Release);
            return Ok(is_visible);
        }
        if quiet < STILL {
            self.asked = None;
        } else if let Some(asked) = self.asked {
            return Ok(now() - asked > STUCK);
        } else if let (Some(stream), Some(other)) = (&self.stream, &self.other_filter) {
            // If this fails, no frame comes, and the capture is restarted.
            let _ = stream.update_content_filter(other);
            let _ = stream.update_content_filter(&self.plan.filter);
            self.asked = Some(now());
        }
        Ok(false)
    }

    /// Replaces the stream and continues the same file.
    fn restart(&mut self, mut reason: Error) -> Result<(), Error> {
        for attempt in 0..RESTARTS {
            thread::park_timeout(Duration::from_millis(500) * attempt);
            if self.shared.should_stop() {
                return Ok(());
            }
            if let Some(window) = self.window {
                is_window_visible(window)?;
            }
            match self.open_stream() {
                Ok(()) => {
                    self.restarts += 1;
                    return Ok(());
                }
                Err(error) => reason = error,
            }
        }
        Err(reason)
    }

    /// Starts a new stream in place of the current one and waits for its first frame.
    fn open_stream(&mut self) -> Result<(), Error> {
        let number = self.shared.stream.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(old) = self.stream.take() {
            // It has usually ended already, which is not an error here.
            let _ = old.stop_capture();
        }
        // macOS refuses a stream with a microphone that is not there.
        if self.plan.microphone.as_ref().is_some_and(|m| !m.exists()) {
            self.lose_microphone();
        }
        self.shared.last_microphone.store(now(), Ordering::Release);
        self.shared.stream_error.lock().unwrap().take();
        self.asked = None;
        let delivered = self.shared.delivered.load(Ordering::Acquire);

        let (frames, system, microphone, errors) = (
            self.shared.clone(),
            self.shared.clone(),
            self.shared.clone(),
            self.shared.clone(),
        );
        let stream = self.plan.open(
            move |frame| frames.add_frame(number, &frame),
            move |sound| system.add_sound(number, SoundSource::System, &sound),
            move |sound| microphone.add_sound(number, SoundSource::Microphone, &sound),
            move |error| {
                if errors.is_current(number) {
                    *errors.stream_error.lock().unwrap() = Some(error);
                }
            },
        )?;
        stream.start_capture()?;
        self.stream = Some(stream);

        let start = Instant::now();
        while start.elapsed() < FIRST_FRAME && !self.shared.should_stop() {
            if self.shared.delivered.load(Ordering::Acquire) > delivered {
                return Ok(());
            }
            if let Some(error) = self.shared.stream_error.lock().unwrap().take() {
                return Err(error.into());
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err(Error::Recording("macOS sent no pictures".into()))
    }

    fn finish(mut self, ended_early: Option<Error>) -> Result<Finished, Error> {
        // The length stands still from here on.
        self.shared.timeline.pause();
        let end = self.shared.timeline.length();
        // From here on, late frames and sound are ignored.
        self.shared.stream.fetch_add(1, Ordering::AcqRel);
        if let Some(stream) = self.stream.take() {
            let _ = stream.stop_capture();
        }
        let camera = self.camera.and_then(|camera| camera.finish(end));
        let cursor = self.cursor.stop();
        let mut writer = self.shared.writer.lock().unwrap();
        let sound = writer.finish(end).map_err(Error::Recording)?;
        Ok(Finished {
            video: self.path,
            length: Duration::from_nanos(end.max(0) as u64),
            cursor,
            sound,
            camera,
            microphone_lost: self.shared.microphone_lost.load(Ordering::Acquire),
            ended_early,
            restarts: self.restarts,
            frames: writer.frames,
            skipped: writer.skipped,
        })
    }
}

/// Whether the window is on screen now. Fails if it was closed.
fn is_window_visible(id: u32) -> Result<bool, Error> {
    let windows = SCShareableContent::get()?.windows();
    let window = windows.iter().find(|w| w.window_id() == id);
    window
        .map(|w| w.is_on_screen())
        .ok_or_else(|| Error::Recording("the window was closed".into()))
}
