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
</p>

> [!NOTE]
> 项目仍在开发中。核心功能和桌面工作流已实现，但尚未完成与 txtFormat、EasyPub 的全部行为差分，以及双平台输入法、Kindle 真机等外部验收。请勿将其视为已完成的替代品；建议先在书稿副本上试用并核对预览。

## 功能

- **原生桌面体验**：Rust + GPUI，macOS 使用 Metal / CoreText，Windows 使用 DirectX 11 / DirectWrite，不依赖 WebView。
- **校对与清理**：正则及字面规则、格式整理、错字词对、用户确认的拼音词表；导入规则默认禁用，需明确授权。
- **章节管理**：自动分章、多级目录、重号与缺号诊断、合并拆分、多选、拖拽、重排与重编号。
- **电子书制作**：EPUB2 / EPUB3、文字或图片封面、排版样式、字体子集化、简繁转换、正文插图。
- **Kindle 输出**：通过本机 Calibre 生成 MOBI / MOBI7 / AZW3；EPUB 不需要 Calibre。
- **安全工作流**：源 TXT 只读，输出目录不覆盖，整理可预览和撤销；单本与批处理生成报告和异常清单。

## 界面预览

![Novel-Genius macOS 桌面界面](docs/assets/desktop-overview.png)

截图使用自造空白样本。左侧为章节目录，中间为正文，右侧依次提供校对、规则、章节、书籍、导出、项目和批处理。

## 平台支持

| 平台 | 当前状态 |
| --- | --- |
| macOS | 桌面开发与打包脚本；本机 arm64 `.app`，ad-hoc 签名仅供本机运行 |
| Windows | 桌面构建与便携打包脚本；DirectX 11 / DirectWrite，支持可选 NSIS 安装器 |
| Linux | 核心库 CI 构建与测试；当前没有 Linux 桌面目标 |

## 快速开始

### 环境要求

- Rust 1.88 或更新版本，建议使用最新 stable。
- macOS：Xcode Command Line Tools；Windows：MSVC Build Tools。
- 生成 MOBI / AZW3 时另需 [Calibre](https://calibre-ebook.com/download)。

克隆并启动桌面应用：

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

产物路径和安装器说明见 [运行维护手册](docs/RUNBOOK.md#桌面打包)。这些脚本生成开发产物，不代表已完成签名、公证或正式发布。

## 命令行

仅生成 EPUB3，无需外部转换器：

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

## 开发与验证

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

默认测试不依赖私人书稿或外部转换器。`ignored` 标记的实书、Calibre、EPUBCheck 和性能测试必须显式提供本地资料及工具，缺件不计为通过。详见 [贡献指南](CONTRIBUTING.md) 和 [测试与外部工具](docs/RUNBOOK.md#测试与外部工具)。

## 文档

| 文档 | 用途 |
| --- | --- |
| [文档中心](docs/README.md) | 当前参考、历史报告和维护文档总索引 |
| [CLI 参考](docs/CLI.md) | `ng-book` 命令、选项、示例及安全边界 |
| [运行维护手册](docs/RUNBOOK.md) | 环境、测试、打包、CI 与故障排查 |
| [架构文档](docs/01-架构文档.md) | 技术选型、模块架构、中文 IME、文档事务 |
| [当前完成度与开发待办](docs/06-当前完成度与开发待办.md) | 每项功能的当前状态、验收要求、已有测试与尚未验证的环境 |
| [工程分析与后续规划](docs/02-工程分析与后续规划.md) | 实现状态、历史实测、兼容性缺口与验收路线 |

## 已知边界

- 自动整理不等于无损校对。重号、空章、低置信度标题和拼音转换仍需人工复核。
- 简繁转换以字级映射和保守词组消歧为主，不承诺达到 OpenCC 的语境处理能力。
- EPUB 回读与 Kindle 容器检查不能替代 EPUBCheck 或设备阅读验收。
- macOS 分发仍需 Developer ID 签名与公证；Windows NSIS 安装器需要本机安装 `makensis` 后验证。
- `reference/` 中的私人书稿、老工具与实物对照资料仅保留在本机，不提交、不上传。

## 贡献

欢迎提交缺陷修复、测试和文档改进。开始修改前请阅读 [贡献指南](CONTRIBUTING.md)，并确保新行为有测试，文档只记录实际存在的命令和验证结果。

## 许可证

自有代码使用 [Apache License 2.0](LICENSE)。GPUI 补丁、上游依赖和外部工具的边界见 [第三方声明](THIRD_PARTY_NOTICES.md)。Calibre 由用户自备，不随仓库分发；txtFormat 与 EasyPub 仅作为行为对标对象。
