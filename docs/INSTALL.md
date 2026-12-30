# 安装与运行指南

本文汇总 Novel-Genius 的全部安装与运行路径：桌面应用、`ng-book` CLI、开发环境与可选外部工具。维护者流程见 [开发与运行手册](RUNBOOK.md)；日常问题排查见 [故障排查](TROUBLESHOOTING.md)。

> 当前项目仍在开发中，没有正式发布渠道：不提供预编译安装包、Homebrew 或 crates.io 分发。以下路径均为从源码构建得到的本地产物。

## 目录

- [环境要求](#环境要求)
- [从源码构建](#从源码构建)
- [运行桌面应用](#运行桌面应用)
- [使用命令行 ng-book](#使用命令行-ng-book)
- [可选外部工具](#可选外部工具)
- [桌面打包产物](#桌面打包产物)
- [数据与文件位置](#数据与文件位置)
- [卸载](#卸载)

## 环境要求

| 项目 | 要求 |
| --- | --- |
| Rust | 1.92 或更新版本（`Cargo.toml` 的 `rust-version`，锁定依赖 rfd 0.18 要求 1.92）；建议最新 stable，GPUI 补丁可能要求更高版本 |
| macOS | Xcode Command Line Tools 与可用 Metal 工具链 |
| Windows | MSVC Build Tools |
| Linux | 仅核心库（`crates/core`）支持构建与测试，没有 Linux 桌面目标 |

可选外部工具（EPUB 开发不需要）：[Calibre](#calibre-用于-kindle-输出)、Java 11+ 与 EPUBCheck、`makensis`（Windows 安装器）、ImageMagick + macOS `iconutil`（重新生成图标）。

## 从源码构建

```sh
git clone https://github.com/dreamor/Novel-Genius.git
cd Novel-Genius
cargo build --locked --workspace
```

`--locked` 固定 `Cargo.lock`，CI 与文档中的命令均使用它。

## 运行桌面应用

```sh
cargo run --locked -p novel-genius-app
```

也可以直接传入小说或项目存档（`.ngproj`）：

```sh
cargo run --locked -p novel-genius-app -- "路径/小说.txt"
cargo run --locked -p novel-genius-app -- "路径/项目.ngproj"
```

打开 TXT 后，先选择方案并预览，再执行「自动整理并导出」。输出位置必须是一个尚不存在的目录；`.ngproj` 用于保存和恢复已确认的书籍状态。界面快捷键见 [README 的快捷键表](../README.md#桌面快捷键)。

## 使用命令行 ng-book

构建并运行 CLI（权威选项见 [`docs/CLI.md`](CLI.md) 与 `ng-book --help`）：

```sh
cargo run --locked --release --bin ng-book -- "小说.txt" target/out \
  --title 书名 --author 作者 --format epub --epub3
```

也可以先构建二进制再直接调用：

```sh
cargo build --locked --release -p novel-genius-core --bin ng-book
target/release/ng-book --help
```

完整命令、选项、批处理与安全边界见 [CLI 参考](CLI.md)。

## 可选外部工具

### Calibre（用于 Kindle 输出）

EPUB 导出不需要 Calibre。生成 MOBI / MOBI7 / AZW3 时，需要用户自备 [Calibre](https://calibre-ebook.com/download) 的 `ebook-convert`：

- 程序会依次探测：显式 `--converter` 路径 → 平台常见安装位置（macOS `/Applications/calibre.app/Contents/MacOS/ebook-convert`；Windows `ProgramFiles` / `ProgramFiles(x86)` / `LOCALAPPDATA` 下的 `Calibre2`）→ `PATH`。
- 找不到时制作前检查会提示「未找到 Calibre：Kindle 转换将失败（EPUB 仍会保留）」。

### Java 11+ 与 EPUBCheck（结构校验）

`bash scripts/epubcheck.sh` 用自造样本生成 EPUB2/EPUB3 并运行 EPUBCheck，要求零错误。需要：

- EPUBCheck jar：环境变量 `NOVEL_GENIUS_EPUBCHECK_JAR`，或 `target/tools/epubcheck-5.4.0/epubcheck.jar`（[下载地址](https://github.com/w3c/epubcheck/releases/download/v5.4.0/epubcheck-5.4.0.zip)）。
- Java 11+：`JAVA_HOME/bin/java`，或 Homebrew `/opt/homebrew/opt/openjdk/bin/java`，或 `PATH` 上的 `java`。

```sh
bash scripts/epubcheck.sh
```

### makensis（Windows 安装器）

`pwsh -File scripts/bundle-windows.ps1` 在 `PATH` 上找到 `makensis` 且存在 `scripts/windows/installer.nsi` 时，会额外生成 NSIS 安装器；否则只生成便携目录与 zip。

### ImageMagick 与 iconutil（重新生成图标）

仅在修改 `crates/app/resources/novel-genius.svg` 后需要：

```sh
bash scripts/generate-icons.sh
```

## 桌面打包产物

### macOS

```sh
bash scripts/bundle-macos.sh
# 已构建 release 时复用：
bash scripts/bundle-macos.sh --no-build
open target/NovelGenius.app
open target/NovelGenius.app --args "/路径/小说.txt"
```

输出 `target/NovelGenius.app`。脚本复制 `crates/app/macos/Info.plist` 和 ICNS 资源，并对 app 执行 ad-hoc 签名，仅用于本机运行。对外分发必须另行实现 Developer ID 签名、公证及发布流程。

### Windows

```powershell
pwsh -File scripts/bundle-windows.ps1
# 已有 release 可复用：
pwsh -File scripts/bundle-windows.ps1 -NoBuild
```

产物：

- `target/NovelGenius-windows/`
- `target/NovelGenius-windows-portable.zip`
- 安装 `makensis` 且有 `scripts/windows/installer.nsi` 时：`target/NovelGenius-Setup.exe`

便携目录包含 `novel-genius.exe`、图标、README 和 LICENSE。运行 `target/NovelGenius-windows/novel-genius.exe [小说.txt]` 启动。

## 数据与文件位置

- 配置与自动恢复目录：macOS `~/Library/Application Support/novel-genius/`，Windows `%APPDATA%\novel-genius\`，其他平台 `~/.config/novel-genius/`（见 [DESIGN §7 持久化格式](DESIGN.md#7-持久化格式)）。
- 自动恢复存档：`recovery-<pid>-<时间戳>-<id>.ngproj`；崩溃后可从恢复文件找回现场。
- 输出目录：CLI 与桌面都要求新的输出目录，拒绝覆盖已有文件；批处理每本书使用独立子目录。
- `reference/`：本机老工具与实书样本，仅本地使用，不纳入提交。

## 卸载

本项目不写系统目录：

- 删除仓库或打包产物（`target/`）。
- 删除配置与恢复目录（见上一节），以及你自己创建的输出目录与 `.ngproj` 存档。
- 外部工具（Calibre、JDK、ImageMagick）按各自方式卸载；本项目不捆绑它们。
