#!/bin/sh
# Builds target/Frame Recorder.app. macOS gives the recording permission to an app like this one.
#
# Set SIGN to a code signing identity to keep the permission between builds. Without it, macOS
# treats every build as a new app and asks again.
set -e
cd "$(dirname "$0")/.."
cargo build --release
app="target/Frame Recorder.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp crates/app/Info.plist "$app/Contents/"
cp crates/app/AppIcon.icns "$app/Contents/Resources/"
cp target/release/framerecorder "$app/Contents/MacOS/"
codesign --force --sign "${SIGN:--}" "$app"
echo "$app"
