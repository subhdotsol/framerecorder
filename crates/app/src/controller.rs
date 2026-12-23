//! The recording controller. It runs on its own thread and owns the recording, so a busy or closed
//! window cannot disturb it. The UI sends commands and gets events back.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use capture::{Error, RecordSettings, Recording, Rect, Source};
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};

use crate::area::Area;
use crate::awake::Awake;
use crate::lang::{fill, t};
use crate::library::{self, Recovered, Running};

/// How long an app may take to show its window again.
const APPEARING: Duration = Duration::from_secs(2);

/// What to record, by the ID macOS gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Display(u32),
    Window(u32),
    Area(Area),
}

/// Everything needed to start a recording.
pub struct Request {
    pub target: Target,
    /// The name of the target, for the user.
    pub name: String,
    pub settings: RecordSettings,
    /// Seconds to wait first.
    pub countdown: u64,
}

pub enum Command {
    Start(Request),
    Pause,
    Resume,
    /// Remembers this moment for a zoom.
    MarkZoom,
    /// Saves the recording, or cancels the countdown.
    Stop,
    /// Moves the recording to the Trash.
    Discard,
    /// Saves recordings that were interrupted by a crash.
    Recover,
    /// Saves a recording in progress, then answers with `Event::Finished`.
    Quit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    /// Seconds until the recording starts.
    Countdown(u64),
    Starting,
    Recording,
    Paused,
    Saving,
}

#[derive(Debug)]
pub enum Event {
    State(State),
    /// Length of the recording in seconds. Sent when it changes.
    Elapsed(u64),
    /// The file is complete. The text says what went wrong, if anything did.
    Saved(PathBuf, Option<String>),
    /// The recording was moved to the Trash.
    Discarded,
    /// Something went wrong, but the recording continues.
    Warning(String),
    Failed(String),
    /// The answer to `Command::Quit`.
    Finished,
}

pub fn spawn(send: impl Fn(Event) + Send + 'static) -> Sender<Command> {
    let (commands, receiver) = channel();
    thread::spawn(move || Controller::new(send).run(&receiver));
    commands
}

struct Controller<F> {
    send: F,
    countdown: Option<(Instant, Request)>,
    recording: Option<Active>,
}

struct Active {
    recording: Recording,
    video: PathBuf,
    running: Running,
    seconds: u64,
    has_microphone: bool,
    has_camera: bool,
    _awake: Awake,
}

impl<F: Fn(Event)> Controller<F> {
    fn new(send: F) -> Self {
        Self {
            send,
            countdown: None,
            recording: None,
        }
    }

    fn run(mut self, commands: &Receiver<Command>) {
        loop {
            // Sleeps until a command comes when idle, and until the next full second otherwise.
            let wait = if let Some((start, _)) = &self.countdown {
                let left = start.saturating_duration_since(Instant::now());
                Some(left.subsec_nanos()).map(|part| Duration::from_nanos(part.into()))
            } else {
                self.recording.as_ref().map(|active| {
                    let part = active.recording.elapsed().subsec_millis();
                    Duration::from_millis(1005 - u64::from(part))
                })
            };
            let command = match wait {
                None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(wait) => commands.recv_timeout(wait),
            };
            match command {
                Ok(Command::Start(request)) => self.request(request),
                Ok(Command::Pause) => self.set_paused(true),
                Ok(Command::Resume) => self.set_paused(false),
                Ok(Command::MarkZoom) => self.mark_zoom(),
                Ok(Command::Stop) => self.stop(),
                Ok(Command::Discard) => self.discard(),
                Ok(Command::Recover) => self.recover(),
                Ok(Command::Quit) => {
                    self.stop();
                    (self.send)(Event::Finished);
                }
                Err(RecvTimeoutError::Timeout) => self.check(),
                Err(RecvTimeoutError::Disconnected) => return self.stop(),
            }
        }
    }

