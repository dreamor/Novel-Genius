# Novel-Genius

> 面向中文小说的**原生桌面编辑器**，把 txtFormat 的校对清洗与 EasyPub 的分章、排版、成书整合成一条流水线：**打开 → 校对 → 分章 → 导出 EPUB / MOBI / AZW3**。

**Rust + [GPUI](https://gpui.rs)** 原生渲染（Windows：DirectX 11 / DirectWrite；macOS：Metal / CoreText），不走 WebView 套壳。目标平台 **Windows + macOS**，**MOBI/AZW3 为核心交付**（国内 Kindle 停服后只能 USB 拷书），简繁转换延后。

## 当前进度

| 里程碑 | 状态 |
| --- | --- |
| M0 技术可行性（GPUI + 中文 IME + 大文本性能） | ✅ 已验证 |
| M1 核心引擎（编码 / 正则校对 / 字面词典 / 格式整理 / 差异撤销 / 分章 / EPUB2 / Kindle） | ✅ 已实现并通过真实小说回归 |
| M2 桌面应用（打开/校对/规则库/章节管理/多行编辑/封面样式/导出/项目/批处理） | ✅ 完整工作流原型，交互待人工确认 |
| M3 多级目录拖拽树 / 字体子集化 / 错字敏感词自动替换 / 硬回车续行等 | ⏳ 待开发 |
| Windows 实机黑盒差分、完整编辑器 | ⏳ 待开发 |

已用 **423.5 万字真实小说**验证：默认分章 1,578 章与 EasyPub 产物逐章一致，EPUB 逐段正文无损，三种 Kindle 容器（双格式 MOBI / 旧版 MOBI / AZW3）实际生成并在 Kindle 真机阅读、章节跳转正常。详见 [docs/07](docs/07-正确性审查与回归验证.md)、[docs/10](docs/10-TXT成书与回归.md)。

![GPUI 中文搜索高亮实测](docs/assets/gpui-search-demo.png)

*423.5 万字样本下中文关键字全文搜索 + 高亮，虚拟滚动稳定。*

## 快速开始

需要 **Rust 1.88+** 与本机 C 工具链（macOS 需 Xcode CLT，Windows 需 MSVC Build Tools）。

### 桌面应用（M2 原型）

```sh
cargo run -p novel-genius-app                       # 启动后点「打开」选 .txt
cargo run -p novel-genius-app -- "路径/小说.txt"      # 或命令行传入
```

窗口左侧章节列表、中间正文浏览/多行编辑、右侧标签页（校对/规则库/章节管理/书籍封面样式/导出/项目/批处理）。完整工作流：打开→校对→分章→编辑→封面样式→导出 EPUB2/3+MOBI/AZW3→项目存档→批处理。详见 [docs/11](docs/11-桌面应用M2原型.md) 与 [docs/12](docs/12-完整工作流与复刻对照.md)。

### 命令行成书

```sh
# 仅 EPUB2（无需 Calibre）
cargo run --locked --release --bin ng-book -- "小说.txt" target/out --title 书名 --format epub

# EPUB2 + 双格式 MOBI（默认，需本机 Calibre ebook-convert）
cargo run --locked --release --bin ng-book -- "小说.txt" target/out --title 书名 --author 作者
```

`--format` 可选 `epub / mobi / mobi7 / azw3 / all`；输出到新目录，不覆盖原书，不做自动广告删除。详见 [docs/10](docs/10-TXT成书与回归.md)。

### 测试

```sh
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

## 仓库结构

```text
crates/core/      纯 Rust 核心：编码、正则/字面校对、格式整理、差异撤销、分章、EPUB2、Kindle、成书
crates/app/       GPUI 桌面应用（M2 原型）
gpui-probe/       GPUI + 中文 IME + 大文本性能探针（独立工程，含 vendored gpui 补丁）
docs/             调研、规格、审查、回归与里程碑文档（见下）
patches/          Arke 对 gpui-pre 的 Apache-2.0 补丁序列归档
```

## 文档索引

| 文档 | 内容 |
| --- | --- |
| [01 技术选型与调研](docs/01-技术选型与调研报告.md) | GPUI vs Tauri 实测、性能基线 |
| [02 GPUI 中文输入法接入](docs/02-GPUI中文输入法接入指南.md) | IME 协议与 Arke 补丁 |
| [03 架构设计与开发规划](docs/03-架构设计与开发规划.md) | 模块、里程碑、验收 |
| [04 macOS 跨平台可行性](docs/04-macOS跨平台可行性验证.md) | mac 移植实测 |
| [05 老工具兼容规格](docs/05-老工具兼容规格.md) | txtFormat / EasyPub 行为规格 |
| [06 EasyPub 深度分析](docs/06-EasyPub深度分析.md) | EPUB2 / MOBI 实物取证 |
| [07 正确性审查与回归](docs/07-正确性审查与回归验证.md) | 数据保护审查与修复 |
| [08 Windows 黑盒对照](docs/08-Windows黑盒对照操作.md) | 老工具差分样本与步骤 |
| [09 格式整理与 Kindle 验证](docs/09-格式整理与Kindle验证.md) | 格式整理、容器核验 |
| [10 TXT 成书与回归](docs/10-TXT成书与回归.md) | 成书链路、真实小说对照 |
| [11 桌面应用 M2 原型](docs/11-桌面应用M2原型.md) | 桌面窗口用法与边界 |
| [12 完整工作流与复刻对照](docs/12-完整工作流与复刻对照.md) | 老工具能力复刻矩阵、工作流、边界 |

## 技术要点

- **大文本**：Rope 缓冲 + 行索引，UTF-8 字节偏移，虚拟滚动；423.5 万字搜索 + 高亮约 52 ms。
- **校对**：PCRE2（可选 JIT）正则 + Aho-Corasick 字面词典；差异预览 + 增量撤销，先预览后应用，不破坏原文。
- **成书**：统一书籍模型 → EPUB2（NCX + HTML 目录 + 文字封面）→ 经本机 Calibre 转 MOBI/AZW3，独立容器结构校验，不凭扩展名判断格式。
- **中文输入**：沿用探针验证过的 GPUI IME 路径（Windows 用 Arke 的 Apache-2.0 补丁副本）。

## 许可证与第三方

- 自有代码 **Apache-2.0**（见 [LICENSE](LICENSE)）。
- `gpui-probe/vendor/` 的 gpui 补丁副本来自 Zed GPUI（Apache-2.0）+ Arke `third_party/` 补丁，保留 Apache-2.0；**不复制 Arke 主程序的 AGPL 源码**。详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
- Calibre / kindlegen 等外部转换器由用户自备，不随仓库分发；txtFormat / EasyPub 仅作行为对标，不内嵌其二进制或受版权保护文本。
