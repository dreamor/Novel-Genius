#!/usr/bin/env bash
# 从单一 SVG 源生成 macOS ICNS 与 Windows 多尺寸 ICO（需 ImageMagick + macOS iconutil）。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RES="$ROOT/crates/app/resources"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

for tool in magick iconutil; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "错误：需要安装 $tool" >&2
    exit 1
  }
done

magick -background none "$RES/novel-genius.svg" -resize 1024x1024 PNG32:"$WORK/novel-genius-1024.png"
magick "$WORK/novel-genius-1024.png" -filter Lanczos -resize 512x512 PNG32:"$RES/novel-genius-ui.png"

ICONSET="$WORK/novel-genius.iconset"
mkdir -p "$ICONSET"
for spec in \
  icon_16x16.png:16 \
  icon_16x16@2x.png:32 \
  icon_32x32.png:32 \
  icon_32x32@2x.png:64 \
  icon_128x128.png:128 \
  icon_128x128@2x.png:256 \
  icon_256x256.png:256 \
  icon_256x256@2x.png:512 \
  icon_512x512.png:512 \
  icon_512x512@2x.png:1024; do
  name="${spec%%:*}"
  size="${spec##*:}"
  magick "$WORK/novel-genius-1024.png" -filter Lanczos -resize "${size}x${size}" "PNG32:$ICONSET/$name"
done
iconutil -c icns -o "$RES/novel-genius.icns" "$ICONSET"

magick "$WORK/novel-genius-1024.png" -background none \
  -define icon:auto-resize=256,128,64,48,32,24,16 "$RES/novel-genius.ico"

echo "已生成 $RES/novel-genius.icns"
echo "已生成 $RES/novel-genius.ico"
echo "已生成 $RES/novel-genius-ui.png"
