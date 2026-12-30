# 更新日志

本项目的重要变更记录在此文件。

格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)。当前尚未发布正式版本（无 tag），所有变更先记入 `[Unreleased]`。

## [Unreleased]

### Added

- 开源文档架构重整：根级 `SECURITY.md`、`CHANGELOG.md`、`.github/` 模板与社区文件；`docs/` 拆分出 `DESIGN.md`、`INSTALL.md`、`TROUBLESHOOTING.md`、`STATUS.md`、`history/` 与 `reference/`。

### Changed

- `README.md` 重写为面向开源用户的入口：功能、安装、CLI、快捷键、测试、文档索引与已知边界；文档索引并入 README 文档表，移除独立的 `docs/README.md`。
- 历史工程记录、完成度差距分析与转换器评估归档到 `docs/history/`；老工具规格移到 `docs/reference/`。
- `CONTRIBUTING.md` 增加命令表、环境变量表与 PR 检查清单；`docs/RUNBOOK.md` 瘦身为构建、测试、CI 与回退。

### Fixed

- 修正 `THIRD_PARTY_NOTICES.md` 中已移除的 `ropey` 依赖条目，补充当前 workspace 依赖与许可证。
- 同步文档与实现：`PROJECT_VERSION = 2`、插图缺失在制作前检查阶段阻断、阶段执行顺序（去重先于排版方案，重排为方案内首步）。

### Removed

- 移除根目录的 `Novel-Genius 项目功能与架构分析.txt`（需求分析草稿，非仓库文档）与 `docs/README.md`（索引已并入 README）。
