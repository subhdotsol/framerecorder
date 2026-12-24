# Frame Recorder

A screen recorder and video editor for the Mac. The download is 10.3 MB, it starts in well under a second, and it sits in about 30 MB of memory while you browse your recordings.

I wanted something that records my screen, zooms in where I click and makes the result look good, without shipping a whole browser to do it. So Frame Recorder is written in Rust and talks to macOS directly. There is no Electron, no account and no upload. Your videos stay on your Mac.

## What it does

**Recording**

- Records a whole display, one window, or an area you drag. The list has the windows of all your desktops, also those of full screen apps.
- Records your microphone, the sound of the Mac, and your camera. The camera is off until you turn it on. It is kept in its own file, so you can still move or hide it later. If you record both sounds, each one is also saved separately.
- Pause, resume, countdown, and a shortcut to start and stop from any app.
- Press ⌥⌘Z while you record to mark a place where the video should zoom in later.
- If the app crashes or the disk fills up, you keep what was recorded so far.

**Editing**

When you stop, the editor opens with your recording in it. Library, editor and settings share one window.

- Zooms to your clicks by itself. You can move, stretch, add or remove every zoom, choose how it moves, and give it motion blur.
- The pointer is drawn separately, so you can make it bigger, smoother, give it one of 12 styles or hide it after recording. Left, right and wheel clicks can each have their own effect.
- Finds email addresses, phone numbers, card numbers, keys, faces, or any word you type, and hides them, also while they scroll. This happens on your Mac. Watch the video before you share it, because nothing finds everything.
- Hide anything else with a blur, large pixels or a solid color. A mask can stay in its place or follow what is below it.
- Split, trim, reorder and repeat clips. Speed them up to 16×, or slow them down, without the voice changing pitch.
- Set the volume of your microphone and of the Mac separately, for each clip.
- Add other videos, music, text, arrows and pictures. Drag them to where you want them.
- Text in any font on your Mac, or a font file you add, with bold, italic, underline and animations.
- 26 built-in wallpapers or your own picture behind the video, with padding, blur, shadow and round corners.
- Move, resize, reshape and crop the camera picture, use another video for it, or turn it off.
- Captions from what you say, in 25 styles and the language you pick. Correct them, move them in the timeline, or save them as an SRT file. macOS does this on your Mac.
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
| Download | 10.3 MB, most of it wallpapers |
| App on disk | 12 MB |
| Start, until the controls are on screen | 0.3 to 0.6 seconds |
| Opening a recording in the editor | about 0.15 seconds |
| Memory with the library open | 27 to 35 MB, and 50 to 90 MB once you have used the editor |
| Memory with the editor open and paused | 60 to 110 MB, more with many effects |
| Memory while recording 1080p | about 75 MB |
| Memory while recording 4K | about 250 MB |
| Exporting 11 seconds of Full HD video | about 3.5 seconds |
| Processor use while the editor is paused | close to 0% |

Start times are typical values from repeated starts. They vary with how busy the Mac is, and the slowest start of the controls took 0.8 seconds.

The recording numbers are from an earlier build. They include Apple's video encoder, which runs outside the app and takes most of it, and an estimate for the frames waiting to be written.

The camera adds about 10 MB, because its pictures do not go through the video effects of macOS. If you turn on one of them, like Portrait or Studio Light, they do, which adds 80 to 120 MB while the camera is on.

## Install

You need a Mac with Apple silicon and macOS 15 or later.

Download the DMG from the [latest release](https://github.com/subhdotsol/framerecorder/releases/latest), open it and drag the app into Applications.

macOS blocks the app the first time, because it is not signed with an Apple developer certificate yet. To open it:

1. Click **Done**, not "Move to Trash".
2. Open **System Settings > Privacy & Security**.
3. Scroll down to **Security**. It says that "Frame Recorder" was blocked. Click **Open Anyway**.
4. Confirm with your password or Touch ID, then click **Open Anyway** once more if macOS asks.

You only have to do this once for each download. If the button is not there, try to open the app again first.

Then macOS asks for permission to record the screen. It only asks for the microphone, the camera and speech recognition when you use them.

To build it yourself, you need [Rust](https://rustup.rs) and the Xcode Command Line Tools (`xcode-select --install`).

```bash
git clone https://github.com/subhdotsol/framerecorder.git
cd framerecorder
scripts/dmg.sh
open "target/Frame Recorder.dmg"
```

## Where things are

Recordings go to `Movies/Frame Recorder`, or any folder you pick in the settings. Next to each video you may find the separate sound files, the camera video, a log of the pointer, and what you changed in the editor. Rename and delete recordings in the app, and it keeps them all together.

Want your own wallpapers? The settings have a button that opens the folder for them.

The first search for private data takes about a minute longer, because macOS prepares its text recognition. After that, searching takes about half as long as the video.

## Not there yet

- A signature from Apple, so that macOS opens the app without asking.
- Finding text that is only visible for a moment, or that is always half hidden. Put a mask on it yourself.
- Windows and Linux. The app is built on Apple's own frameworks, so there are no plans for that.

## Working on the code

```bash
cargo run                  # start the app
cargo test --workspace     # run all tests
```

| Folder | What is in it |
|---|---|
| `crates/capture` | Records the screen, the sound, the camera and the pointer |
| `crates/editor` | Zooms, effects, preview, export, captions and finding private data |
| `crates/media` | Writes video files, for recording and export |
| `crates/app` | The windows and everything you click on |

It uses ScreenCaptureKit to record, AVFoundation to play and encode, Metal to draw, and AppKit for the interface.

Found a bug or have an idea? Open an issue.

## License

[MIT](LICENSE). The wallpaper photos have [their own licenses](crates/app/wallpapers/CREDITS.md).
