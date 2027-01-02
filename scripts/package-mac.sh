#!/usr/bin/env bash
# Builds CANcraft.app, an ordinary Mac app to double-click. Run it on a Mac.
#
#   scripts/package-mac.sh           makes target/CANcraft.app
#   scripts/package-mac.sh --install also copies it to /Applications
#
# It is signed for this Mac only. Giving it to someone else needs an Apple developer account.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "$(uname)" != Darwin ]; then
    echo "This makes a Mac app, so it has to run on a Mac." >&2
    exit 1
fi

cargo build --release --locked --package cancraft-app
target=${CARGO_TARGET_DIR:-target}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=$target/CANcraft.app

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/release/cancraft-app" "$app/Contents/MacOS/"
# The fonts inside the app may be shared only with their licences.
cp crates/app/fonts/*-LICENSE.txt "$app/Contents/Resources/"
cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleName</key><string>CANcraft</string>
    <key>CFBundleIdentifier</key><string>dev.cancraft.app</string>
    <key>CFBundleExecutable</key><string>cancraft-app</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
    <key>NSHighResolutionCapable</key><true/>
    <!-- macOS asks before an app may reach the hub, and shows this. -->
    <key>NSLocalNetworkUsageDescription</key>
    <string>CANcraft talks to the hub over its USB-C cable, which your Mac sees as a network.</string>
</dict></plist>
PLIST
plutil -lint -s "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"

if [ "${1:-}" = --install ]; then
    rm -rf /Applications/CANcraft.app
    cp -R "$app" /Applications/
    app=/Applications/CANcraft.app
fi
echo "$app"
