//! The recording controller. It runs on its own thread and owns the recording, so a busy or closed
//! window cannot disturb it. The UI sends commands and gets events back.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use capture::{Error, RecordSettings, Recording, Source};

use crate::awake::Awake;
use crate::files;

/// What to record, by the ID macOS gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Display(u32),
    Window(u32),
}

pub enum Command {
    Start(Target, RecordSettings),
    Pause,
    Resume,
    Stop,
    /// Saves a recording in progress, then answers with `Event::Finished`.
    Quit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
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
    /// The file is complete. The text says why, if the recording ended by itself.
    Saved(PathBuf, Option<String>),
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
    recording: Option<(Recording, Awake)>,
    seconds: u64,
}

impl<F: Fn(Event)> Controller<F> {
    fn new(send: F) -> Self {
        Self {
            send,
            recording: None,
            seconds: 0,
        }
    }

    fn run(mut self, commands: &Receiver<Command>) {
        loop {
            // Sleeps until a command comes when idle, and until the next full second otherwise.
            let command = match &self.recording {
                None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some((recording, _)) => {
                    let part = recording.elapsed().subsec_millis();
                    commands.recv_timeout(Duration::from_millis(1005 - u64::from(part)))
                }
            };
            match command {
                Ok(Command::Start(target, settings)) => self.start(target, settings),
                Ok(Command::Pause) => self.set_paused(true),
                Ok(Command::Resume) => self.set_paused(false),
                Ok(Command::Stop) => self.stop(),
                Ok(Command::Quit) => {
                    self.stop();
                    (self.send)(Event::Finished);
                }
                Err(RecvTimeoutError::Timeout) => self.check(),
                Err(RecvTimeoutError::Disconnected) => return self.stop(),
            }
        }
    }

    fn start(&mut self, target: Target, settings: RecordSettings) {
        if self.recording.is_some() {
            return;
        }
        (self.send)(Event::State(State::Starting));
        match open(target, settings) {
            Ok(recording) => {
                self.recording = Some((recording, Awake::new()));
                self.seconds = 0;
                (self.send)(Event::Elapsed(0));
                (self.send)(Event::State(State::Recording));
            }
            Err(message) => {
                (self.send)(Event::State(State::Idle));
                (self.send)(Event::Failed(message));
            }
        }
    }

    fn set_paused(&self, paused: bool) {
        let Some((recording, _)) = &self.recording else {
            return;
        };
        let state = if paused {
            recording.pause();
            State::Paused
        } else {
            recording.resume();
            State::Recording
        };
        (self.send)(Event::State(state));
    }

    fn check(&mut self) {
        let Some((recording, _)) = &self.recording else {
            return;
        };
        if recording.has_ended() {
            return self.stop();
        }
        let seconds = recording.elapsed().as_secs();
        if seconds != self.seconds {
            self.seconds = seconds;
            (self.send)(Event::Elapsed(seconds));
        }
    }

    fn stop(&mut self) {
        let Some((recording, awake)) = self.recording.take() else {
            return;
        };
        (self.send)(Event::State(State::Saving));
        let result = recording.stop();
        drop(awake);
        (self.send)(Event::State(State::Idle));
        (self.send)(match result {
            Ok(finished) => {
                let reason = finished.ended_early.as_ref().map(explain);
                Event::Saved(finished.video, reason)
            }
            Err(error) => Event::Failed(explain(&error)),
        });
    }
}

/// Finds the target again, because it may be gone since the user chose it.
fn open(target: Target, settings: RecordSettings) -> Result<Recording, String> {
    let path = files::new_recording().map_err(|e| format!("Could not use the folder: {e}."))?;
    let recording = match target {
        Target::Display(id) => {
            let displays = capture::displays().map_err(|e| explain(&e))?;
            let display = displays.iter().find(|d| d.id == id);
            let display = display.ok_or("That display is no longer connected.")?;
            Recording::start(Source::Display(display), settings, &path)
        }
        Target::Window(id) => {
            let windows = capture::windows().map_err(|e| explain(&e))?;
            let window = windows.iter().find(|w| w.id == id);
            let window = window.ok_or("That window is no longer open.")?;
            Recording::start(Source::Window(window), settings, &path)
        }
    };
    recording.map_err(|e| explain(&e))
}

/// An error as a sentence for the user.
fn explain(error: &Error) -> String {
    let text = match error {
        Error::Capture(error) => format!("macOS could not capture the screen: {error}"),
        Error::Recording(reason) => reason.clone(),
        Error::File(error) => error.to_string(),
    };
    let mut letters = text.trim_end_matches('.').chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    format!("{}{}.", first.unwrap_or_default(), letters.as_str())
}
