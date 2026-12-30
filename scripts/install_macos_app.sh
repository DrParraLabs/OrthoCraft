#!/usr/bin/env bash
set -euo pipefail

# Installs OrthoCraft.app into /Applications (symlinked to target/release/OrthoCraft)
# so it appears in Spotlight, Launchpad, and the Dock while keeping 1-click in-app updates working.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
BIN="$REPO_DIR/target/release/OrthoCraft"
ICON="$REPO_DIR/assets/icons/icon.icns"
APP_DIR="/Applications/OrthoCraft.app"

if [[ ! -x "$BIN" ]]; then
  echo "Building OrthoCraft (release)…"
  (cd "$REPO_DIR" && cargo build --release --bin OrthoCraft)
fi

rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

ln -sf "$BIN" "$APP_DIR/Contents/MacOS/OrthoCraft"
if [[ -f "$ICON" ]]; then
  cp "$ICON" "$APP_DIR/Contents/Resources/icon.icns"
fi

VERSION="$(grep -E '^version\s*=' "$REPO_DIR/Cargo.toml" | head -n1 | sed -E 's/.*"([^"]+)".*/\1/' || echo "0.1.6")"

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>OrthoCraft</string>
  <key>CFBundleDisplayName</key>
  <string>OrthoCraft</string>
  <key>CFBundleIdentifier</key>
  <string>org.orthocraft.desktop</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>OrthoCraft</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

echo "✓ Installed $APP_DIR -> $BIN"
echo "You can now open OrthoCraft from Applications, Spotlight, or the Dock."
