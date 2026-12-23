//! The cursor log: where the pointer was, what it looked like and when it was clicked.
//!
//! One JSON object per line. `t` is seconds in the video, positions are screen points with the
//! origin at the top left of the main display:
//!
//! - `{"version":1,"fixed":false}` comes first. `fixed` means that the video shows the pointer.
//! - `{"t":0,"area":[x,y,width,height]}` is what the video shows. It repeats when a window moves.
//! - `{"t":0.5,"x":10,"y":20}` is a move.
//! - `{"t":0.5,"down":"left"}` and `{"t":0.6,"up":"left"}` are clicks, at the last position.
//! - `{"t":0.5,"shape":"text"}` is a new pointer shape.
//! - `{"t":0.5,"zoom":true}` is a place that the user wants a zoom to, at the last position.
//!
//! Nothing is logged during a pause.

use std::ffi::c_void;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use screencapturekit::prelude::CGPoint;

use crate::record::Shared;
use crate::shape::Shapes;
use crate::timeline::now;

/// Twice per frame at 60 fps.
const TICK: Duration = Duration::from_millis(8);
/// Reading the shape costs far more than the position, so it is checked every 12th tick.
const SHAPE_TICKS: u32 = 12;

/// About once a second.
const FLUSH_TICKS: u32 = 120;

const SESSION_STATE: i32 = 0;
/// Name, "down" event and "up" event.
const BUTTONS: [(&str, u32, u32); 3] = [("left", 1, 2), ("right", 3, 4), ("other", 25, 26)];

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreate(source: *const c_void) -> *const c_void;
    fn CGEventGetLocation(event: *const c_void) -> CGPoint;
    fn CFRelease(object: *const c_void);
    safe fn CGEventSourceCounterForEventType(state: i32, event_type: u32) -> u32;
}

pub(crate) struct CursorLog {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<io::Result<PathBuf>>>,
}

impl CursorLog {
    /// Creates the file right away. The log itself begins with the first video frame.
    pub fn start(path: PathBuf, shared: Arc<Shared>, is_fixed: bool) -> io::Result<Self> {
        let file = File::create(&path)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread =
            thread::spawn(move || write_log(file, &shared, &stopped, is_fixed).map(|()| path));
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    pub fn stop(mut self) -> io::Result<PathBuf> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread
            .take()
            .map(JoinHandle::join)
            .and_then(Result::ok)
            .unwrap_or_else(|| Err(io::Error::other("the cursor log crashed")))
    }
}

impl Drop for CursorLog {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn write_log(file: File, shared: &Shared, stop: &AtomicBool, is_fixed: bool) -> io::Result<()> {
    let mut file = BufWriter::new(file);
    writeln!(file, r#"{{"version":1,"fixed":{is_fixed}}}"#)?;
    let shapes = Shapes::load();
    let mut presses = BUTTONS.map(|(_, down, _)| count(down));
    let mut releases = BUTTONS.map(|(_, _, up)| count(up));
    let (mut area, mut position, mut shape) = (None, None, None);
    let mut marked = 0;

    for tick in 0_u32.. {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // Before the counters are read, so that clicks during a pause are not logged after it.
        let Some(t) = shared.timeline.at(now()) else {
            presses = BUTTONS.map(|(_, down, _)| count(down));
            releases = BUTTONS.map(|(_, _, up)| count(up));
            thread::sleep(TICK);
            continue;
        };
        let t = t as f64 / 1e9;

        let new_area = *shared.area.lock().unwrap();
        if let Some(r) = new_area.filter(|_| new_area != area) {
            let (origin, size) = (r.origin, r.size);
            writeln!(
                file,
                r#"{{"t":{t:.4},"area":[{},{},{},{}]}}"#,
                origin.x, origin.y, size.width, size.height
            )?;
            area = new_area;
        }

        let new_position = pointer();
        if position != Some(new_position) {
            let CGPoint { x, y } = new_position;
            writeln!(file, r#"{{"t":{t:.4},"x":{x:.1},"y":{y:.1}}}"#)?;
            position = Some(new_position);
        }

        // Counters, unlike the button state, also catch a click shorter than one tick.
        for (i, (button, down, up)) in BUTTONS.into_iter().enumerate() {
            let (mut pressed, mut released) = (
                count(down).wrapping_sub(presses[i]),
                count(up).wrapping_sub(releases[i]),
            );
            presses[i] = presses[i].wrapping_add(pressed);
            releases[i] = releases[i].wrapping_add(released);
            while pressed + released > 0 {
                let kind = if pressed >= released {
                    pressed -= 1;
                    "down"
                } else {
                    released -= 1;
                    "up"
                };
                writeln!(file, r#"{{"t":{t:.4},"{kind}":"{button}"}}"#)?;
            }
        }

        let marks = shared.marks.load(Ordering::Relaxed);
        if marks != marked {
            writeln!(file, r#"{{"t":{t:.4},"zoom":true}}"#)?;
            marked = marks;
        }

        if tick % SHAPE_TICKS == 0 {
            let new_shape = shapes.current((new_position.x, new_position.y));
            if shape != Some(new_shape) {
                writeln!(file, r#"{{"t":{t:.4},"shape":"{new_shape}"}}"#)?;
                shape = Some(new_shape);
            }
        }
        // Not much is lost if the app is killed.
        if tick % FLUSH_TICKS == 0 {
            file.flush()?;
        }
        thread::sleep(TICK);
    }
    file.flush()
}

fn count(event_type: u32) -> u32 {
    CGEventSourceCounterForEventType(SESSION_STATE, event_type)
}

fn pointer() -> CGPoint {
    // SAFETY: a null source is allowed, and the event is released exactly once.
    unsafe {
        let event = CGEventCreate(std::ptr::null());
        let location = CGEventGetLocation(event);
        CFRelease(event);
        location
    }
}
