#!/bin/bash
# Builds MairiePilot.app and a .dmg installer in dist/ (run on a Mac).
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
# Sign-in registrations for this build, kept out of git (see README).
if [ -f signin.env ]; then set -a; . ./signin.env; set +a; fi
cargo build --release

app="dist/MairiePilot.app"
rm -rf dist && mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

# App icon, in every size macOS asks for, from the rounded macOS icon.
iconset=$(mktemp -d)/MairiePilot.iconset && mkdir -p "$iconset"
for size in 16 32 128 256 512; do
  sips -z $size $size assets/brand/icon-macos.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2)); [ $double -le 1024 ] && sips -z $double $double assets/brand/icon-macos.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/MairiePilot.icns"
cp target/release/mairiepilot "$app/Contents/MacOS/MairiePilot"
# The bridge to the Mac's calendars.
swiftc -O packaging/calendar-helper.swift -o "$app/Contents/MacOS/calendar-helper"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>MairiePilot</string>
  <key>CFBundleDisplayName</key><string>MairiePilot</string>
  <key>CFBundleIdentifier</key><string>app.mairiepilot.desktop</string>
  <key>CFBundleExecutable</key><string>MairiePilot</string>
  <key>CFBundleIconFile</key><string>MairiePilot</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSCalendarsUsageDescription</key><string>MairiePilot reads and updates your calendar when you ask the assistant to, after you approve each change.</string>
  <key>NSCalendarsFullAccessUsageDescription</key><string>MairiePilot reads and updates your calendar when you ask the assistant to, after you approve each change.</string>
  <key>NSLocalNetworkUsageDescription</key><string>MairiePilot uses the local network to share this computer's AI with your other computers, or to use theirs.</string>
</dict>
</plist>
PLIST
# Ad-hoc signature so the app runs on Apple Silicon.
codesign --force --deep --sign - "$app"

staging=$(mktemp -d)
cp -R "$app" "$staging/"
ln -s /Applications "$staging/Applications"
hdiutil create -volname "MairiePilot" -srcfolder "$staging" -ov -format UDZO "dist/MairiePilot-${version}-$(uname -m).dmg" >/dev/null
rm -rf "$staging"
ls -lh dist