    fn request(&mut self, request: Request) {
        if self.recording.is_some() || self.countdown.is_some() {
            return;
        }
        if let Target::Window(id) = request.target {
            (self.send)(Event::State(State::Starting));
            bring_forward(id);
        }
        if request.countdown == 0 {
            return self.start(request);
        }
        (self.send)(Event::State(State::Countdown(request.countdown)));
        let start = Instant::now() + Duration::from_secs(request.countdown);
        self.countdown = Some((start, request));
    }

    fn start(&mut self, request: Request) {
        (self.send)(Event::State(State::Starting));
        match open(request) {
            Ok(active) => {
                self.recording = Some(active);
                (self.send)(Event::Elapsed(0));
                (self.send)(Event::State(State::Recording));
                // A microphone that is not connected is known right away.
                self.check_microphone();
            }
            Err(message) => {
                (self.send)(Event::State(State::Idle));
                (self.send)(Event::Failed(message));
            }
        }
    }

    fn set_paused(&self, paused: bool) {
        let Some(active) = &self.recording else {
            return;
        };
        let state = if paused {
            active.recording.pause();
            State::Paused
        } else {
            active.recording.resume();
            State::Recording
        };
        (self.send)(Event::State(state));
    }

    fn mark_zoom(&self) {
        if let Some(active) = &self.recording {
            active.recording.mark_zoom();
        }
    }

    /// Runs once a second.
    fn check(&mut self) {
        if let Some((start, _)) = &self.countdown {
            let left = start.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                let seconds = left.as_secs_f64().ceil() as u64;
                (self.send)(Event::State(State::Countdown(seconds)));
            } else if let Some((_, request)) = self.countdown.take() {
                self.start(request);
            }
            return;
        }
        let Some(active) = &mut self.recording else {
            return;
        };
        if active.recording.has_ended() {
            return self.stop();
        }
        let seconds = active.recording.elapsed().as_secs();
        if seconds != active.seconds {
            active.seconds = seconds;
            (self.send)(Event::Elapsed(seconds));
        }
        self.check_microphone();
    }

    fn check_microphone(&mut self) {
        if let Some(active) = &mut self.recording
            && active.has_microphone
            && active.recording.has_lost_microphone()
        {
            active.has_microphone = false;
            let message = t("The microphone is not connected. The recording continues without it.");
            (self.send)(Event::Warning(message.into()));
        }
    }

    fn stop(&mut self) {
        if self.countdown.take().is_some() {
            (self.send)(Event::State(State::Idle));
        }
        if let Some(active) = self.recording.take() {
            (self.send)(Event::State(State::Saving));
            let result = active.save();
            (self.send)(Event::State(State::Idle));
            (self.send)(result);
        }
    }

    fn discard(&mut self) {
        let Some(active) = self.recording.take() else {
            return self.stop();
        };
        (self.send)(Event::State(State::Saving));
        // Finished first, so that it can be played if the user takes it out of the Trash.
        let video = active.video.clone();
        let result = match active.save() {
            Event::Saved(..) => match library::trash(&video) {
                Ok(()) => Event::Discarded,
                Err(error) => Event::Failed(sentence(&fill(
                    t("could not move the recording to the Trash: {}"),
                    &[&error.to_string()],
                ))),
            },
            // There is nothing left to move.
            _ => Event::Discarded,
        };
        (self.send)(Event::State(State::Idle));
        (self.send)(result);
    }

    fn recover(&self) {
        for recovered in library::recover_all() {
            (self.send)(match recovered {
                Recovered::Saved(video) => {
                    let reason = t("The app was closed during this recording.");
                    Event::Saved(video, Some(ended_early(reason)))
                }
                Recovered::Lost => {
                    let message = t(
                        "The app was closed right after a recording started. Nothing of it could \
                         be saved.",
                    );
                    Event::Failed(message.into())
                }
            });
        }
    }
}

