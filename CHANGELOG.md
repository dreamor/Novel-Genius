# 更新日志

本项目的重要变更记录在此文件。

格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)。当前尚未发布正式版本（无 tag），所有变更先记入 `[Unreleased]`。

## [Unreleased]

### Added

- 开源文档架构重整：根级 `SECURITY.md`、`CHANGELOG.md`、`.github/` 模板与社区文件；`docs/` 拆分出 `DESIGN.md`、`INSTALL.md`、`TROUBLESHOOTING.md`、`STATUS.md`、`history/` 与 `reference/`。
- `report.json` 新增 `fonts` 字段：内嵌状态与源字体/子集字节数，与既有 `images` 字段同口径（`crates/core/tests/cli_flags.rs` 端到端断言）。
- CLI 旗标解析与执行链集成测试 `cli_flags.rs`：`--split-mode` 合法/非法值矩阵、`--encoding utf16le/utf16be`、`--reset-volume` 组合校验、`--rules` JSON 启用语义与错误路径、`--audit` 报告与 `--check-only` 组合、`--embed-font` 端到端（真字体子集 + 垃圾字体失败）、输出目录冲突变体、管道 SIGPIPE 语义回归。

### Changed

- `README.md` 重写为面向开源用户的入口：功能、安装、CLI、快捷键、测试、文档索引与已知边界；文档索引并入 README 文档表，移除独立的 `docs/README.md`。
- 历史工程记录、完成度差距分析与转换器评估归档到 `docs/history/`；老工具规格移到 `docs/reference/`。
- `CONTRIBUTING.md` 增加命令表、环境变量表与 PR 检查清单；`docs/RUNBOOK.md` 瘦身为构建、测试、CI 与回退。
- `--audit` 帮助与 `docs/CLI.md` 说明改为「附加审计、成书流程照常执行，仅要报告配合 `--check-only`」，澄清只读指不改正文而非不写文件。

### Fixed

- `ng-book` 管道输出接 `head`/`less` 提前关闭时 panic（退出码 101）：main 起始恢复 SIGPIPE 默认处置，按 Unix 惯例以信号 13 终止（`crates/core/tests/cli_flags.rs::piped_stdout_closed_early_never_panics` 回归）。
- `--reset-volume` 未配合 `--renumber` 时静默忽略：现与其他组合旗标一致给出明确错误。
- `tests/epubcheck.rs` 相对路径 jar 解析：cargo test 的 CWD 是包目录，相对路径先按 CWD、再按工作区根（`CARGO_MANIFEST_DIR/../..`）解析，`scripts/epubcheck.sh` 文档中的 `target/tools/...` 形式直接可用。
- `tests/book_export.rs` 实书用例缺 `NOVEL_GENIUS_REFERENCE_TXT` 时 unwrap 崩溃：改为与其他 ignored 用例一致的打印说明后跳过。
- 修正 `THIRD_PARTY_NOTICES.md` 中已移除的 `ropey` 依赖条目，补充当前 workspace 依赖与许可证。
- 同步文档与实现：`PROJECT_VERSION = 2`、插图缺失在制作前检查阶段阻断、阶段执行顺序（去重先于排版方案，重排为方案内首步）。

### Removed

- 移除根目录的 `Novel-Genius 项目功能与架构分析.txt`（需求分析草稿，非仓库文档）与 `docs/README.md`（索引已并入 README）。
