# Novel-Genius

> 面向中文小说的**原生桌面编辑器**，把 txtFormat 的校对清洗与 EasyPub 的分章、排版、成书整合成一条流水线：**打开 → 校对 → 分章 → 导出 EPUB / MOBI / AZW3**。

**Rust + [GPUI](https://gpui.rs)** 原生渲染（Windows：DirectX 11 / DirectWrite；macOS：Metal / CoreText），不走 WebView 套壳。目标平台 **Windows + macOS**，**MOBI/AZW3 为核心交付**（国内 Kindle 停服后只能 USB 拷书）。已含 EPUB2/EPUB3、多级目录、文字/图片封面、字体子集化嵌入、简繁字级转换、错字/敏感词替换对、拼音审阅、附加表达式分章。

## 当前进度

> **开发版，尚未通过替代验收。** 产品重点是自动校对、正文排版、章节自动整理与排版、电子书制作。数据安全已重做：统一文档事务 + 增量撤销、全文编辑不重切全书、导入规则与字面清单**默认禁用**、所有改动**先预览后确认**。仍建议先在副本上试用、逐条核对预览后再启用旧规则；与老工具的逐行为差分尚未验收。见 [工程分析与后续规划](docs/02-工程分析与后续规划.md)。

| 里程碑 | 状态 |
| --- | --- |
| M0 技术可行性（GPUI + 中文 IME + 大文本性能） | ✅ 已验证 |
| M1 核心引擎（编码 / 规则 / 正文与章节排版 / 差异撤销） | 统一文档事务+自动排版+章节诊断已实现并回归；旧工具差分未验收 |
| M2 桌面应用（校对/章节管理/多行编辑/项目/批处理） | 统一预览确认+章内编辑+自动保存已实现；交互待人工确认（PR #2） |
| M3 出版增强 | 字体子集化嵌入、简繁字级转换、错字/敏感词替换对、拼音审阅建议、EasyPub 附加表达式分章、多级目录折叠树、EPUB3 已实现并测试；目录**拖拽**重排、卷层级差分、拼音自动还原、简繁词级消歧待开发 |
| Windows 实机黑盒差分、完整编辑器 | ⏳ 待开发 |

**423.5 万字样本**：1,578 个标题与 EasyPub 样书顺序一致，EPUB 逐段对照通过。三种 Kindle 容器均曾生成，真机阅读与跳转反馈仅覆盖这本书的双格式 MOBI。这不代表已识别原书中的重号与倒序。详见 [工程分析与后续规划](docs/02-工程分析与后续规划.md)。

![GPUI 中文搜索高亮实测](docs/assets/gpui-search-demo.png)

*423.5 万字样本下中文关键字全文搜索 + 高亮，虚拟滚动稳定。*

## 快速开始

需要 **Rust 1.88+** 与本机 C 工具链（macOS 需 Xcode CLT，Windows 需 MSVC Build Tools）。

### 桌面应用

```sh
cargo run -p novel-genius-app                       # 启动后点「打开」选 .txt
cargo run -p novel-genius-app -- "路径/小说.txt"      # 或命令行传入
```

窗口左侧章节列表（多级目录、`???` 告警、字数）、中间正文浏览/多行编辑、右侧标签页（校对/规则库/章节管理/书籍封面样式/导出/项目/批处理）。完整工作流：打开→校对→分章→编辑→封面样式→导出 EPUB2/3+MOBI/AZW3→项目存档→批处理。详见 [工程分析与后续规划](docs/02-工程分析与后续规划.md)。

**打包成 macOS 应用（可双击）**：

```sh
bash scripts/bundle-macos.sh          # 构建 release 并组装 target/NovelGenius.app（ad-hoc 签名）
open target/NovelGenius.app           # 或 Finder 双击
open target/NovelGenius.app --args "/路径/小说.txt"   # 直接打开某本小说
```

产物 `target/NovelGenius.app` 为本机 arm64 应用；ad-hoc 签名仅供本机运行，对外分发仍需 Developer ID 签名与公证（见后续规划 M5）。

### 命令行成书

```sh
# 仅 EPUB2（无需 Calibre）
cargo run --locked --release --bin ng-book -- "小说.txt" target/out --title 书名 --format epub

# EPUB2 + 双格式 MOBI（默认，需本机 Calibre ebook-convert）
cargo run --locked --release --bin ng-book -- "小说.txt" target/out --title 书名 --author 作者
```

`--format` 可选 `epub / mobi / mobi7 / azw3 / all`；输出到新目录，不覆盖原书，不做自动广告删除。**EPUB 无需外部工具；MOBI/AZW3 需本机 Calibre**（`brew install --cask calibre`，自动探测 `/Applications/calibre.app/Contents/MacOS/ebook-convert`，或 `--converter` 指定；未装时优雅失败并保留 EPUB）。详见 [工程分析与后续规划](docs/02-工程分析与后续规划.md)。

```sh
# EPUB3 + 简→繁 + 附加分章 + 按用字子集化嵌入字体（无需 Calibre）
cargo run --locked --release --bin ng-book -- "小说.txt" target/out --format epub \
  --epub3 --convert s2t --additional '^\s*(简介|序言|后记)' \
  --embed-font /path/to/font.ttf --review 错字词对.txt
```

`--convert s2t|t2s` 字级简繁转换（一简多繁需复核）；`--additional` 附加分章正则与主规则取并集；`--embed-font` 按全书用字子集化 TTF/TTC/OTF 后嵌入；`--review` 应用错→正替换对（仅正文）；`--check-only` 仅报告统计与拼音审阅建议。

```sh
# 规则库校对（custreg/remove 显式传入即授权）+ 快速审核
cargo run --locked --release --bin ng-book -- "小说.txt" target/out --format epub \
  --custreg custreg.txt --remove remove.txt --audit

# 批处理：多文件套规则库+方案，逐文件输出子目录，不覆盖
cargo run --locked --release --bin ng-book -- a.txt b.txt c.txt --batch target/batch \
  --format epub --custreg custreg.txt --remove remove.txt --plan 方案.json
```

`--custreg`/`--remove` 导入 txtFormat 规则合集/字面删除清单并执行；`--rules` 导入原生规则库 JSON（按文件内启用标记）；`--batch <目录> <多输入>` 批处理（`--check-only` 只统计）；`--audit` 快速审核 18 项只读报告；`--split-length <字数>` 按长度均分；`--encoding` 增 `big5`（仅手选，不参与自动嗅探）。执行顺序：规则库 → 错字词对 → 排版方案（含简繁末步）。

```sh
# 自动章节整理：去重 → 按章号重排（修倒序）→ 重编号 → 导出清单 → 成书
cargo run --locked --release --bin ng-book -- "小说.txt" target/out --format epub \
  --delete-duplicates --reorder --renumber 1 --export-chapter-list 章节清单.tsv
```

`--reorder` 按章号稳定重排卷内章序（正文不变，重号留待人工判断）；`--renumber <起始>` 连续重编号（保留副标题，`--reset-volume` 每卷重置）；`--delete-duplicates` 删除标题+正文逐字相同的重复章（每组保留首个）；`--export-chapter-list` 导出顺序/标题/字数/`???` 告警清单。标题数字规范化（中文/半角/全角）经 `--plan` 的 `numbers` 字段。

**最省事：`--auto` 一键自动整理**——安全排版（去行尾空白/压缩汉字空格/解码实体/规范省略号·破折号·直引号）+ 按章号重排修倒序，一次完成、无需逐步确认，与 `--plan` 互斥。不含广告删除/屏蔽码/导入规则/重编号（那些需显式授权）。桌面顶栏同名按钮「一键自动整理」效果一致，结果可整体撤销、不改原文件。

```sh
cargo run --locked --release --bin ng-book -- "小说.txt" target/out --format epub --auto
```

### 测试

```sh
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

## 仓库结构

```text
crates/core/      纯 Rust 核心：编码、正则/字面校对、规则库、格式整理方案、统一文档事务/撤销、
                  分章/章节管理、EPUB2/EPUB3、多级目录、封面/样式、字体子集化、简繁、错字词对/拼音审阅、
                  Kindle 桥接、成书、项目存档、批处理；CLI ng-book
crates/app/       GPUI 桌面应用（七面板完整工作流）
gpui-probe/       GPUI + 中文 IME + 大文本性能探针（独立工程，含 vendored gpui 补丁）
docs/             三份文档：架构 / 工程分析与后续规划 / 两款软件功能规格（见下）
patches/          Arke 对 gpui-pre 的 Apache-2.0 补丁序列归档
```

## 文档索引

| 文档 | 内容 |
| --- | --- |
| [01 架构文档](docs/01-架构文档.md) | 技术选型、渲染与跨平台、中文 IME、模块架构、统一文档模型、许可证边界 |
| [02 工程分析与后续规划](docs/02-工程分析与后续规划.md) | 当前工作流、复刻覆盖矩阵与缺口、审查修复与验证记录、实施进展、后续路线 |
| [03 两款软件功能文档](docs/03-两款软件功能文档.md) | txtFormat V2.10 与 EasyPub v1.50 的事实性功能规格与实物取证 |

## 技术要点

- **大文本**：Rope 和 52 ms 搜索数据来自探针，不是桌面编辑器的性能承诺。
- **校对**：PCRE2（可选 JIT）正则 + Aho-Corasick 字面词典；差异预览 + 增量撤销，先预览后应用，不破坏原文。
- **成书**：统一书籍模型 → EPUB2/EPUB3（NCX/nav 多级目录、文字/图片封面、参数化样式、可选字体子集化嵌入）→ 经本机 Calibre 转 MOBI/AZW3，独立容器结构校验，不凭扩展名判断格式。
- **中文输入**：沿用探针验证过的 GPUI IME 路径（Windows 用 Arke 的 Apache-2.0 补丁副本）。

## 许可证与第三方

- 自有代码 **Apache-2.0**（见 [LICENSE](LICENSE)）。
- `gpui-probe/vendor/` 的 gpui 补丁副本来自 Zed GPUI（Apache-2.0）+ Arke `third_party/` 补丁，保留 Apache-2.0；**不复制 Arke 主程序的 AGPL 源码**。详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
- Calibre / kindlegen 等外部转换器由用户自备，不随仓库分发；txtFormat / EasyPub 仅作行为对标，不内嵌其二进制或受版权保护文本。