impl Active {
    fn save(self) -> Event {
        match self.recording.stop() {
            Ok(finished) => {
                let problem = match &finished.ended_early {
                    Some(reason) => Some(ended_early(&explain(reason))),
                    None if self.has_camera && finished.camera.is_none() => {
                        Some(t("The camera sent no pictures.").into())
                    }
                    None => None,
                };
                // Without its details, the recording is still in the list.
                let _ = self.running.finish(finished.length);
                Event::Saved(finished.video, problem)
            }
            Err(error) => {
                drop(self.running);
                match library::recover(&self.video) {
                    Recovered::Saved(video) => {
                        Event::Saved(video, Some(ended_early(&explain(&error))))
                    }
                    Recovered::Lost => Event::Failed(explain(&error)),
                }
            }
        }
    }
}

/// Shows a window that is minimized or on another desktop, so that the user can work in it while it
/// is recorded. Recording it works without this as well, unless it is minimized.
fn bring_forward(id: u32) {
    let find = || capture::window(id).ok().flatten();
    let Some(window) = find().filter(|window| !window.is_on_screen) else {
        return;
    };
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(
        window.process_id.cast_signed(),
    );
    let Some(app) = app.and_then(|app| app.bundleURL()) else {
        return;
    };
    // Unlike activating it, this also takes a window out of the Dock.
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &app,
        &NSWorkspaceOpenConfiguration::configuration(),
        None,
    );
    // The video gets the size of the window, so it must no longer grow out of the Dock.
    let start = Instant::now();
    let mut size = None;
    while start.elapsed() < APPEARING {
        thread::sleep(Duration::from_millis(200));
        let shown = find().filter(|window| window.is_on_screen);
        let new = shown.map(|window| window.size());
        if new.is_some() && new == size {
            return;
        }
        size = new;
    }
}

/// Finds the target again, because it may be gone since the user chose it.
fn open(request: Request) -> Result<Active, String> {
    let settings = request.settings;
    let has_microphone = settings.microphone.is_some();
    let has_camera = settings.camera.is_some();
    let video = library::new_path().map_err(|e| sentence(&e.to_string()))?;
    let recording = match request.target {
        Target::Display(id) | Target::Area(Area { display: id, .. }) => {
            let displays = capture::displays().map_err(|e| explain(&e))?;
            let display = displays.iter().find(|d| d.id == id);
            let display = display.ok_or_else(|| t("That display is no longer connected."))?;
            let source = if let Target::Area(area) = request.target {
                let [x, y, width, height] =
                    [area.x, area.y, area.width, area.height].map(f64::from);
                Source::Area(display, Rect::new(x, y, width, height))
            } else {
                Source::Display(display)
            };
            Recording::start(source, settings, &video)
        }
        Target::Window(id) => {
            let window = capture::window(id).map_err(|e| explain(&e))?;
            let window = window.ok_or_else(|| t("That window is no longer open."))?;
            Recording::start(Source::Window(&window), settings, &video)
        }
    };
    let recording = recording.map_err(|e| explain(&e))?;
    let running = Running::start(&video, &request.name).map_err(|e| sentence(&e.to_string()))?;
    Ok(Active {
        recording,
        video,
        running,
        seconds: 0,
        has_microphone,
        has_camera,
        _awake: Awake::new(),
    })
}

fn ended_early(reason: &str) -> String {
    fill(t("The recording ended early. {}"), &[reason])
}

/// An error as a sentence for the user.
fn explain(error: &Error) -> String {
    let text = match error {
        Error::Capture(error) => fill(
            t("macOS could not capture the screen: {}"),
            &[&error.to_string()],
        ),
        Error::Recording(reason) => reason.clone(),
        Error::File(error) => error.to_string(),
    };
    sentence(&text)
}

/// `text` with a capital letter and one full stop.
pub fn sentence(text: &str) -> String {
    let mut letters = text.trim_end_matches(['.', '。']).chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    let text = first.unwrap_or_default() + letters.as_str();
    // Some languages have another full stop.
    fill(t("{}."), &[&text])
}
