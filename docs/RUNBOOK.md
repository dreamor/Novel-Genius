# 运行维护手册

[项目首页](../README.md) · [安装与运行](INSTALL.md) · [CLI 参考](CLI.md) · [故障排查](TROUBLESHOOTING.md) · [贡献指南](../CONTRIBUTING.md)

本项目是本地桌面应用和 CLI，不是网络服务。运行检查围绕本机构建、书籍导出和产物回退；不存在服务端健康检查、指标接口或线上回滚流程。安装步骤与打包产物见 [安装与运行指南](INSTALL.md)，日常问题排查见 [故障排查](TROUBLESHOOTING.md)；完整命令表与环境变量见 [贡献指南](../CONTRIBUTING.md#可用命令)。

## 构建、测试与外部工具

默认检查：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

所有 `ignored` / 实物门控测试都需要用户主动提供本地样本或工具。运行测试后检查实际执行与跳过数量，缺件或环境错误不算验证通过，也不能只引用历史测试数量。当前测试与基准总览见 [STATUS §0](STATUS.md#0-测试与基准总览)，门控变量见 [贡献指南 · 环境变量](../CONTRIBUTING.md#环境变量)。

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

打包步骤、产物路径与 macOS 签名、Windows NSIS 说明见 [安装与运行指南 · 桌面打包产物](INSTALL.md#桌面打包产物)。要点：

- macOS：`bash scripts/bundle-macos.sh` → `target/NovelGenius.app`（ad-hoc 签名，仅本机运行）。
- Windows：`pwsh -File scripts/bundle-windows.ps1` → `target/NovelGenius-windows/`、`target/NovelGenius-windows-portable.zip`、可选 `target/NovelGenius-Setup.exe`。
- 图标：源为 `crates/app/resources/novel-genius.svg`，修改后用 `bash scripts/generate-icons.sh` 重建；未修改源 SVG 时不要机械重写二进制资源。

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

## 发布前核对

- 默认检查全部通过（fmt / clippy / test）。
- 真实窗口检查：按钮操作、原生对话框、IME、多行编辑，以及未加载 / 忙碌 / 完成 / 失败状态。
- 门控测试按实际环境执行并记录结果；未验证项如实保留。
- 更新 [STATUS](STATUS.md) 的状态与已知限制；只发布实际运行验证过的内容。

## 回退流程

- **回退一次导出**：用新的输出目录重新导出；先查看 `report.json` 与自动保存项目，保存副本再修改。原始 TXT 没有内容修改路径，已有输出也不能覆盖（详见 [故障排查 §12](TROUBLESHOOTING.md#12-回退与恢复)）。
- **回退代码**：通过 Git 历史选择目标提交，不直接删除用户书稿、项目或旧输出。Git 工作区变更必须先区分任务内改动与用户 / 其他 agent 的改动。
