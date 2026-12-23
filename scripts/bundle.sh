#!/bin/sh
# Builds target/Frame Recorder.app. macOS gives the recording permission to an app like this one.
#
# Set SIGN to a code signing identity to sign with it.
set -e
cd "$(dirname "$0")/.."
# Another folder may be set for builds, and this one could then hold an older app.
CARGO_TARGET_DIR="$PWD/target" cargo build --release
app="target/Frame Recorder.app"
id=$(plutil -extract CFBundleIdentifier raw crates/app/Info.plist)
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp crates/app/Info.plist "$app/Contents/"
cp crates/app/AppIcon.icns "$app/Contents/Resources/"
cp -R crates/app/wallpapers "$app/Contents/Resources/Wallpapers"
cp target/release/framerecorder "$app/Contents/MacOS/"
if [ -n "$SIGN" ]; then
	codesign --force --sign "$SIGN" "$app"
else
	# macOS ties a permission to the requirement in the signature. Without an identity that is one
	# exact build by default, so the permission would be lost with every new build.
	codesign --force --sign - --requirements "=designated => identifier \"$id\"" "$app"
fi
echo "$app"
