#!/usr/bin/env bash
set -euo pipefail

# Installs a desktop entry for OrthoCraft on Linux so it appears in the app launcher.
# Points directly to target/release/OrthoCraft so 1-click in-app updates keep working.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
BIN="$REPO_DIR/target/release/OrthoCraft"
ICON="$REPO_DIR/assets/icons/icon-512.png"
APPS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
DESKTOP_FILE="$APPS_DIR/orthocraft.desktop"

if [[ ! -x "$BIN" ]]; then
  echo "Building OrthoCraft (release)…"
  (cd "$REPO_DIR" && cargo build --release --bin OrthoCraft)
fi

mkdir -p "$APPS_DIR"
cat > "$DESKTOP_FILE" <<EOF
[Desktop Entry]
Type=Application
Name=OrthoCraft
Comment=Local-first digital orthodontics suite
Exec=$BIN
Icon=$ICON
Terminal=false
Categories=Science;MedicalSoftware;Graphics;
StartupNotify=true
EOF

chmod +x "$DESKTOP_FILE"
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
fi

echo "✓ Installed $DESKTOP_FILE -> $BIN"
echo "You can now open OrthoCraft from your applications menu."
