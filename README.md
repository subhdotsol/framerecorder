# Frame recorder

A lightweight, native macOS screen recorder built with Rust.

Frame recorder is an open source desktop application designed to make screen recording simple, fast, and resource-efficient. Built with Rust, AppKit and Metal, it aims to provide a native recording experience without the overhead of browser based desktop frameworks.

## Overview

Most modern screen recording applications rely on web technologies and heavyweight desktop runtimes. Frame Recorder takes a different approach by using native macOS frameworks and a Rust-based application architecture.

The goal is to deliver a responsive screen recording experience with minimal memory consumption, efficient media processing, and no unnecessary background services.

## Features

The application is being developed with the following capabilities in mind:

- **Screen Recording:** Capture an entire display, a single window or a selected area.
- **Audio Recording:** Support for microphone and system audio.
- **Facecam:** Record the camera next to the screen, and move, resize or hide it afterwards.
- **Hardware Encoding:** Leverage Apple's native media frameworks for efficient video encoding.
- **Recording Management:** Save and manage recordings locally.
- **Video Editing:** Trim, split, crop, speed up, slow down, repeat and undo. The recording itself is never changed.
- **Timeline Editing:** Put clips in any order, add other videos, music and texts, and zoom in on the timeline.
- **Visual Effects:** Automatic zooms to clicks, backgrounds, a smooth pointer in any size, and annotations.
- **Captions:** Made from speech on your Mac, without uploading anything or downloading a model. Ten styles, with the spoken word highlighted, and SRT files.
- **Export:** MP4 with H.264 or HEVC up to 4K, or GIF, at the frame rate you choose.
- **Settings:** 13 languages, light and dark, how zooms move, and keyboard shortcuts of your own. One starts and stops a recording in every app.
- **Local-First:** Recordings and project data remain on your device.
- **No Account Required:** No registration or cloud account needed.

## Technology Stack

| Technology | Purpose |
|---|---|
| Rust | Application logic and media infrastructure |
| AppKit | Controls, library and editor |
| ScreenCaptureKit | Native macOS screen and audio capture |
| AVFoundation | Camera, playback and hardware video encoding |
| Metal | Effects in the preview and the export |
| Speech | Captions, recognized on the Mac |
| JSON | Looks and details of recordings |

## Design Principles

frame recorder is built around a few core principles:

- **Performance first:** Minimize memory consumption, CPU overhead, and unnecessary allocations.
- **Native by design:** Use macOS frameworks instead of embedding a browser runtime.
- **Privacy by default:** Keep recordings and application data local.
- **Minimal dependencies:** Avoid unnecessary services, runtimes, and background processes.
- **Reliable recording:** Prioritize stable capture, consistent frame delivery, and efficient encoding.

## Development Status

Frame-recorder is under active development.

The initial focus is a native macOS recording engine, followed by the desktop interface, audio support, recording management, and video editing capabilities.
Performance is a primary development requirement. Memory usage, CPU utilization, frame delivery, and export performance will be measured throughout development.

## Platform Support

| Platform | Status |
|---|---|
| macOS | Primary development target |
| Windows | Not currently supported |
| Linux | Not currently supported |

## Building from Source

Requirements:

- macOS 15 or later
- Rust toolchain
- Xcode Command Line Tools

Clone the repository:

```bash
git clone https://github.com/subhdotsol/framerecorder.git
cd framerecorder
```

Build the project:

```bash
cargo build --release
```

Run the application:

```bash
cargo run --release
```

Started this way, macOS asks for the screen recording permission on behalf of your terminal. To build an app that has its own permission:

```bash
scripts/bundle.sh
open "target/Frame Recorder.app"
```

To build a DMG to share, or to replace it after a change:

```bash
scripts/dmg.sh
```

The app is not signed with an Apple developer certificate yet. On another Mac, macOS blocks it the first time: open it once, then allow it under System Settings > Privacy & Security. The DMG is for Macs with the same kind of processor as the one that built it.

Recordings are saved to `Movies/Frame Recorder`, or to a folder you choose. Next to each video there can be separate sound files, the facecam, a log of the pointer, the look that was set in the editor and a small file with details. Put your own wallpapers in the folder that the settings show, and they appear in the editor. The recording itself is never changed. Rename or delete recordings in the app to keep them together.

## License

[MIT](LICENSE)

---

**Frame Recorder**  
Native recording. Minimal overhead. Full control.
