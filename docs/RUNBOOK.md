# 运行维护手册

[文档中心](README.md) · [项目首页](../README.md) · [CLI 参考](CLI.md)

本项目是本地桌面应用和 CLI，不是网络服务。运行检查围绕本机构建、书籍导出和产物回退；不存在服务端健康检查、指标接口或线上回滚流程。

## 构建与开发命令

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

## 测试与外部工具

默认流程：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

所有 `ignored` / 实物门控测试都需要用户主动提供本地样本或工具。运行测试后检查实际执行与跳过数量，缺件或环境错误不算验证通过，也不能只引用历史测试数量。

<!-- AUTO-GENERATED:test-environment:start -->
<!-- Sources: crates/core/src/, crates/core/tests/, scripts/epubcheck.sh -->

| 变量 | 是否必需 | 用途 |
| --- | --- | --- |
| `NOVEL_GENIUS_REFERENCE_TXT` | 对应实书 `ignored` 测试必需 | 指定本地实书样本；只读，不把私人书稿纳入提交 |
| `NOVEL_GENIUS_EBOOK_CONVERT` | Calibre `ignored` 测试必需 | 指向可信的本机 Calibre `ebook-convert` |
| `NOVEL_GENIUS_EPUBCHECK_JAR` | EPUBCheck `ignored` 测试必需 | 指向 `epubcheck.jar`；脚本缺省读取 `target/tools/epubcheck-5.4.0/epubcheck.jar` |
| `JAVA_HOME` | 可选 | 为 EPUBCheck 指定 Java 11+；未设置时尝试 Homebrew OpenJDK 或 `PATH` |

<!-- AUTO-GENERATED:test-environment:end -->

性能门控示例：

```sh
NOVEL_GENIUS_REFERENCE_TXT="$PWD/reference/样本.txt" \
  cargo test --locked --release -p novel-genius-core --test perf -- --ignored --nocapture
```

Calibre 与实书补测：

```sh
NOVEL_GENIUS_REFERENCE_TXT="$PWD/reference/样本.txt" \
NOVEL_GENIUS_EBOOK_CONVERT=/path/to/ebook-convert \
  cargo test --locked --release -p novel-genius-core --test book_export -- --include-ignored
```

EPUBCheck 自造样本：

```sh
# 下载并解压 EPUBCheck 到 target/tools/epubcheck-5.4.0/，或以变量指定 jar。
bash scripts/epubcheck.sh
```

```sh
NOVEL_GENIUS_EPUBCHECK_JAR=/path/to/epubcheck.jar \
  cargo test --locked -p novel-genius-core --test epubcheck -- --ignored --nocapture
```

`reference/` 和生成的外部工具仅用于本机验证；请不要上传这些文件。EPUBCheck 脚本只使用自造样本，不受实书变量控制。

## 桌面打包

### macOS

```sh
bash scripts/bundle-macos.sh
# 已构建 release 时复用：
bash scripts/bundle-macos.sh --no-build
open target/NovelGenius.app
open target/NovelGenius.app --args "/路径/小说.txt"
```

输出 `target/NovelGenius.app`。脚本复制 `crates/app/macos/Info.plist` 和 ICNS 资源，并对 app 执行 ad-hoc 签名，仅用于本机运行。对外分发必须另行实现 Developer ID 签名、公证及发布流程，不能把此产物称作正式已签名版本。

### Windows

在 Windows PowerShell 中运行：

```powershell
pwsh -File scripts/bundle-windows.ps1
# 已有 release 可复用：
pwsh -File scripts/bundle-windows.ps1 -NoBuild
```

产物：

- `target/NovelGenius-windows/`
- `target/NovelGenius-windows-portable.zip`
- 安装 `makensis` 且有 `scripts/windows/installer.nsi` 时：`target/NovelGenius-Setup.exe`

