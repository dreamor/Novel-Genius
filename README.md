<p align="center">
  <img src="crates/app/resources/novel-genius-ui.png" width="96" alt="Novel-Genius 图标">
</p>

<h1 align="center">Novel-Genius</h1>

<p align="center">
  面向中文小说的原生桌面编辑器：从文本校对、章节整理到 EPUB / Kindle 成书。
</p>

<p align="center">
  <a href="https://github.com/dreamor/Novel-Genius/actions/workflows/ci.yml"><img src="https://github.com/dreamor/Novel-Genius/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License: Apache-2.0"></a>
  <a href="https://github.com/dreamor/Novel-Genius/releases"><img src="https://img.shields.io/badge/status-under--development-orange.svg" alt="Status"></a>
</p>

> [!NOTE]
> 项目仍在开发中，没有正式发布渠道。核心功能和桌面工作流已实现，但尚未完成与 txtFormat、EasyPub 的全部行为差分，以及双平台输入法、Kindle 真机等外部验收。请勿将其视为已完成的替代品；建议先在书稿副本上试用并核对预览。

**[快速开始](#快速开始)** · **[功能](#功能)** · **[命令行](#命令行)** · **[快捷键](#桌面快捷键)** · **[开发与验证](#开发与验证)** · **[项目状态](#项目状态)** · **[文档](#文档)** · **[已知边界](#已知边界)** · **[贡献](#贡献)**

---

## 功能

- **原生桌面体验**：Rust + GPUI，macOS 使用 Metal / CoreText，Windows 使用 DirectX 11 / DirectWrite，不依赖 WebView。
- **校对与清理**：正则及字面规则、格式整理、错字词对、用户确认的拼音词表；导入规则默认禁用，需明确授权。
- **章节管理**：自动分章、多级目录、重号与缺号诊断、合并拆分、多选、拖拽、重排与重编号。
- **电子书制作**：EPUB2 / EPUB3、文字或图片封面、排版样式、字体子集化、简繁转换、正文插图。
- **Kindle 输出**：通过本机 Calibre 生成 MOBI / MOBI7 / AZW3；EPUB 不需要 Calibre。
- **安全工作流**：源 TXT 只读，输出目录不覆盖，整理可预览和撤销；单本与批处理生成报告和异常清单。

## 界面预览

![Novel-Genius macOS 桌面界面](docs/assets/desktop-overview.png)

截图使用自造 12 章样本（专业模式）。左侧为章节目录，中间为正文，右侧提供校对、规则、章节、书籍、导出、项目、批处理页签与方案预设。

## 平台支持

| 平台 | 当前状态 |
| --- | --- |
| macOS | 桌面开发与打包脚本；本机 arm64 `.app`，ad-hoc 签名仅供本机运行 |
| Windows | 桌面构建与便携打包脚本；DirectX 11 / DirectWrite，支持可选 NSIS 安装器 |
| Linux | 核心库 CI 构建与测试；当前没有 Linux 桌面目标 |

## 快速开始

### 环境要求

- Rust 1.92 或更新版本（锁定依赖 rfd 0.18 要求 1.92），建议使用最新 stable。
- macOS：Xcode Command Line Tools；Windows：MSVC Build Tools。
- 生成 MOBI / AZW3 时另需 [Calibre](https://calibre-ebook.com/download)。

### 从源码运行

```sh
git clone https://github.com/dreamor/Novel-Genius.git
cd Novel-Genius
cargo run --locked -p novel-genius-app
```

也可以直接传入小说或项目：

```sh
cargo run --locked -p novel-genius-app -- "路径/小说.txt"
cargo run --locked -p novel-genius-app -- "路径/项目.ngproj"
```

打开 TXT 后，先选择方案并预览，再执行「自动整理并导出」。输出位置必须是一个尚不存在的目录；`.ngproj` 用于保存和恢复已确认的书籍状态。

### 打包

macOS：

```sh
bash scripts/bundle-macos.sh
open target/NovelGenius.app
```

Windows PowerShell：

```powershell
pwsh -File scripts/bundle-windows.ps1
```

产物路径和安装器说明见 [安装与运行指南](docs/INSTALL.md#桌面打包产物)。这些脚本生成开发产物，不代表已完成签名、公证或正式发布。全部安装路径、可选外部工具与卸载见 [docs/INSTALL.md](docs/INSTALL.md)。

### 桌面快捷键

<!-- AUTO-GENERATED:desktop-shortcuts:start -->
<!-- Source: crates/app/src/main.rs (AppView::key_down and activates) -->

`Cmd` 对应 macOS，`Ctrl` 对应 Windows。

| 快捷键 | 操作 | 生效条件 |
| --- | --- | --- |
| `Cmd/Ctrl+O` | 打开小说 | 应用空闲 |
| `Cmd/Ctrl+S` | 保存项目（编辑态先提交当前章草稿） | 已加载且空闲或编辑态 |
| `Cmd/Ctrl+Shift+S` | 项目另存为 | 已加载且空闲或编辑态 |
| `Cmd/Ctrl+Enter` | 自动整理 | 应用空闲且已加载小说 |
| `Cmd/Ctrl+Shift+Enter` | 自动整理并导出 | 应用空闲且已加载小说 |
| `Cmd/Ctrl+F` | 聚焦查找框（校对面板） | 已加载且空闲 |
| `Cmd/Ctrl+Shift+H` | 聚焦替换框 | 已加载且空闲 |
| `Cmd/Ctrl+G` | 目录跳转并聚焦过滤框（简洁模式下先退出简洁模式） | 已加载且空闲 |
| `F3` / `Shift+F3` | 下一个 / 上一个查找命中（编辑态先提交草稿再重查定位） | 已有查找结果，或编辑态 |
| `Enter`（查找框聚焦） | 执行查找 | 空闲且已加载，输入法组字中除外 |
| `Escape` | 取消重新整理确认 / 清除查找结果 | 有确认弹窗，或有查找结果且非编辑态 |
| `Alt+↑` / `Alt+↓` | 上一章 / 下一章（编辑态先自动提交草稿） | 已加载且空闲或编辑态 |
| `Cmd/Ctrl+C` | 复制阅读区选区 | 非编辑态且有选区 |
| `Cmd/Ctrl+Z` / `Cmd/Ctrl+Shift+Z` | 工作区撤销 / 重做 | 非编辑态、空闲且已加载 |
| `Cmd/Ctrl+点击` / `Shift+点击` | 章节多选切换 / 范围选择 | 目录面板 |
| `Enter` / `Space` | 激活当前聚焦按钮 | 无修饰键且非长按 |

章内编辑与输入框聚焦时，`Cmd/Ctrl+Z`、`Cmd/Ctrl+Shift+Z`、`Cmd/Ctrl+A/C/X/V` 由编辑器或输入框本地处理；工作区撤销、章内撤销、输入框撤销三层互不冲突。

<!-- AUTO-GENERATED:desktop-shortcuts:end -->

## 命令行

`ng-book` 将单个 TXT / `.ngproj` 或多个 TXT 转换为电子书。仅生成 EPUB3，无需外部转换器：

```sh
cargo run --locked --release --bin ng-book -- "小说.txt" target/out \
  --title 书名 --author 作者 --format epub --epub3
```

自动整理并生成 EPUB2 + 双格式 MOBI：

```sh
cargo run --locked --release --bin ng-book -- "小说.txt" target/out \
  --title 书名 --author 作者 --format mobi --auto
```

默认生成 `book.txt`、`book.epub` 和 `report.json`；选择 Kindle 格式时还需要 Calibre。完整的单本、批处理、规则导入和项目参数见 [CLI 参考](docs/CLI.md)，也可以运行：

```sh
cargo run --locked -p novel-genius-core --bin ng-book -- --help
```

## 架构

```text
crates/core/    novel-genius-core：纯 Rust 业务核心，零 UI 依赖，跨平台
crates/app/     novel-genius：GPUI 桌面程序
gpui-probe/     独立性能与 IME 探针（含 vendored GPUI 补丁，非 workspace 成员）
patches/        Arke 补丁序列归档
docs/           设计、安装、CLI、维护、排障、状态与历史档案
scripts/        打包、图标与 EPUBCheck 脚本
```

技术选型、模块职责、统一文档模型与持久化格式见 [架构设计](docs/DESIGN.md)。

## 开发与验证

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

默认测试不依赖私人书稿或外部转换器。`ignored` 标记的实书、Calibre、EPUBCheck 和性能测试必须显式提供本地资料及工具，缺件不计为通过。详见 [贡献指南](CONTRIBUTING.md) 和 [测试与外部工具](docs/RUNBOOK.md#测试与外部工具)。

## 项目状态

项目处于开发期。核心库（规则、文档、章节、EPUB/Kindle、项目、批处理）与桌面工作流已有自动化测试覆盖；外部验收（双平台 IME 完整输入链、Kindle 真机、macOS Developer ID 签名与公证、大规模真实书稿兼容性、老工具完整行为差分）尚未闭合，如实标为待验证。

当前完成度、每项功能的验收要求与已知限制见 [STATUS.md](docs/STATUS.md)；所有变更记录见 [CHANGELOG.md](CHANGELOG.md)。

## 文档

| 文档 | 内容 |
| --- | --- |
| [架构设计](docs/DESIGN.md) | 技术选型、性能基线、跨平台与中文 IME、模块架构、统一文档模型、持久化格式 |
| [安装与运行](docs/INSTALL.md) | 环境要求、源码构建、桌面运行、CLI 使用、可选外部工具、打包产物、数据位置 |
| [CLI 参考](docs/CLI.md) | `ng-book` 命令、选项、示例、输出与安全边界 |
| [运行维护手册](docs/RUNBOOK.md) | 构建命令、测试与外部工具、CI、发布前核对与回退 |
| [故障排查](docs/TROUBLESHOOTING.md) | 现象 → 原因 → 修复，覆盖构建、导出、EPUB、规则导入、批处理与测试门控 |
| [当前完成度与开发待办](docs/STATUS.md) | 统一维护的当前状态清单：验收要求、已有测试、尚未验证的环境与修复版本 |
| [历史档案](docs/history/README.md) | 工程迭代记录、完成度差距分析与 Kindle 转换器评估（历史证据，非当前结论） |
| [老工具功能规格](docs/reference/txtformat-easypub.md) | txtFormat V2.10 与 EasyPub v1.50 的事实性规格与兼容线索 |
| [贡献指南](CONTRIBUTING.md) | 开发流程、命令与检查、代码/提交/文档约定、PR 清单 |
| [安全策略](SECURITY.md) | 支持版本、漏洞报告渠道与已知安全注意 |
| [无障碍声明](ACCESSIBILITY.md) | 无障碍承诺、支持环境、已知限制与障碍反馈渠道 |
| [更新日志](CHANGELOG.md) | 变更记录（Keep a Changelog） |
| [第三方声明](THIRD_PARTY_NOTICES.md) | GPUI 补丁、上游依赖与外部工具的许可证边界 |

## 已知边界

- 自动整理不等于无损校对。重号、空章、低置信度标题和拼音转换仍需人工复核。
- 简繁转换以字级映射和保守词组消歧为主，不承诺达到 OpenCC 的语境处理能力。
- EPUB 回读与 Kindle 容器检查不能替代 EPUBCheck 或设备阅读验收。
- macOS 分发仍需 Developer ID 签名与公证；Windows NSIS 安装器需要本机安装 `makensis` 后验证。

## 贡献

欢迎提交缺陷修复、测试和文档改进。开始修改前请阅读 [贡献指南](CONTRIBUTING.md)，并遵守 [行为准则](.github/CODE_OF_CONDUCT.md)。安全问题请按 [安全策略](SECURITY.md) 私下报告，不要通过公开 Issue 提交。

## 许可证

自有代码使用 [Apache License 2.0](LICENSE)。GPUI 补丁、上游依赖和外部工具的边界见 [第三方声明](THIRD_PARTY_NOTICES.md)。Calibre 由用户自备，不随仓库分发；txtFormat 与 EasyPub 仅作为行为对标对象。
