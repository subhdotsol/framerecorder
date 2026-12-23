#!/bin/sh
# Builds the app and puts it in target/Frame Recorder.dmg, replacing the one from before. Run it
# again after every change. If anything fails, the old DMG stays.
set -e
cd "$(dirname "$0")/.."
scripts/bundle.sh
dmg="target/Frame Recorder.dmg"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/content"
cp -R "target/Frame Recorder.app" "$work/content/"
ln -s /Applications "$work/content/Applications"
cp "scripts/If macOS blocks the app.txt" "$work/content/"
hdiutil create -quiet -volname "Frame Recorder" -srcfolder "$work/content" -format ULFO "$work/new.dmg"
hdiutil verify -quiet "$work/new.dmg"
mv -f "$work/new.dmg" "$dmg"
echo "$dmg"
