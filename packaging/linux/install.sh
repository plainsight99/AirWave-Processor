#!/bin/sh
# Installs AirWave Processor for the current user (into ~/.local; no root needed).
set -eu
cd "$(dirname "$0")"
install -Dm755 airwave-processor "$HOME/.local/bin/airwave-processor"
install -Dm644 airwave-processor.desktop "$HOME/.local/share/applications/airwave-processor.desktop"
install -Dm644 airwave-processor.png "$HOME/.local/share/icons/hicolor/1024x1024/apps/airwave-processor.png"
echo "Installed. Start it from the applications menu, or run: airwave-processor"
echo "(If the command isn't found, add ~/.local/bin to your PATH.)"
