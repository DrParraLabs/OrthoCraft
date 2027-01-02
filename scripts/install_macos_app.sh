#!/usr/bin/env bash
set -euo pipefail

# Installs a self-contained, ad-hoc signed OrthoCraft.app into /Applications
# so it never breaks if target/ is cleaned, while storing repo_root.txt so 1-click in-app updates work.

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

cp "$BIN" "$APP_DIR/Contents/MacOS/OrthoCraft"
chmod +x "$APP_DIR/Contents/MacOS/OrthoCraft"
printf '%s\n' "$REPO_DIR" > "$APP_DIR/Contents/Resources/repo_root.txt"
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

# Ad-hoc sign so macOS Gatekeeper / LaunchServices accepts the self-contained bundle cleanly.
if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$APP_DIR" >/dev/null 2>&1 || true
fi

echo "✓ Installed $APP_DIR (copied from $BIN)"
echo "You can now open OrthoCraft from Applications, Spotlight, or the Dock."
