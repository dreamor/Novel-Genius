# Novel-Genius

> 面向中文小说的原生桌面编辑器项目，目标是整合 txtFormat 的校对清洗与 EasyPub 的分章、排版和成书功能。

目前提供 Rust 核心库和独立 GPUI 探针，**尚非可发布的完整编辑器**。见 [开发规划](docs/03-架构设计与开发规划.md) 和 [正确性审查与回归验证](docs/07-正确性审查与回归验证.md)。

- 目标平台：**Windows + macOS**。MOBI/AZW3 为核心交付，简繁转换延后。
- **Rust + GPUI（`gpui-pre 0.3.14`）**：Windows 使用 DirectX 11 / DirectWrite，macOS 使用 Metal / CoreText。
- **Windows 中文输入法方案**：采用 [Arke](https://github.com/Koimsurai/Arke) 在 `third_party/` 中维护的 `gpui-pre` / `gpui-pre-windows` 补丁副本（含 `0039-ime-position`、`0063-composition-keeps-its-field` 等补丁），已实测微软拼音组字、候选窗定位、上屏、退格、光标移动、快捷键全链路可用。

![GPUI 探针中文搜索高亮实测](docs/assets/gpui-search-demo.png)

*上图：423.5 万字（12.25 MB）小说样本下，输入中文关键字「李长乐」回车，命中 21,159 处，扫描 + 高亮计算约 52 ms，虚拟滚动高亮渲染稳定。*

---

## TXT 成书（命令行）

使用 Rust 1.88+ 与本机 C 工具链。在仓库根执行，输出目录必须尚不存在。只生成 EPUB2 不需要安装 Calibre：

```sh
cargo run --locked --release --bin ng-book -- crates/core/tests/fixtures/txtformat/input.txt target/epub-demo --title 试灯 --format epub
```

安装 Calibre 并确保能启动 `ebook-convert` 后，省略 `--format` 默认生成 EPUB2 和双格式 MOBI；`--format all` 另生成旧版 MOBI 与独立 AZW3。程序不对 TXT 做广告删除或自动校对。详见 [TXT 成书与回归](docs/10-TXT成书与回归.md)。

## 桌面应用（M2 原型）

```sh
cargo run -p novel-genius-app -- "路径/小说.txt"
```

GPUI 窗口：左侧章节列表、中间正文浏览、右侧书名/作者（中文输入法）与输出格式，点击“制作电子书”在后台导出 EPUB/MOBI。详见 [桌面应用 M2 原型](docs/11-桌面应用M2原型.md)。

## 仓库目录结构

```text
.
├── crates/core/                # 校对、编码、规则、事务、分章、EPUB/Kindle 及测试
├── crates/app/                 # GPUI 桌面应用（M2 原型）：章节导航 + 元数据 + 成书
├── gpui-probe/                 # GPUI + IME + 大文本性能验证探针（独立 Cargo 工程）
│   ├── src/main.rs             # ImeSearchBox（EntityInputHandler）、自定义 BoxTextElement、基准测试
│   └── vendor/                 # 从 Arke third_party 原样复制的 gpui-pre 与 gpui-pre-windows（0.3.14 + 补丁）
├── docs/                       # 调研报告、IME 接入指南、后续架构与开发规划
│   ├── 01-技术选型与调研报告.md
│   ├── 02-GPUI中文输入法接入指南.md
│   ├── 03-架构设计与开发规划.md
│   ├── 04-macOS跨平台可行性验证.md
│   ├── 05-老工具兼容规格.md
│   ├── 06-EasyPub深度分析.md
│   ├── 07-正确性审查与回归验证.md
│   ├── 08-Windows黑盒对照操作.md
│   ├── 09-格式整理与Kindle验证.md
│   ├── 10-TXT成书与回归.md
│   ├── 11-桌面应用M2原型.md
│   └── assets/
├── patches/                    # Arke 针对 gpui-pre 0.3.14 / gpui-pre-windows 0.3.14 的完整补丁序列归档
└── THIRD_PARTY_NOTICES.md      # 第三方组件与许可证说明
```

> 注：非 GPUI 方案（Tauri 2 / WebView2）的探针代码已按决策从仓库中移除；选型阶段保留的对比实测数据已完整记录在 [`docs/01-技术选型与调研报告.md`](docs/01-技术选型与调研报告.md)。

---

## 快速构建与运行（gpui-probe）

环境要求：

- Windows 10 / 11（x64）
- Rust stable（`gpui-pre 0.3.14` 需要较新版本工具链，当前使用 **1.101.0**；安装 `rustup` 后执行 `rustup update stable`）
- MSVC 构建工具（Visual Studio Build Tools，含 Windows SDK；默认工具链为 `x86_64-pc-windows-msvc`）

构建与运行：

```bash
cd gpui-probe
cargo build --release

# 直接运行（默认加载探针内置的小说路径，也可在命令行后传入任意 .txt 文件路径）
./target/release/gpui-probe.exe

# 指定要分析的小说文件（UTF-8）
./target/release/gpui-probe.exe "D:\path\to\你的小说.txt"
```

命令行参数：

| 参数 | 说明 |
| --- | --- |
| `<文件.txt>` | 指定加载的小说文本（位置参数，传给程序的第一个非 `--` 参数） |
| `--ime-selftest` | 自动执行 6 项中文 IME 协议自检，结果写入当前目录 `ime_selftest.json` |
| `--auto-bench` | 自动执行滚动帧率、全文正则搜索、输入延迟基准测试，写入 `report.json` 后退出 |

探针操作说明：

- 点击白色输入框（出现蓝色聚焦边框与光标），可用微软拼音等中文输入法直接打字组字；
- 组字时拼音带下划线，候选窗跟随拼音位置；`Space` 或数字键上屏，`Esc` 取消组字；
- 支持鼠标单击移动光标、双击选词、拖拽选区，以及 `Backspace`、`Delete`、`←/→`、`Home/End`、`Ctrl+A/C/X/V`；
- 按 `Enter` 或点击「查找并高亮」按钮执行全文搜索（支持 PCRE2 正则）。

---

## 为什么选 GPUI 而不是 Tauri？

一句话结论（详细证据与对比数据见 [文档 01](docs/01-技术选型与调研报告.md)）：

1. **原软件用户最大的痛点是“慢”**。GPUI 在 423.5 万字样本上滚动平均帧间隔约 **4.15 ms（≈240 fps）**、输入延迟平均 **≈4 ms**、单进程常驻内存约 **80–95 MB**；而 Tauri 的 HTML/DOM 渲染与 WebView2 进程树内存（约 200–330 MB）天然更重。
2. **本机实测 Tauri WebView2 环境不可靠**：出现 `CreateCoreWebView2Controller` COM 回调无限挂起，以及 WebView2 Runtime 142 在 `msedge.dll` 内 `0xc0000005` 崩溃。
3. **官方 GPUI 唯一短板是 Windows 中文输入法候选窗定位**，而 Arke 已经用一组补丁把这个问题趟平；`vendor/` 中的 `gpui-pre` 与 `gpui-pre-windows` 沿用 **Apache-2.0** 许可证，可商用集成。

---

## 许可证与第三方声明

- 本项目自有代码采用 **Apache-2.0**（见 `LICENSE`）。
- `gpui-probe/vendor/` 内的 `gpui-pre`、`gpui-pre-windows` 来自 Zed Industries 的 GPUI（Apache-2.0）并叠加 Arke 维护的补丁副本；按照 Arke 仓库 `third_party/README.md` 的明确声明，这些补丁副本保留原包的 `LICENSE-APACHE`（Apache-2.0）。详情见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) 与 [`patches/UPSTREAM_THIRD_PARTY_README.md`](patches/UPSTREAM_THIRD_PARTY_README.md)。
- 注意：Arke **主程序自身代码**（其仓库 `crates/` 目录）采用 **AGPL-3.0**。本项目只复用其 `third_party/` 下的 Apache-2.0 GPUI 补丁副本、参考其 IME 设计思路，**不复制 Arke 主程序的 AGPL 源码**。后续开发请保持这一边界。
