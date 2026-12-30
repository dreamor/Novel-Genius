# 故障排查

本手册按 **现象 → 原因 → 修复** 组织，覆盖本机构建、导出与运行中的常见问题。安装步骤见 [安装与运行指南](INSTALL.md)，开发与发布前检查见 [运行维护手册](RUNBOOK.md)，架构背景见 [架构设计](DESIGN.md)。

若下列步骤不能解决，请在 GitHub Issues 提交时附上：操作系统、`cargo --version`、`rustc --version`、具体命令与完整错误输出（**不要附上私人书稿正文**）。

## 快速索引

| 现象 | 跳转 |
| --- | --- |
| 构建失败、Rust 版本不够、GPUI 编译报错 | [1. 构建与工具链](#1-构建与工具链) |
| 运行 `cargo run -p novel-genius-app` 无窗口 / 闪退 | [2. 桌面应用启动](#2-桌面应用启动) |
| 应用提示「输出目录已存在」 | [3. 输出目录与覆盖](#3-输出目录与覆盖) |
| 制作前检查阻断（书名/插图/输出路径） | [4. 制作前检查阻断](#4-制作前检查阻断) |
| MOBI / MOBI7 / AZW3 导出失败或提示未找到 Calibre | [5. Kindle 输出](#5-kindle-输出) |
| EPUB3 在阅读器中显示异常 / EPUBCheck 报错 | [6. EPUB 与 EPUBCheck](#6-epub-与-epubcheck) |
| 导入 `custreg.txt` / `remove.txt` / EasyPub 配置失败 | [7. 规则与老工具导入](#7-规则与老工具导入) |
| 频繁出现 `File exists` 或重复整理提示 | [8. 重复整理与恢复存档](#8-重复整理与恢复存档) |
| 命令行参数被拒绝（`--batch` 与单本选项） | [9. CLI 参数与批处理](#9-cli-参数与批处理) |
| 中文输入法、快捷键、鼠标/拖放行为异常 | [10. 界面与输入法](#10-界面与输入法) |
| 批处理失败、续跑、目录与排序 | [11. 批处理](#11-批处理) |
| 需要回退一次导出或恢复项目 | [12. 回退与恢复](#12-回退与恢复) |
| 测试被跳过却显示通过、门控测试环境变量 | [13. 测试与门控](#13-测试与门控) |

---

## 1. 构建与工具链

### 现象：`cargo build` 报错，提示 Rust 版本过低或使用了不稳定 API

**原因**：`Cargo.toml` 的 `rust-version = "1.88"` 是 workspace 最低版本，但 vendored GPUI 补丁及上游依赖可能要求比最低版本更高的 stable。

**修复**：

```sh
rustup --version
cargo --version
rustc --version
rustup update stable
cargo build --locked --workspace
```

不要通过放宽 lint 或跳过 `novel-genius-app` 来掩盖问题。记录编译器版本和原始错误。

### 现象：macOS / Windows 构建缺少系统工具

- macOS：安装 Xcode Command Line Tools（`xcode-select --install`），并确认 Metal 工具链可用。
- Windows：安装 MSVC Build Tools。

详见 [安装与运行指南](INSTALL.md#环境要求)。

## 2. 桌面应用启动

### 现象：运行 `cargo run -p novel-genius-app` 无窗口或报图形初始化错误

- 确认当前桌面会话有图形权限；远程/无显示环境无法启动 GPUI 窗口。
- 检查是否为最新 stable 工具链构建的二进制；清掉旧的 `target/` 缓存再试。

```sh
cargo build --locked -p novel-genius-app
cargo run --locked -p novel-genius-app
```

### 现象：双击 `.app` 被系统拦截或提示「已损坏」

**原因**：`scripts/bundle-macos.sh` 只做 ad-hoc 签名，并非 Developer ID 签名与公证。

**修复**：本机运行用 `open target/NovelGenius.app`；分发必须另行完成 Developer ID 签名、公证与发布流程（见 [安装与运行指南](INSTALL.md#macos)）。

## 3. 输出目录与覆盖

### 现象：`输出目录已存在，请指定新目录` / `输出路径已存在且不是目录`

**原因**：本工具采用拒绝覆盖策略，单本输出目录与批处理每本书的子目录都要求尚不存在；预检会把已存在的路径视为阻断错误。

**修复**：换一个新的输出目录。不要删除原始 TXT，也不要把导出位置设为书稿所在原目录。批处理在 `<输出目录>/<主名>/` 冲突时会自动改用 `<主名>-2`、`<主名>-3`…，但仍需输出根目录可用。

## 4. 制作前检查阻断

制作前检查（`service::preflight`）在成书前统一运行，分三级：

- **级别 2（阻断）**：书名未填写、输出目录的上级目录不存在或不可用、输出路径已存在且不是目录、插图缺失。
- **级别 1（提示）**：作者未填写、空章、重号、已启用高风险删除规则、未找到 Calibre。

CLI 遇级别 2 会输出 `制作前检查阻断：…` 并以非零退出码结束；级别 1 仅输出 `制作前检查注意：…`。

### 现象：`制作前检查阻断：插图缺失：…`

**原因**：正文 `![描述](路径)` 引用了不存在的图片、不可读/空文件、不支持的图片格式（支持 PNG/JPEG/GIF/SVG），或没有资源基准目录（TXT 的源目录 / `.ngproj` 记录的源目录）。

**修复**：把图片放到源 TXT 所在目录对应的相对路径；或修正正文里的引用。对 `.ngproj`，以存档记录的源目录为基准。缺失引用会保留字面文本不丢字，但会阻断成书。

### 现象：`制作前检查阻断：书名未填写`

**修复**：CLI 用 `--title 书名`；桌面在「书籍」面板填写书名。

### 现象：提示「作者未填写（Kindle 可能显示 Unknown）」或「存在 N 个空章 / M 处重号」

这是提示，不阻止成书：用 `--author` 指定作者；空章/重号在预览里核对，必要时用 `--delete-duplicates`、`--reorder` 或手动编辑处理。

## 5. Kindle 输出

### 现象：提示未找到 Calibre / `无法启动 ebook-convert`

**原因**：EPUB 模式不需要 Calibre；MOBI/MOBI7/AZW3 必须由本机 Calibre 的 `ebook-convert` 转换。

**修复**：

1. 安装 [Calibre](https://calibre-ebook.com/download)（macOS 默认路径 `/Applications/calibre.app/Contents/MacOS/ebook-convert`；Windows 探测 `ProgramFiles` / `ProgramFiles(x86)` / `LOCALAPPDATA` 下的 `Calibre2`），或
2. 通过 CLI `--converter /path/to/ebook-convert` 指定,或
3. 用 `--format epub` 仅生成 EPUB。

未安装或路径无效时，已生成的 `book.epub` 仍会保留；重新导出需要新的输出目录。不要仅根据文件扩展名判断容器版本；本工具生成后会做 Kindle 容器结构检查。

### 现象：转换失败但提示「已保留 EPUB：…」

这是预期行为：发布器先完成 `book.epub`，再逐格式调用 Calibre，并逐个复查容器结构；某一格式失败时保留已发布的 EPUB 并报告错误。

## 6. EPUB 与 EPUBCheck

### 现象：`EPUBCheck 无法运行` / 提示缺少 jar 或 Java

**原因**：`scripts/epubcheck.sh` 需要 EPUBCheck jar 与 Java 11+。

**修复**：

- 设置 `NOVEL_GENIUS_EPUBCHECK_JAR=/path/to/epubcheck.jar`，或解压到 `target/tools/epubcheck-5.4.0/epubcheck.jar`。
- 确认 `JAVA_HOME/bin/java`、`/opt/homebrew/opt/openjdk/bin/java` 或 `PATH` 上的 `java` 为 11+。

```sh
bash scripts/epubcheck.sh
```

脚本生成的 `target/epubcheck-run/` 是中间产物，可删除。EPUBCheck 报错要报告对应 EPUB 与日志；不要把本工具的 EPUB 回读验证当成 EPUBCheck。

### 现象：EPUB 回读校验不通过

**原因**：发布后会用 `verify` 回读 `book.epub` 并与确认书逐章比对，元数据、目录、章节或段落不一致即失败。

**修复**：保留失败输出目录与 `report.json` 供诊断；检查正文是否含导致的非法字符或结构问题；修复后使用新的输出目录重试。

## 7. 规则与老工具导入

### 现象：`--custreg` 报正则编译失败（超 255 字符后顾）

**原因**：txtFormat 的 .NET 方言正则里含超 255 字符后顾（如 `{0,4096}`），PCRE2 可能无法编译。

**修复**：CLI 先从合集移除该条三行块再执行；GUI 可在规则库停用该条后执行。先用示例检查编译失败条数：

```sh
cargo run --locked --example import_check -- <custreg.txt>
```

### 现象：`--easypub-config` 与 `--easypub-migrate` 互斥错误

两者不能同时使用：`--easypub-config` 只读解析并报告，`--easypub-migrate` 显式迁移并应用到方案。分章正则不自动应用（.NET 方言须人工确认）；`--easypub-migrate` 在批处理中不可用。

### 现象：`--rules JSON 无效` / `读取 --rules 失败`

检查 JSON 文件存在、可读、格式合法；原生规则库由本工具导出/保存，字段须与当前版本一致。旧工具正则只支持 PCRE2 可编译的子集。

## 8. 重复整理与恢复存档

### 现象：再次执行整理时弹出确认，或提示配置相同

**原因**：整理配置指纹（FNV-1a，基于实际执行语义）跨会话持久化；相同方案/规则再执行会先确认，防止重复整理。

### 现象：`恢复会话锁已损坏` / `无法确定恢复存档配置目录`

**原因**：`恢复会话锁已损坏` 表示后台保存恢复存档时互斥锁中毒（通常源于此前某个写恢复文件的线程已失败，后续保存被连带拒绝），**不是**磁盘上的锁文件损坏；`无法确定恢复存档配置目录` 表示 `HOME`/`APPDATA` 缺失或不是绝对路径，无法定位配置目录（macOS `~/Library/Application Support/novel-genius/`，Windows `%APPDATA%\novel-genius\`）。

**修复**：检查 `HOME`/`APPDATA` 是否为绝对路径；若是前一种情况，重启应用即可清除进程内已中毒的锁状态，同时查看终端是否有更早的写盘错误（如磁盘满、无权限），从配置目录的 `recovery-*.ngproj` 可找回恢复现场。

### 现象：`项目版本 N 高于当前支持的 2，请升级 Novel-Genius`

**原因**：用旧版本打开了更新版本保存的 `.ngproj`。

**修复**：升级到保存该项目的版本；不要手工改 `version` 字段来绕过。

## 9. CLI 参数与批处理

### 现象：`--title 仅单本可用，批处理请去掉` 等

批处理拒绝单本专属选项：`--title`、`--author`、`--heading`、`--additional`、`--split-length`、`--split-mode`、`--encoding`、`--audit`、`--reorder`、`--renumber`、`--reset-volume`、`--delete-duplicates`、`--export-chapter-list`、`--save-project`、`--easypub-config`、`--easypub-migrate`。从批处理命令中去掉这些开关。

### 现象：`--split-length 与 --heading/--additional 互斥` / `--split-mode 须配合 --split-length` / `--convert-phrases 须配合 --convert s2t`

按提示组合参数；完整选项见 [CLI 参考](CLI.md)。

### 现象：`--check-only 不允许写出章节清单` / `不允许写出项目存档`

`--check-only` 不写任何文件，去掉 `--export-chapter-list` 或 `--save-project`，或去掉 `--check-only`。

### 现象：`.ngproj` 输入报 `--heading/--additional/--split-length/--encoding 对 .ngproj 不可用`

`.ngproj` 是已确认的书籍边界，重分章或改编码会破坏手工切点，因此明确拒绝。改用 TXT 输入重新分章，或在桌面里显式调整后再保存。

## 10. 界面与输入法

### 现象：快捷键无响应、IME 候选窗错位、拖放不生效

- 截图只能证明静态显示；IME 候选、原生文件对话框、鼠标/拖放和快捷键需要实际交互验证。
- 检查 `crates/app` 的目标平台代码与资源，不在不同平台间硬编码窗口行为。
- 快捷键在输入框/编辑器聚焦时由控件本地处理（见 [README 快捷键表](../README.md#桌面快捷键)）。
- 意外退出时在终端运行收集日志与崩溃信息；不要上传私人书稿。

## 11. 批处理

### 现象：批处理报 `批处理 N/M 个文件失败`

逐本打印结果；失败项不中断其他文件的处理。失败原因包括规则编译失败、无法启动转换器、插图无法嵌入等；修复后用同一输出目录续跑时可跳过已完成阶段（桌面批处理会话持久化在 `batch-session.json`）。

### 现象：批处理输出目录里出现 `<主名>-2`

同一本输入重复运行时输出目录自动加序号，避免覆盖。确认旧的输出是否仍需要，再选择是否清理。

## 12. 回退与恢复

- **回退一次导出**：用新的输出目录重新导出；先查看 `report.json` 与自动保存项目，保存副本后再修改。原始 TXT 没有内容修改路径，已有输出也不能覆盖。
- **恢复项目**：`.ngproj` 记录已确认书籍、规则库、排版方案、编码/换行、附加工作现场与视图状态；V1 存档加载时自动迁移到 V2。崩溃后可从恢复存档（`recovery-*.ngproj`）找回现场。
- **回退代码**：通过 Git 历史选择目标提交，不直接删除用户书稿、项目或旧输出；先区分任务内改动与用户 / 其他 agent 的改动。

## 13. 测试与门控

### 现象：测试输出里有「跳过」但整体通过

`ignored` 门控测试默认被跳过，输出中的「跳过」不能计为通过。显式运行后检查统计（实际执行 / 跳过数量），并显式提供本地样本与工具：

| 变量 | 用途 |
| --- | --- |
| `NOVEL_GENIUS_REFERENCE_TXT` | 本地实书样本（只读，不入库） |
| `NOVEL_GENIUS_EBOOK_CONVERT` | 本机 Calibre `ebook-convert` |
| `NOVEL_GENIUS_EPUBCHECK_JAR` | `epubcheck.jar`；脚本缺省读 `target/tools/epubcheck-5.4.0/epubcheck.jar` |
| `JAVA_HOME` | EPUBCheck 使用的 Java 11+ |

运行方法见 [运行维护手册的测试与外部工具](RUNBOOK.md#测试与外部工具)。

### 现象：`cargo clippy` 失败或 `cargo fmt` 有差异

```sh
cargo fmt --all
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```
