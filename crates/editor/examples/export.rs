//! Exports a recording: `cargo run --release -p editor --example export -- IN.mp4 OUT.mp4
//! [long=1920|original] [fps=60] [codec=hevc] [gif=repeat|once] [zooms=no] [scene=FILE.json]`

use std::error::Error;
use std::path::Path;
use std::time::Instant;

use editor::export::{ExportSettings, Format, export};
use editor::log::Log;
use editor::motion::suggest_zooms;
use editor::scene::Scene;
use media::Codec;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

fn main() -> Result<(), Box<dyn Error>> {
    // The pointers of the system only load in a process that has one.
    let _app = NSApplication::sharedApplication(MainThreadMarker::new().ok_or("not main")?);
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [video, to, options @ ..] = &args[..] else {
        return Err(
            "usage: export IN.mp4 OUT.mp4 [long=1920] [fps=60] [codec=hevc] [zooms=no]".into(),
        );
    };
    let video = Path::new(video);
    let mut settings = ExportSettings::default();
    let mut scene = Scene::load(video)?;
    let mut has_zooms = scene.is_none();
    for option in options {
        match option.split_once('=') {
            Some(("long", "original")) => settings.long = None,
            Some(("long", value)) => settings.long = Some(value.parse()?),
            Some(("fps", value)) => settings.fps = value.parse()?,
            Some(("codec", "hevc")) => settings.format = Format::Mp4(Codec::Hevc),
            Some(("gif", value)) => {
                settings.format = Format::Gif {
                    repeats: value == "repeat",
                }
            }
            Some(("zooms", value)) => has_zooms = value != "no",
            Some(("scene", file)) => scene = Some(serde_json::from_slice(&std::fs::read(file)?)?),
            _ => return Err(format!("unknown option {option}").into()),
        }
    }
    let mut scene = scene.unwrap_or_default();
    let length = media::video_length(video).ok_or("the recording cannot be played")?;
    if has_zooms && scene.zooms.is_empty() {
        scene.zooms = suggest_zooms(&Log::read(video)?, length.as_secs_f64(), true);
    }
    println!("{} zooms", scene.zooms.len());
    let start = Instant::now();
    let outcome = export(video, Path::new(to), scene, &settings, |_| true)?;
    let took = start.elapsed().as_secs_f64();
    println!(
        "{outcome:?} in {took:.1} s, {:.1}x as fast as it plays",
        length.as_secs_f64() / took
    );
    Ok(())
}
