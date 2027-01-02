# CLI 参考

[项目首页](../README.md) · [安装与运行](INSTALL.md) · `ng-book` · [源文件：`crates/core/src/bin/ng-book.rs`](../crates/core/src/bin/ng-book.rs)

`ng-book` 将单个 TXT / `.ngproj` 或多个 TXT 转换为电子书。源文件只读，单本输出目录和批处理每本书的子目录均要求尚不存在。命令行选项的权威定义是源码中的 `USAGE` 和参数解析逻辑。

## 查看完整帮助

```sh
cargo run --locked -p novel-genius-core --bin ng-book -- --help
```

也可以先构建再使用二进制：

```sh
cargo build --locked --release -p novel-genius-core --bin ng-book
target/release/ng-book --help
```

## 命令形式

```text
ng-book <输入.txt|项目.ngproj> <新输出目录> [选项]
ng-book <输入.txt|项目.ngproj> [新输出目录] --check-only [选项]
ng-book --batch <输出目录> <输入1.txt> <输入2.txt> ... [选项]
```

- **TXT 输入**：按主规则和可选附加规则分章，显式传入的规则与整理选项才执行。
- **`.ngproj` 输入**：导出已确认的书，不默认重新分章或执行存档内规则；`--heading`、`--additional`、`--split-length`、`--encoding` 不适用于此输入。
- **批处理**：输入是 TXT 文件或目录，按自然排序、去重；每本书输出到 `<输出目录>/<主名>/`，不覆盖旧结果。

## 示例

### 单本成书

EPUB2，无需 Calibre：

```sh
cargo run --locked --release --bin ng-book -- "小说.txt" target/out \
  --title 书名 --author 作者 --format epub
```

EPUB3、简转繁、附加分章和字体子集：

```sh
cargo run --locked --release --bin ng-book -- "小说.txt" target/out \
  --format epub --epub3 --convert s2t --convert-phrases \
  --additional '^\s*(简介|序言|后记)' \
  --embed-font /path/to/font.ttf --review 错字词对.txt
```

显式导入规则并生成审核报告：

```sh
cargo run --locked --release --bin ng-book -- "小说.txt" target/out \
  --format epub --custreg custreg.txt --remove remove.txt --audit
```

### 自动整理与章节操作

```sh
cargo run --locked --release --bin ng-book -- "小说.txt" target/out \
  --format epub --auto
```

```sh
cargo run --locked --release --bin ng-book -- "小说.txt" target/out \
  --format epub --delete-duplicates --reorder --renumber 1 \
  --export-chapter-list "章节清单.tsv"
```

自动整理应用明确授权的格式、章节和词对操作。它不会隐式启用删除、重编号或猜测作者和拼音；重号、空章与低置信度条目必须人工核对。

### 项目保存与批处理

```sh
cargo run --locked --release --bin ng-book -- "项目.ngproj" target/exported \
  --format epub
```

```sh
cargo run --locked --release --bin ng-book -- \
  --batch target/batch a.txt b.txt target/more-books \
  --format epub --plan "方案.json" --recursive --retry 2
```

`--plan` 与 `--auto` 互斥。批处理可叠加智能整理、错字词对和拼音词表，但不能使用以下单本专属选项：`--title`、`--author`、`--heading`、`--additional`、`--split-length`、`--split-mode`、`--encoding`、`--audit`、`--reorder`、`--renumber`、`--reset-volume`、`--delete-duplicates`、`--export-chapter-list`、`--save-project`、`--easypub-config`、`--easypub-migrate`。

## 选项

### 输入与整理

