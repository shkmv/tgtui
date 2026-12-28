#!/bin/sh
# Redraws docs/screens/*.png from the made-up chats in src/ui/screens.rs.
# Needs chromium, JetBrainsMono Nerd Font and Noto Color Emoji.
set -eu
cd "$(dirname "$0")/.."
SCREENS=$(mktemp -d)
export SCREENS
trap 'rm -rf "$SCREENS"' EXIT
TZ=UTC cargo test --locked -- --ignored --exact ui::screens::screens
mkdir -p docs/screens
for svg in "$SCREENS"/*.svg; do
	size=$(sed -n '1s/^<svg xmlns="[^"]*" width="\([0-9]*\)[.0-9]*" height="\([0-9]*\)[.0-9]*".*/\1,\2/p' "$svg")
	chromium --headless --disable-gpu --hide-scrollbars --force-device-scale-factor=2 \
		--default-background-color=00000000 --window-size="$size" \
		--screenshot="docs/screens/$(basename "$svg" .svg).png" "file://$svg" 2>/dev/null
done
