# 贡献指南

[项目首页](README.md) · [安装与运行](docs/INSTALL.md) · [运行维护](docs/RUNBOOK.md) · [Apache-2.0](LICENSE)

感谢为 Novel-Genius 提交缺陷修复、测试、文档或兼容性验证。本项目的目标不是只让界面运行，而是在不丢正文、不越权修改和可复核的前提下整理并导出中文小说。

## 开发工作流

1. 从问题或可复现的行为开始，阅读相关核心逻辑、测试及现有文档。历史档案中的测试数量和待办项不代表当前基线。
2. 从 `main` 切出新分支：`git switch -c fix/<short-desc>`。
3. 先写回归测试，再修改使意外行为或缺字、错误分章可复现的问题。涉及公式、正则、编码和换行时覆盖有效输入与反例。
4. 运行 `cargo fmt --all`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`。
5. 将命令、环境变量与文档同代码一起更新（见 [文档要求](#文档要求)）。
6. 提交后推送分支并开 PR；PR 合并后删除分支。

### 前置条件

- Rust 1.88 或更新版本，建议使用最新 stable。GPUI 补丁可能要求比 workspace 最低版本更高的 stable，按实际编译错误升级工具链。
- macOS：Xcode Command Line Tools 及可用 Metal 工具链。
- Windows：MSVC Build Tools。
- 可选外部工具：[Calibre](https://calibre-ebook.com/download)、Java 11+ 与 EPUBCheck、`makensis`（Windows 安装器）、ImageMagick（重建图标）。EPUB 开发不需要这些工具。

```sh
rustup --version
cargo --version
cargo build --locked --workspace
```

完整安装路径与外部工具配置见 [安装与运行指南](docs/INSTALL.md)。

### 工作区布局

```text
crates/core/    跨平台核心：规则、文档、章节、EPUB/Kindle、项目、批处理与 ng-book
crates/app/     GPUI 桌面：窗口、面板、编辑、桌面工作流与资源
gpui-probe/     独立探针和 vendored GPUI 补丁；不是 workspace 成员
patches/        GPUI 补丁序列归档
docs/           文档（DESIGN、CLI、INSTALL、RUNBOOK、TROUBLESHOOTING、STATUS、history、reference）
scripts/        打包、图标和 EPUBCheck 脚本
reference/      本地老工具与实书样本（gitignored，仅本机使用）
```

不要移动 `gpui-probe` 或改变其独立 `Cargo.lock` / patch 边界，除非任务明确涉及该探针。

## 可用命令

<!-- AUTO-GENERATED:commands:start -->
<!-- Sources: Cargo.toml, crates/*/Cargo.toml, scripts/, .github/workflows/ci.yml -->

| 命令 | 用途 |
| --- | --- |
| `cargo run -p novel-genius-app` | 启动当前平台的桌面开发版本 |
| `cargo run --locked --release --bin ng-book -- <输入> <输出目录>` | 使用锁文件构建并运行 CLI 成书流程 |
| `cargo build --locked --workspace` | 构建 workspace 中的核心和桌面目标 |
| `cargo fmt --all --check` | 检查整个工作区的 Rust 格式 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | 检查当前工具链可用目标，警告视为错误 |
| `cargo test --workspace --locked` | 运行默认 workspace 测试；门控 `ignored` 测试仍跳过 |
| `bash scripts/bundle-macos.sh [--no-build]` | 构建或复用 release，生成并 ad-hoc 签名 `target/NovelGenius.app` |
| `pwsh -File scripts/bundle-windows.ps1 [-NoBuild]` | Windows 便携目录和 zip；存在 `makensis` 时另生成 NSIS 安装器 |
| `bash scripts/generate-icons.sh` | 用 ImageMagick 和 `iconutil` 从 SVG 重建 UI PNG、ICNS、ICO |
| `bash scripts/epubcheck.sh` | 用自造样本校验 EPUB2 / EPUB3；需要 Java 11+ 和 EPUBCheck jar |
| `gh workflow run CI` | 手动运行 CI；这是唯一包含 `desktop-macos` 的触发入口 |

<!-- AUTO-GENERATED:commands:end -->

### 环境变量

<!-- AUTO-GENERATED:env:start -->
<!-- Sources: crates/core/src/, crates/core/tests/, crates/app/src/, scripts/, .github/workflows/ci.yml -->

| 变量 | 是否必需 | 用途 |
| --- | --- | --- |
| `NOVEL_GENIUS_REFERENCE_TXT` | 对应实书 `ignored` 测试必需 | 指定本地实书样本；只读，不把私人书稿纳入提交 |
| `NOVEL_GENIUS_EBOOK_CONVERT` | Calibre `ignored` 测试必需 | 指向可信的本机 Calibre `ebook-convert` |
| `NOVEL_GENIUS_EPUBCHECK_JAR` | EPUBCheck `ignored` 测试必需 | 指向 `epubcheck.jar`；脚本缺省读取 `target/tools/epubcheck-5.4.0/epubcheck.jar` |
| `JAVA_HOME` | 可选 | 为 EPUBCheck 指定 Java 11+；未设置时尝试 Homebrew OpenJDK 或 `PATH` |

<!-- AUTO-GENERATED:env:end -->

其余环境变量（`HOME`、`USERPROFILE`、`APPDATA`、`PATH`、`ProgramFiles`）由系统提供，程序只用于定位配置目录与外部工具。

## 测试与检查

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

其他常用命令：

| 用途 | 命令 |
| --- | --- |
| 只跑核心库测试 | `cargo test --locked -p novel-genius-core` |
| 只跑桌面无头测试 | `cargo test --locked -p novel-genius-app` |
| 运行 CLI 帮助 | `cargo run --locked -p novel-genius-core --bin ng-book -- --help` |
| 检查 custreg 编译失败条数 | `cargo run --locked --example import_check -- <custreg.txt>` |

需要文本索引、正则规则或换行相关修改时，测试应验证未修改正文保持不变。修改 GUI 时，至少检查按钮操作、原生对话框、IME、多行编辑和未加载 / 忙碌 / 完成 / 失败状态；桌面无头测试（`crates/app/src/interaction_tests.rs`，gpui `test-support` 下的 `TestAppContext`）覆盖用户操作链的最终状态，但不能替代真实窗口人工检查。

门控 `ignored` 测试默认被跳过。显式运行后必须检查统计，不能把输出中的“跳过”计为通过。环境变量和命令见 [运行维护手册 · 测试与外部工具](docs/RUNBOOK.md#测试与外部工具)。

## 代码与提交约定

- 尽量在 `crates/core` 实现可测试的业务逻辑，UI 只负责输入、预览和呈现，避免复制同一规则。
- 提交保持聚焦，避免把业务功能、格式化与大范围重排混在一处；提交信息简短，说明实际变更。
- 新增 / 修改解析规则、章节操作、压缩或外部转换逻辑时，说明无授权变更、拒绝覆盖和失败处理的行为。
- 新行为必须有测试；未实际运行的平台、设备或外部工具如实标为未验证。
- 不得在 `gpui-probe/vendor/` 混入 Arke 主程序的 AGPL 代码（见 [第三方声明](THIRD_PARTY_NOTICES.md)）。

## 文档要求

- 用户可见变更更新 [README](README.md) 或相关文档；移动 CLI 或打包细节时同步文档索引。
- 更新 `AUTO-GENERATED` 标记区时，先核对并注明事实源，保留区外手写内容。
- 不把历史实测测试数量当作当前总数，不宣称真机 / 签名 / 服务商未实际运行的验证。
- 使用路径占位符，不加入本地绝对路径、账号信息、可恢复的小说正文、密钥或 `reference/` 内容。
- 文档的权威选项来自 `ng-book.rs` 的 `USAGE`，命令和 CI 以脚本 / workflow 为准；新增文档需登记到 [README 文档表](README.md#文档)。
- 文档变更至少检查所有相对链接、图片和 `git diff --check`；只是文档时不需虚构代码测试结果。

## PR 与提交前清单

- [ ] `cargo fmt --all` 无差异
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings` 通过
- [ ] `cargo test --workspace --locked` 通过；新行为有测试
- [ ] 相关 README / `docs/` 已更新（含状态与命令表）
- [ ] CHANGELOG 的 `[Unreleased]` 已补条目（对外行为变更）
- [ ] 无私人书稿、`reference/` 内容、密钥、本地绝对路径或调试输出
- [ ] 行为边界变更已说明无授权不修改正文、拒绝覆盖与失败处理

## 行为边界

本仓库不附带 txtFormat / EasyPub 二进制、专有样式或受版权保护的书稿。兼容性证据只使用本机 `reference/`，公开样本使用自造脏文本。第三方代码必须保留原许可证；不得把 `target/`、`reference/`、数据库、项目恢复数据或私人导出文件加入提交，也不要用二进制、截图或日志绕过该边界。完整边界见 [第三方声明](THIRD_PARTY_NOTICES.md)。

## 行为准则与安全

- 参与本项目即表示同意遵守 [行为准则](.github/CODE_OF_CONDUCT.md)。
- 安全问题请私下报告，**不要**通过公开 Issue 提交，见 [SECURITY.md](SECURITY.md)。
