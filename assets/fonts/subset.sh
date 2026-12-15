#!/bin/sh
# Writes lucide.ttf: the icons taperec draws, cut from a Lucide font release with fonttools' pyftsubset.
set -eu
version=1.61.0
# Keep the fast-forward and zoom-in icons, by codepoint from the release's lucide-font/codepoints.json
unicodes=U+E0BD,U+E1B6
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl --proto '=https' --tlsv1.2 -fsSL -o "$work/lucide.zip" \
    "https://github.com/lucide-icons/lucide/releases/download/$version/lucide-font-$version.zip"
unzip -q -j "$work/lucide.zip" lucide-font/lucide.ttf -d "$work"
# Cut the subset with the fonttools release pinned here, which uvx fetches into a throwaway environment
uvx --from fonttools==4.67.0 pyftsubset "$work/lucide.ttf" --unicodes="$unicodes" \
    --output-file=lucide.ttf
