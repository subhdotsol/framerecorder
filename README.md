# Frame Recorder

A screen recorder and video editor for the Mac. The download is 10.1 MB, it starts in well under a second, and it sits in about 30 MB of memory while you browse your recordings.

I wanted something that records my screen, zooms in where I click and makes the result look good, without shipping a whole browser to do it. So Frame Recorder is written in Rust and talks to macOS directly. There is no Electron, no account and no upload. Your videos stay on your Mac.

## What it does

**Recording**

- Records a whole display, one window, or an area you drag. The list has the windows of all your desktops, also those of full screen apps.
- Records your microphone, the sound of the Mac, and your camera. The camera is kept in its own file, so you can still move or hide it later. If you record both sounds, each one is also saved separately.
- Pause, resume, countdown, and a shortcut to start and stop from any app.
- If the app crashes or the disk fills up, you keep what was recorded so far.

**Editing**

When you stop, the editor opens with your recording in it. Library, editor and settings share one window.

- Zooms to your clicks by itself. You can move, stretch, add or remove every zoom.
- The pointer is drawn separately, so you can make it bigger, smoother, change its style or hide it after recording.
- Split, trim, reorder and repeat clips. Speed them up to 16×, or slow them down, without the voice changing pitch.
- Add other videos, music, text, arrows and pictures. Drag them to where you want them.
- Hide passwords and other private things with a blur, large pixels or a solid color. Masks and arrows stay on their spot while the video zooms.
- 26 built-in wallpapers, gradients or your own picture behind the video, with padding, blur, shadow and round corners.
- Move, resize and reshape the camera picture, or turn it off.
- Captions from what you say, in ten styles, or as an SRT file. macOS does this on your Mac.
- Crop, and pick a shape: 16:9, 9:16, 1:1 and so on.

Nothing you do in the editor touches the original recording. You can undo everything.

**Exporting**

- MP4 up to 4K at 24, 30 or 60 frames per second, with H.264 or HEVC.
- GIF, with the frame rate and size you choose.

**The rest**

- A library of all your videos. Click one to edit it, also if it came from a phone or another app. An export is always a new file next to it.
- Light and dark mode, 13 languages, and keyboard shortcuts you can change.

## Small and fast

This is the part I care about most.

Measured on an M2 Pro with 16 GB of memory:

| | |
|---|---|
| Download | 10.1 MB, most of it wallpapers |
| App on disk | 12 MB |
| Start, until the controls are on screen | 0.3 to 0.6 seconds |
| Opening a recording in the editor | about 0.2 seconds |
| Memory with the library open | 27 to 35 MB, and 50 to 90 MB once you have used the editor |
| Memory with the editor open and paused | 60 to 95 MB |
| Memory while recording 1080p | about 75 MB |
| Memory while recording 4K | about 250 MB |
| Exporting 11 seconds of Full HD video | about 3.5 seconds |
| Processor use while the editor is paused | close to 0% |

Start times are typical values from repeated starts. They vary with how busy the Mac is, and the slowest start of the controls took 0.8 seconds.

The recording numbers are from an earlier build. They include Apple's video encoder, which runs outside the app and takes most of it, and an estimate for the frames waiting to be written.

One exception: with the camera on, macOS loads its own video effects into every app that uses it, which adds about 80 MB. I have not found a way to turn that off. The memory comes back when the camera is off.

## Install

You need a Mac with Apple silicon and macOS 15 or later.

There is no ready-made download yet, so you build it yourself. You need [Rust](https://rustup.rs) and the Xcode Command Line Tools (`xcode-select --install`).

```bash
git clone https://github.com/subhdotsol/framerecorder.git
cd framerecorder
scripts/dmg.sh
open "target/Frame Recorder.dmg"
```

Drag the app into Applications and open it. macOS asks for permission to record the screen the first time. It only asks for the microphone, the camera and speech recognition when you use them.

If you send the DMG to someone else, macOS will block the app at first, because it is not signed with an Apple developer certificate yet. They can allow it under System Settings > Privacy & Security.

## Where things are

Recordings go to `Movies/Frame Recorder`, or any folder you pick in the settings. Next to each video you may find the separate sound files, the camera video, a log of the pointer, and what you changed in the editor. Rename and delete recordings in the app, and it keeps them all together.

Want your own wallpapers? The settings have a button that opens the folder for them.

## Not there yet

- Masks that follow something that scrolls or moves. They stay in one place of the recording.
- A signed app you can just download.
- Windows and Linux. The app is built on Apple's own frameworks, so there are no plans for that.

## Working on the code

```bash
cargo run                  # start the app
cargo test --workspace     # run all tests
```

| Folder | What is in it |
|---|---|
| `crates/capture` | Records the screen, the sound, the camera and the pointer |
| `crates/editor` | Zooms, effects, preview, export and captions |
| `crates/media` | Writes video files, for recording and export |
| `crates/app` | The windows and everything you click on |

It uses ScreenCaptureKit to record, AVFoundation to play and encode, Metal to draw, and AppKit for the interface.

Found a bug or have an idea? Open an issue.

## License

[MIT](LICENSE). The wallpaper photos have [their own licenses](crates/app/wallpapers/CREDITS.md).
