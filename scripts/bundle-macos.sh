#!/usr/bin/env bash
# 打包 macOS 应用：构建 release 并组装 NovelGenius.app（可双击打开）。
# 用法：bash scripts/bundle-macos.sh [--no-build]
# 产物：target/NovelGenius.app
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

APP="target/NovelGenius.app"
# 二进制取自实际 Cargo 产物目录（尊重 CARGO_TARGET_DIR），避免自定义产物目录时
# 误从默认 target/release 复制旧二进制装进新包。
TARGET_DIR="${CARGO_TARGET_DIR:-target}"
BIN="$TARGET_DIR/release/novel-genius"

if [[ "${1:-}" != "--no-build" ]]; then
  echo "==> 构建 release（novel-genius-app）…"
  cargo build --release -p novel-genius-app
fi

if [[ ! -x "$BIN" ]]; then
  echo "错误：未找到 $BIN，请先构建。" >&2
  exit 1
fi

echo "==> 组装 $APP …"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/novel-genius"
cp crates/app/macos/Info.plist "$APP/Contents/Info.plist"
cp crates/app/resources/novel-genius.icns "$APP/Contents/Resources/novel-genius.icns"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# 本地 ad-hoc 签名（Apple Silicon 上避免"已损坏/无法验证"拦截；非公证，分发仍需 Developer ID）。
if command -v codesign >/dev/null 2>&1; then
  echo "==> ad-hoc 签名…"
  codesign --force --deep --sign - "$APP" || echo "（签名跳过，不影响本机运行）"
fi

echo "==> 完成：$APP"
echo "    打开方式：open \"$APP\"  或在 Finder 双击。"
echo "    传入小说：open \"$APP\" --args \"/路径/小说.txt\""