| 选项 | 说明 |
| --- | --- |
| `--plan JSON文件路径` | 应用整理方案；缺省不自动校对 |
| `--check-only` | 仅报告统计与告警，不写文件、不调用转换器 |
| `--title 书名` | 指定书名；缺省取输入文件主名 |
| `--author 作者` | 指定作者；未确定时保留保守署名处理 |
| `--heading 正则` | 替代默认分章规则，逐行去首尾空白后从行首匹配 |
| `--additional 正则` | 附加分章表达式，与主规则取并集 |
| `--split-length 字数` | 按字数均分章节，单本替代标题分章 |
| `--split-mode 模式` | 均分边界：`lines`（默认）、`paragraphs`、`sentences`、`strict`；`strict` 按字数硬切但**避让图片引用与成对强调标签**（宁超字数不切断结构，可能略超上限）；须配合 `--split-length` |
| `--encoding 编码` | `auto`（默认）、`utf8`、`gb18030`、`big5`、`utf16le`、`utf16be`；BIG5 需手工选择 |
| `--rules JSON文件` | 导入原生规则库 JSON，按文件内启用标记执行 |
| `--rule-profile 名称` | 加载已保存的规则方案（桌面「保存当前为方案」同源：config 目录 `rule-profiles/名称.json`），方案内启用状态视为已授权执行；与 `--rules` 互斥 |
| `--custreg 文件` | 导入并执行 txtFormat 自定义正则合集，显式传入即授权；含超 255 字符后顾（如 `{0,4096}`）的 .NET 正则可能无法编译，CLI 需先从合集移除该条三行块再执行（GUI 可在规则库停用该条后执行；可用 `cargo run --locked --example import_check -- <custreg.txt>` 预先检查编译失败条数） |
| `--remove 文件` | 导入并执行 txtFormat 字面删除清单，显式传入即授权 |
| `--review 词对文件` | 应用错字到正确字的替换对；支持制表符、等号、空格或两行一组 |
| `--pinyin 词表文件` | 应用用户确认的拼音到汉字词表，仅整段命中 |
| `--easypub-config 文件` | 只读解析并报告 EasyPub 配置，不自动套用其中的正则或选项 |
| `--easypub-migrate 文件` | 显式迁移 EasyPub config.xml：仅覆盖已映射的排版/样式项（缩进、段间空行、行高、字号）并打印映射报告；分章正则不自动应用（.NET 方言须人工确认）；与 `--easypub-config` 互斥，批处理不可用；配合 `--save-project` 时映射样式以 Custom 主题持久化 |
| `--auto` | 安全排版、规范化与按章号重排；不隐式启用删除或重编号，与 `--plan` 互斥 |
| `--reorder` | 按章号稳定重排卷内章序 |
| `--renumber 起始值` | 连续重编号，保留副标题 |
| `--reset-volume` | 重编号时每卷重置；必须与 `--renumber` 配合 |
| `--delete-duplicates` | 删除标题和正文完全相同的明确重复章，每组保留首个 |
| `--export-chapter-list 文件` | 导出顺序、标题、字数与 `???` 告警清单 |

### 导出与外部工具

| 选项 | 说明 |
| --- | --- |
| `--format 格式` | `mobi`（默认双格式 MOBI）、`epub`、`mobi7`、`azw3`、`all` |
| `--converter 程序路径` | 指定可信的 Calibre `ebook-convert`；EPUB 不需要 |
| `--epub3` | 导出带 `nav.xhtml` 的 EPUB3；缺省 EPUB2 |
| `--convert 方向` | `s2t` 或 `t2s`，字级映射需人工复核 |
| `--convert-phrases` | 简转繁时叠加保守词组消歧，须与 `--convert s2t` 配合 |
| `--cover 图片路径` | 图片封面：PNG、GIF、SVG、JPG、JPEG；缺省为文字封面 |
| `--style 预设` | `simple`（默认）、`webnovel`、`classic` |
| `--embed-font 字体路径` | 按全书用字子集化 TTF / TTC / OTF 并嵌入 EPUB |
| `--audit` | 附加 18 项只读审计，报告命中与样例，不修改正文；成书流程照常执行，仅要报告不写文件请配合 `--check-only` |
| `--save-project 文件` | 成书后保存 `.ngproj`，不覆盖；`--check-only` 下不可用 |

### 批处理

| 选项 | 说明 |
| --- | --- |
| `--batch <输出目录>` | 启用批处理，后接一个或多个 TXT 文件或目录 |
| `--recursive` | 目录输入递归收集子目录中的 TXT |
| `--retry 次数` | 单文件失败后的额外重试次数，缺省 `0` |

批处理也支持 `--check-only`。每本书单独输出并报告结果；任一输入失败后，命令最终返回失败并报告数量。

## 输出与处理顺序

单本成书通常包含：

```text
book.txt       UTF-8 / LF 正文
book.epub      EPUB2 或 EPUB3
report.json    整理、告警与产物校验报告
```

Kindle 格式还会按选择生成 MOBI7、双格式 MOBI 或 AZW3。转换失败时保留已生成的 EPUB，并报告错误。

已授权阶段的执行顺序为：规则库 → 错字词对 → 拼音还原 → 章节去重 → 排版方案（方案内先按章号重排，再做格式、标题、空行与简繁末步）→ 重编号。`.ngproj` 输入默认重放已确认内容，不重复套用存档规则和方案。

## 安全边界

- 使用书稿副本进行首次验证，逐项核对预览、章节和报告；不要把 `???` 告警消除等同于已正确。
- 需要 Calibre 时，安装 [Calibre](https://calibre-ebook.com/download) 或用 `--converter` 指定本机 `ebook-convert`。EPUBCheck 是独立验证步骤，运行方法见 [运行维护手册](RUNBOOK.md#测试与外部工具)，常见问题见 [故障排查 §6](TROUBLESHOOTING.md#6-epub-与-epubcheck)。
- `--convert-phrases` 只是部分覆盖，不是 OpenCC 级语境消歧；未覆盖的繁简歧义仍须人工核对。
- 正文 `![描述](路径)` 插图引用使用源文件目录解析相对路径；核心图片类型为 PNG、JPEG、GIF、SVG。缺失、不可读、空文件、格式不支持或无基准目录的引用保留字面文本不丢字，但会在制作前检查阶段阻断成书并列出缺失清单，修正引用或补齐图片后重试。
- 不将私人书稿、词典或第三方旧工具传入公开示例、测试附件或提交。