便携目录包含 `novel-genius.exe`、图标、README 和 LICENSE。运行 `target/NovelGenius-windows/novel-genius.exe [小说.txt]` 启动。`makensis` 失败时，若便携 zip 已生成可使用；安装和卸载行为仍需单独验收。

### 图标

`crates/app/resources/novel-genius.svg` 是图标源。修改 SVG 后需要重新生成资源：

```sh
bash scripts/generate-icons.sh
```

需要 ImageMagick 和 macOS `iconutil`。生成目标为 `novel-genius-ui.png`、`novel-genius.icns`、`novel-genius.ico`。这不是日常开发的前置步骤，不要在未修改源 SVG 时机械重写二进制资源。

## CI 与验收

| GitHub Actions 作业 | 触发 | 当前范围 |
| --- | --- | --- |
| `core-cross` | push main、PR、手动 | Ubuntu / Windows 核心库 clippy 与测试 |
| `desktop-windows` | push main、PR、手动 | Windows 桌面 app 构建 + 无头单元测试（UTF-16/IME 状态机/预览版本/统计/路径解析等，不依赖真实窗口） |
| `desktop-macos` | 仅手动 | fmt、clippy、workspace 测试与 macOS 打包 |

CI 使用 SHA-256 仓库的手动 `git fetch` / `FETCH_HEAD` 检出。不要因为 checkout 步骤不同而改回 `actions/checkout` 默认 SHA-1 初始化；如需调试，先确认仓库对象格式和 PR 合并引用。CI 不运行需要实物或外部工具的门控 `ignored` 测试，不等于完成 GUI、真机或完整兼容性验收。

打包前的本地检查：

```sh
cargo test --workspace --locked
bash scripts/bundle-macos.sh
```

在 Windows 上使用适当的 PowerShell 打包命令。没有运行对应平台或门控测试时，明确报告未验证项。

## 故障排查

### 构建失败或 Rust 版本不支持

确认 `cargo --version`，并检查 workspace 与 GPUI 补丁要求的工具链差异。`Cargo.toml` 中的 `rust-version = "1.88"` 是最低版本；上游依赖的实际要求可能更新。记录编译器版本和原始错误，不通过放宽 lint 或跳过应用构建来掩盖问题。

### MOBI / AZW3 导出失败

EPUB 模式不需要 Calibre；检查输出目录和错误信息。Kindle 输出必须安装 Calibre，或通过 CLI `--converter` 指定 `ebook-convert`。未安装 / 路径无效时，已生成 EPUB 仍应保留，重新导出需要新的输出目录。不要仅根据文件扩展名判断容器版本；使用容器检查。

### 输出目录或项目文件已存在

选择新的目录或文件路径。输出写入使用拒绝覆盖策略，批量每本书也使用独立新子目录。不要删除原始 TXT 或将导出位置设为书稿所在原目录。

### EPUBCheck 无法运行

确认 `NOVEL_GENIUS_EPUBCHECK_JAR` 正确指向 `epubcheck.jar`，并检查 `JAVA_HOME/bin/java` 或 `PATH` 的 Java 版本。EPUBCheck 需要 Java 11+。脚本生成的 `target/epubcheck-run/` 是可删除的中间产物，EPUBCheck 错误需要报告对应 EPUB 和日志，不把 EPUB 回读验证当成它。

### 图标 / 界面 / IME 行为异常

检查 `crates/app` 的目标平台代码和资源，不在不同平台之间硬编码窗口行为。文字或按钮截图只能证明静态显示，IME 候选、文件对话框、鼠标 / 拖放和快捷键仍需实际交互。意外退出收集终端日志与崩溃信息，不上传私人书稿。

### 需要回退一次导出

使用新的输出目录重新导出；回顾 `report.json` 和自动保存项目，先保存副本再修改。原始 TXT 没有内容修改路径，已有输出也不能覆盖。回退代码通过 Git 历史选择目标提交，不直接删除用户书稿、项目或旧输出。Git 工作区变更必须先区分任务内改动与用户 / 其他 agent 的改动。
