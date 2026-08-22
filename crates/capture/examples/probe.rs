//! Captures a display without saving anything, to check frame timing and memory.
//!
//! cargo run --release -p capture --example probe -- list
//! cargo run --release -p capture --example probe -- run [SECONDS] [DISPLAY_ID] [FPS] [QUEUE]
//! cargo run --release -p capture --example probe -- cycles [COUNT] [DISPLAY_ID] [FPS] [QUEUE]

use std::error::Error;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use capture::{Capture, Display, FrameExt, FrameStatus, Settings, Source};

const USAGE: &str = "usage: probe list | run|cycles [SECONDS|COUNT] [DISPLAY_ID] [FPS] [QUEUE]";

/// What we keep from a frame after releasing it.
struct Timing {
    status: Option<FrameStatus>,
    /// Seconds on the system clock when the frame was shown, if it has a timestamp.
    shown: Option<f64>,
    received: f64,
}

enum Event {
    Frame(Timing),
    Stopped(capture::Error),
}

/// The clock ScreenCaptureKit uses for its timestamps, in seconds.
fn now() -> f64 {
    const CLOCK_UPTIME_RAW: u32 = 8;
    unsafe extern "C" {
        safe fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    clock_gettime_nsec_np(CLOCK_UPTIME_RAW) as f64 / 1e9
}

struct Report {
    interval: f64,
    first_shown: Option<f64>,
    last_shown: Option<f64>,
    idle_since_last: u32,
    complete: u32,
    idle: u32,
    other: u32,
    /// Gaps with idle notices in between: the screen did not change.
    unchanged_gaps: u32,
    /// Gaps without an explanation, and the frames that would have filled them.
    unexplained_gaps: u32,
    missing: u32,
    late: u32,
    worst_delay: f64,
}

impl Report {
    fn new(fps: u32) -> Self {
        Self {
            interval: 1.0 / f64::from(fps),
            first_shown: None,
            last_shown: None,
            idle_since_last: 0,
            complete: 0,
            idle: 0,
            other: 0,
            unchanged_gaps: 0,
            unexplained_gaps: 0,
            missing: 0,
            late: 0,
            worst_delay: 0.0,
        }
    }

    fn add(&mut self, timing: Timing) {
        match timing.status {
            Some(FrameStatus::Complete) => self.complete += 1,
            Some(FrameStatus::Idle) => {
                self.idle += 1;
                self.idle_since_last += 1;
                return;
            }
            status => {
                self.other += 1;
                println!("  frame status {status:?}");
                return;
            }
        }
        let Some(shown) = timing.shown else {
            println!("  complete frame without a timestamp");
            return;
        };

        let elapsed = shown - *self.first_shown.get_or_insert(shown);

        let delay = timing.received - shown;
        self.worst_delay = self.worst_delay.max(delay);
        if delay > 2.0 * self.interval {
            self.late += 1;
        }

        if let Some(last) = self.last_shown {
            let gap = shown - last;
            // A 120 Hz display can place 60 fps frames 25 ms apart, which is still on time.
            if gap > 1.75 * self.interval {
                if self.idle_since_last > 0 {
                    self.unchanged_gaps += 1;
                } else {
                    let missing = (gap / self.interval).round() as u32 - 1;
                    self.unexplained_gaps += 1;
                    self.missing += missing;
                    println!(
                        "  gap of {:.1} ms at {shown:.3}, {elapsed:.3} s after the first frame: {missing} frames",
                        gap * 1e3
                    );
                }
            }
        }
        self.last_shown = Some(shown);
        self.idle_since_last = 0;
    }

    fn print(&self) {
        println!(
            "frames: {} complete, {} idle, {} other\n\
             gaps: {} with an unchanged screen, {} unexplained ({} frames)\n\
             late: {} frames, worst delay {:.1} ms",
            self.complete,
            self.idle,
            self.other,
            self.unchanged_gaps,
            self.unexplained_gaps,
            self.missing,
            self.late,
            self.worst_delay * 1e3,
        );
    }
}

fn run(
    display: &Display,
    settings: Settings,
    duration: Duration,
) -> Result<Report, Box<dyn Error>> {
    // Bounded, so a slow printout loses log entries instead of growing memory.
    let (sender, events) = sync_channel(256);
    let unlogged = Arc::new(AtomicU64::new(0));

    let errors = sender.clone();
    let overflow = unlogged.clone();
    let capture = Capture::start(
        Source::Display(display),
        settings,
        move |frame| {
            let received = now();
            let timing = Timing {
                status: frame.frame_status(),
                shown: frame.presentation_timestamp().as_seconds(),
                received,
            };
            drop(frame);
            if sender.try_send(Event::Frame(timing)).is_err() {
                overflow.fetch_add(1, Ordering::Relaxed);
            }
        },
        move |error| {
            let _ = errors.send(Event::Stopped(error));
        },
    )?;

    let mut report = Report::new(settings.fps);
    let start = Instant::now();
    let mut next_memory = Duration::from_secs(5);
    while let Some(left) = duration.checked_sub(start.elapsed()) {
        match events.recv_timeout(left.min(Duration::from_secs(1))) {
            Ok(Event::Frame(timing)) => report.add(timing),
            Ok(Event::Stopped(error)) => return Err(error.into()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("capture ended".into()),
        }
        if start.elapsed() >= next_memory {
            print_memory(&format!("{:>3} s", next_memory.as_secs()));
            next_memory += Duration::from_secs(if next_memory.as_secs() < 30 { 25 } else { 30 });
        }
    }
    capture.stop()?;
    match unlogged.load(Ordering::Relaxed) {
        0 => {}
        lost => println!("  {lost} frames were captured but not logged"),
    }
    Ok(report)
}

/// Prints this process's memory as counted by Apple's `footprint`.
fn print_memory(when: &str) {
    let output = Command::new("footprint")
        .arg(std::process::id().to_string())
        .output();
    let text = output.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let memory = text
        .as_deref()
        .ok()
        .and_then(|t| t.split_once("Footprint: "))
        .and_then(|(_, rest)| rest.split_once(" ("))
        .map_or("unknown", |(memory, _)| memory);
    println!("memory {when}: {memory}");
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map_or("list", String::as_str);
    let default = match command {
        "list" => 0,
        "run" => 10,
        "cycles" => 50,
        _ => return Err(USAGE.into()),
    };
    let number = |i: usize| args.get(i).map(|a| a.parse::<u32>()).transpose();
    let amount = number(1)?.unwrap_or(default);
    let id = number(2)?;
    let defaults = Settings::default();
    let settings = Settings {
        fps: number(3)?.unwrap_or(defaults.fps),
        queue_depth: number(4)?.unwrap_or(defaults.queue_depth),
        size: None,
    };

    if !capture::has_permission() && !capture::request_permission() {
        return Err(
            "Screen recording is not allowed. Turn it on for this terminal in \
                    System Settings > Privacy & Security > Screen & System Audio Recording, \
                    then run this again."
                .into(),
        );
    }

    let displays = capture::displays()?;
    for d in &displays {
        println!(
            "display {}: {}x{} pixels, {}x scale, {} Hz",
            d.id, d.width, d.height, d.scale, d.refresh_hz
        );
    }
    if command == "list" {
        return Ok(());
    }
    let display = match id {
        Some(id) => displays.iter().find(|d| d.id == id),
        None => displays.first(),
    }
    .ok_or("no such display")?;

    println!("\ncapturing display {}: {settings:?}", display.id);
    print_memory("before");
    if command == "run" {
        run(display, settings, Duration::from_secs(amount.into()))?.print();
    } else {
        for cycle in 1..=amount {
            let report = run(display, settings, Duration::from_millis(300))?;
            if report.complete == 0 {
                println!("cycle {cycle}: no frames");
            }
            if cycle % 10 == 0 {
                print_memory(&format!("after {cycle} cycles"));
            }
        }
    }
    // ScreenCaptureKit gives its buffers back shortly after stopping.
    std::thread::sleep(Duration::from_secs(2));
    print_memory("after stopping");
    Ok(())
}
