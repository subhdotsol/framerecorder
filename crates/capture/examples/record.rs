//! Records a display or window to a file, to check the video, the cursor log and memory.
//!
//! cargo run --release -p capture --example record -- list
//! cargo run --release -p capture --example record -- FILE [OPTION=VALUE]...
//!
//! Options: seconds=10 display=ID window=ID area=X,Y,WIDTH,HEIGHT fps=90 queue=8 size=1920x1080 codec=h264|hevc
//! audio=yes mic=default|ID cursor=yes memory=no pause=SECOND-SECOND

use std::error::Error;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use capture::{Codec, Microphone, RecordSettings, Recording, Rect, Source};
use objc2_app_kit::NSApplication;

/// Prints memory as counted by Apple's `footprint`, for this process and for the macOS processes
/// that hold frames and encode them.
fn print_memory(when: &str) {
    let ids = |name| {
        let output = Command::new("pgrep").args(["-x", name]).output();
        let text = output.map_or(String::new(), |o| String::from_utf8_lossy(&o.stdout).into());
        text.split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let mut processes = vec![("ours", vec![std::process::id().to_string()])];
    processes.push(("replayd", ids("replayd")));
    processes.push(("encoders", ids("VTEncoderXPCService")));
    print!("memory {when}:");
    for (name, ids) in processes {
        let sizes: Vec<_> = ids.iter().filter_map(|id| footprint(id)).collect();
        print!("  {name} {}", sizes.join(" + "));
    }
    println!();
}

fn footprint(id: &str) -> Option<String> {
    let output = Command::new("footprint").arg(id).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let (_, rest) = text.split_once("Footprint: ")?;
    Some(rest.split_once(" (")?.0.into())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or("usage: record list | FILE [OPTION=VALUE]...")?;
    if !capture::has_permission() && !capture::request_permission() {
        return Err(
            "Screen recording is not allowed. Turn it on for this terminal in System \
                    Settings > Privacy & Security, then run this again."
                .into(),
        );
    }
    let main_thread = objc2::MainThreadMarker::new().ok_or("not on the main thread")?;
    NSApplication::sharedApplication(main_thread);

    let displays = capture::displays()?;
    let windows = capture::windows()?;
    if path == "list" {
        for d in displays {
            println!("display={}  {}x{}", d.id, d.width, d.height);
        }
        for (id, name) in capture::microphones() {
            println!("mic={id}  {name}");
        }
        for w in windows {
            println!("window={}  {}: {}", w.id, w.app, w.title);
        }
        return Ok(());
    }

    let mut settings = RecordSettings::default();
    let mut source = Source::Display(displays.first().ok_or("no display")?);
    let mut seconds: u64 = 10;
    let mut memory = true;
    let mut pause: Option<(u64, u64)> = None;
    for arg in args {
        let (name, value) = arg.split_once('=').ok_or("options look like NAME=VALUE")?;
        match name {
            "seconds" => seconds = value.parse()?,
            "display" => {
                let id = value.parse()?;
                let display = displays.iter().find(|d| d.id == id);
                source = Source::Display(display.ok_or("no such display")?);
            }
            "window" => {
                let id = value.parse()?;
                let window = windows.iter().find(|w| w.id == id);
                source = Source::Window(window.ok_or("no such window")?);
            }
            "area" => {
                let numbers = value.split(',').map(str::parse::<f64>);
                let numbers = numbers.collect::<Result<Vec<_>, _>>()?;
                let ([x, y, width, height], Source::Display(display)) = (&numbers[..], source)
                else {
                    return Err("area looks like 0,0,800,600 and comes after display".into());
                };
                source = Source::Area(display, Rect::new(*x, *y, *width, *height));
            }
            "fps" => settings.capture.fps = value.parse()?,
            "queue" => settings.capture.queue_depth = value.parse()?,
            "size" => {
                let (width, height) = value.split_once('x').ok_or("size looks like 1920x1080")?;
                settings.capture.size = Some((width.parse()?, height.parse()?));
            }
            "codec" if value == "h264" => settings.codec = Codec::H264,
            "codec" if value == "hevc" => settings.codec = Codec::Hevc,
            "mic" if value == "default" => settings.microphone = Some(Microphone::Default),
            "mic" => settings.microphone = Some(Microphone::Device(value.into())),
            "cursor" => settings.show_cursor = value == "yes",
            "pause" => {
                let (from, to) = value.split_once('-').ok_or("pause looks like 3-6")?;
                pause = Some((from.parse()?, to.parse()?));
            }
            "memory" => memory = value != "no",
            "audio" => settings.system_audio = value == "yes",
            _ => return Err(format!("unknown option {arg}").into()),
        }
    }

    if memory {
        print_memory("before");
    }
    let recording = Recording::start(source, settings.clone(), Path::new(&path))?;
    println!("recording: {settings:?}");
    for second in 1..=seconds {
        std::thread::sleep(Duration::from_secs(1));
        match pause {
            Some((from, _)) if second == from => recording.pause(),
            Some((_, to)) if second == to => recording.resume(),
            _ => {}
        }
        if recording.has_ended() {
            break;
        }
        if memory && (second == 5 || second % 60 == 0) {
            print_memory(&format!("{second:>3} s"));
        }
    }
    println!("stopping at {:.2} s", recording.elapsed().as_secs_f64());
    let finished = recording.stop()?;
    if let Some(reason) = finished.ended_early {
        println!("ended early: {reason}");
    }
    println!(
        "{} frames, {} skipped, {} restarts",
        finished.frames, finished.skipped, finished.restarts
    );
    if finished.microphone_lost {
        println!("the microphone was disconnected");
    }
    for file in &finished.sound {
        println!("sound: {}", file.display());
    }
    println!("video: {}", finished.video.display());
    match finished.cursor {
        Ok(path) => println!("cursor log: {}", path.display()),
        Err(error) => println!("no cursor log: {error}"),
    }
    if memory {
        std::thread::sleep(Duration::from_secs(2));
        print_memory("after stopping");
    }
    Ok(())
}
