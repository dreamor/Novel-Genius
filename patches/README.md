# Arke GPUI 补丁序列归档（gpui-pre 0.3.14）

本目录归档自 [Arke](https://github.com/Koimsurai/Arke) 仓库（参考 commit `87fbe97`）的 `third_party/patches/`：

- `gpui-pre/`：`gpui-pre 0.3.14` 的补丁序列（含 `version.txt`、`removed.txt`）
- `gpui-pre-windows/`：`gpui-pre-windows 0.3.14` 的补丁序列（含 `version.txt`、`removed.txt`），其中与中文输入法直接相关的核心补丁为：
  - `0039-ime-position.patch`
  - `0063-composition-keeps-its-field.patch`
  - 此外还有上游 Windows 平台修复（如 `0017-wm-paste.patch`、`0036-last-key-down-repeated.patch`、`0053-cjk-symbols-in-any-locale.patch` 等）以及 DirectX 深度缓冲按需分配等渲染优化。

## 重要说明

1. **当前工程构建不依赖本目录执行打补丁**。`gpui-probe/vendor/gpui-pre` 与 `gpui-probe/vendor/gpui-pre-windows` 已经是 Arke 打好全部补丁后的完整源码副本，`Cargo.toml` 通过 `[patch.crates-io]` 直接指向本地目录。
2. **不能只单独往 crates.io 原版 0.3.14 上打 `0039` 和 `0063`**：这两个补丁的上下文依赖序列中更早的补丁（如 `0008-src-events-rs.patch` 对 `handle_ime_position` 的改动）。要打补丁必须按序号顺序应用**整个序列**。
3. 补丁文本遵循上游 `LICENSE-APACHE`（Apache-2.0），与 `gpui-probe/vendor/` 一致；上游规则原文见 `UPSTREAM_THIRD_PARTY_README.md`。

## 如何从 crates.io 原始包完整复现 vendor/

以 `gpui-pre-windows` 为例（在 bash 中执行，要求 `git apply` 可用、行尾按 LF 处理）：

```bash
# 1. 从 crates.io 下载 gpui-pre-windows-0.3.14.crate 并解压（.crate 是 tar.gz）
tar -xzf gpui-pre-windows-0.3.14.crate
cd gpui-pre-windows-0.3.14

# 2. 删除 cargo package 自动生成的附属文件（保留 crates.io 规范化后的 Cargo.toml，0001 补丁改的就是它）；
#    若解压后有 examples/tests/benches 目录也一并删除（与 Arke third_party 副本保持一致）
rm -rf examples tests benches Cargo.lock Cargo.toml.orig .cargo_vcs_info.json
# 注意：请确保工作区文件行尾为 LF（Windows 下 git autocrlf 可能把文件转成 CRLF 导致 git apply 失败，
# 可先执行 git init 并设置 core.autocrlf=false，或在解压后用工具统一转为 LF）

# 3. 按文件名顺序应用全部补丁
for p in ../../patches/gpui-pre-windows/[0-9]*.patch; do
    git apply --whitespace=nowarn "$p" || { echo "failed: $p"; break; }
done
```

更省事且官方推荐的做法：直接同步 Arke 仓库对应版本的 `third_party/gpui-pre` 与 `third_party/gpui-pre-windows` 目录到 `gpui-probe/vendor/`，然后做一次探针回归测试（`--ime-selftest` 与 `--auto-bench`）。
