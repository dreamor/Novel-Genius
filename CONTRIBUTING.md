# 贡献指南

[项目首页](README.md) · [文档中心](docs/README.md) · [Apache-2.0](LICENSE)

感谢为 Novel-Genius 提交缺陷修复、测试、文档或兼容性验证。本项目的目标不是只让界面运行，而是在不丢正文、不越权修改和可复核的前提下整理并导出中文小说。

## 开始开发

### 前置条件

- Rust 1.88 或更新版本，建议使用最新 stable。GPUI 补丁可能要求比 workspace 最低版本更高的 stable，按实际编译错误升级工具链。
- macOS：Xcode Command Line Tools 及可用 Metal 工具链。
- Windows：MSVC Build Tools。
- 可选外部工具：[Calibre](https://calibre-ebook.com/download)、Java 11+ 与 EPUBCheck、`makensis`（Windows 安装器）。EPUB 开发不需要这些工具。

确认环境并构建：

```sh
rustup --version
cargo --version
cargo build --locked --workspace
```

### 工作区布局

```text
crates/core/    跨平台核心：规则、文档、章节、EPUB/Kindle、项目、批处理与 ng-book
crates/app/     GPUI 桌面：窗口、面板、编辑、桌面工作流与资源
gpui-probe/     独立探针和 vendored GPUI 补丁；不是 workspace 成员
patches/        GPUI 补丁序列归档
docs/           当前参考、架构与历史记录
scripts/        打包、图标和 EPUBCheck 脚本
```

不要移动 `gpui-probe` 或改变其独立 `Cargo.lock` / patch 边界，除非任务明确涉及该探针。

## 开发流程

1. 从问题或可复现的行为开始，阅读相关核心逻辑、测试及现有文档。历史报告中的测试数量和待办项不代表当前基线。
2. 尽量在 `crates/core` 实现可测试的业务逻辑，UI 只负责输入、预览和呈现，避免复制同一规则。
3. 先写回归测试，再修改使意外行为或缺字、错误分章可复现的问题。涉及公式、正则、编码和换行时覆盖有效输入与反例。
4. 提交前运行默认检查。新增或未运行的外部工具、设备或门控测试必须如实保留为未验证。
5. 将命令、环境变量和文档与代码一起更新。文档的权威选项来自 `ng-book.rs` 的 `USAGE`，命令和 CI 以脚本 / workflow 为准。

## 测试与检查

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

其他常用命令：

| 用途 | 命令 |
| --- | --- |
| 快速应用特定核心测试 | `cargo test --locked -p novel-genius-core` |
| 运行 CLI 帮助 | `cargo run --locked -p novel-genius-core --bin ng-book -- --help` |
| 启动桌面 | `cargo run --locked -p novel-genius-app` |
| 构建 macOS 应用 | `bash scripts/bundle-macos.sh` |
| 构建 Windows 便携版本 | `pwsh -File scripts/bundle-windows.ps1` |

需要文本索引、正则规则或换行相关修改时，测试应验证未修改正文保持不变。修改 GUI 时，至少检查按钮操作、原生对话框、IME、多行编辑和未加载 / 忙碌 / 完成 / 失败状态；自动化逻辑通过不能替代这些人工检查。

门控 `ignored` 测试默认被跳过。显式运行后必须检查统计，不能把输出中的“跳过”计为通过。环境变量和命令见 [运行维护手册](docs/RUNBOOK.md#测试与外部工具)。

## 文档要求

- 用户可见变更更新 [README](README.md) 或相关文档；移动 CLI 或打包细节时同步文档索引。
- 不把历史实测测试数量当作当前总数，不宣称真机 / 签名 / 服务商未实际运行的验证。
- 更新 `AUTO-GENERATED` 标记区时，先核对并注明事实源，保留区外手写内容。
- 使用路径占位符，不加入本地绝对路径、账号信息、可恢复的小说正文、密钥或 `reference/` 内容。

## 提交与 Pull Request

- 保持提交聚焦，避免把业务功能、格式化和大范围重排混在一处。
- 提交信息简短，说明实际变更；PR 描述包含用途、主要代码路径、已执行的测试和未验证平台。
- 不把 `target/`、`reference/`、数据库、叙事脚本、项目恢复数据或私人导出文件加入提交；也不要用二进制、截图或日志绕过该边界。
- 新增 / 修改解析规则、章节操作、压缩或外部转换逻辑时，说明无授权变更、拒绝覆盖和失败处理的行为。
- 文档变更至少检查所有相对链接、图片和 `git diff --check`；如果只是文档，不需要为了汇报而虚构代码测试结果。

## 行为边界

本仓库不附带 txtFormat / EasyPub 二进制、专有样式或受版权保护的书稿。兼容性证据只使用本机 `reference/`，公开样本使用自造脏文本。第三方代码必须保留原许可证；不得在 GPUI vendored 副本中混入 Arke 主程序的 AGPL 代码。完整边界见 [第三方声明](THIRD_PARTY_NOTICES.md)。
