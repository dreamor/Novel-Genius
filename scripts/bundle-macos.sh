#!/usr/bin/env bash
# 打包 macOS 应用：构建 release 并组装 NovelGenius.app（可双击打开）。
# 用法：bash scripts/bundle-macos.sh [--no-build]
# 产物：target/NovelGenius.app
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

APP="target/NovelGenius.app"
BIN=""

# 直接从 cargo 构建产物 JSON 取可执行文件真实路径——同时尊重 CARGO_TARGET_DIR、
# .cargo/config 的 build.target-dir 与 --target triple，避免从默认 target/release
# 误复制旧二进制装进新包。
if [[ "${1:-}" != "--no-build" ]]; then
  echo "==> 构建 release（novel-genius-app）…"
  BIN="$(cargo build --release -p novel-genius-app --message-format=json-render-diagnostics \
    | python3 -c 'import sys, json
for line in sys.stdin:
    line = line.strip()
    if not line.startswith("{"):
        continue
    try:
        d = json.loads(line)
    except ValueError:
        continue
    if d.get("reason") == "compiler-artifact" and d.get("executable") \
            and d.get("target", {}).get("name") == "novel-genius":
        print(d["executable"])' | tail -1)"
fi

# --no-build 回退：用 cargo metadata 解析真实产物目录（尊重 config 与环境变量）。
if [[ -z "$BIN" ]]; then
  TARGET_DIR="$(cargo metadata --no-deps --format-version=1 \
    | python3 -c 'import sys, json; print(json.load(sys.stdin)["target_directory"])')"
  BIN="$TARGET_DIR/release/novel-genius"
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
