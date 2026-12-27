# 10 TXT 成书与回归

`ng-book` 是命令行成书入口，不需要 GPUI。输入必须是可以解码的纯文本。**默认不做任何清洗/广告删除/纠错/排版**，只分章与成书；需要整理时显式传入 `--plan`（排版方案）、`--review`（错→正词对）、`--additional`（附加分章）、`--convert`（简繁）、`--embed-font`（嵌入字体）、`--epub3`。规则库（custreg/remove）的导入与预览确认在桌面端进行。输出均为新文件，不覆盖原书、已有 EPUB 或目录。

## 快速开始

从工作区根目录运行，准备 Rust 1.88+ 和本机 C 编译工具链。下面两条命令使用仓库内自造样本和不同的新目录，重复运行请换目录。

```sh
# 只生成 EPUB2，不依赖转换器
cargo run --release --locked --bin ng-book -- crates/core/tests/fixtures/txtformat/input.txt target/demo-epub --title 试灯 --author 样本组 --format epub

# 保留 EPUB2 并生成双格式 MOBI（默认）
cargo run --release --locked --bin ng-book -- crates/core/tests/fixtures/txtformat/input.txt target/demo-kindle --title 试灯 --author 样本组
```

发布文件：

| `--format` | 输出（均保留 `book.epub`） |
| --- | --- |
| `epub` | 仅 EPUB2 |
| `mobi`（默认） | `book.mobi`，旧版 + KF8 双格式 |
| `mobi7` | `book-legacy.mobi`，旧格式 |
| `azw3` | `book.azw3`，单 KF8 |
| `all` | 以上四个文件 |

Kindle 模式调用本机可信的 Calibre `ebook-convert`，先用 `--converter` 指定路径，未指定时查看 macOS 标准应用目录或 PATH；Windows 可传完整的 `ebook-convert.exe` 路径。不要把 Windows 版 kindlegen 当作此参数。没有转换器或输出格式与请求不同，命令返回失败，保留已经成功生成的 EPUB；修复后请换新目录再试。这里只调用本机工具，不在仓库中分发 Calibre 或旧工具。

参数 `--title` 默认取文件主名；`--author` 缺省时 EPUB 省略作者字段，但 Calibre 可能在 MOBI 中写入 `Unknown`。已知作者时请显式传 `--author "作者笔名"`。`--encoding` 可选 `auto`、`utf8`、`gb18030`、`utf16le`、`utf16be`。使用严格解码，合法不等于一定猜对；无 BOM 混淆时请手动指定。

## 分章与保真边界

- 默认按去首尾空白的标题行识别“第 N 章/回/节/卷…”和 `Chapter N`；为减少陈述句误判，默认排除以中文句号结尾且章号后没有冒号的行。规则是启发式的，不能保证适用每本小说。
- `--heading '^(?:序言|第[0-9]+章|尾声)'` 完全替换默认表达式。用 Rust `regex`，按行、行首匹配，不支持 PCRE2 环视或反向引用；与 txtFormat 清洗规则、EasyPub .NET 方言不同。
- 标题前的文字或空行单列“序”；没有标题的书保留为“正文”。连续标题保留空章。`Book` 借用原文，拼接各章 `heading` 和 `body` 可逐字节还原 LF 规范文本。
- EPUB2 展示标题去首尾空白。正文每个物理行生成一个 `p`，保留缩进、Tab、空行和段内标点；不保留 TXT 的字节编码、换行字节或末尾终止符区别。不同阅读器对 CSS 和空白的渲染可能不同。
- ZIP 首项 `mimetype` 不压缩，包含 `container.xml`、`content.opf`（manifest、spine、guide）、`toc.ncx`、HTML 目录、文字封面、自有 CSS 和从 0 编号的章节 XHTML。文本转义，XML 非法码点报错，不静默删字。临时文件与目标同目录；Kindle 转换先验证容器版本和分界元数据，再发布最终文件。

## 验证

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

本机有参考 TXT、同名 EasyPub EPUB 和 Calibre 时可额外运行以下命令（macOS shell 示例，替换成实际路径）：

```sh
export NOVEL_GENIUS_REFERENCE_TXT="$PWD/reference/样本.txt"
export NOVEL_GENIUS_EBOOK_CONVERT="/Applications/calibre.app/Contents/MacOS/ebook-convert"
cargo test --locked --lib chapter::tests::reference_txt -- --ignored
cargo test --locked --test book_export -- --include-ignored
```

`book_export` 解析本项目 ZIP 内的 OPF、NCX、HTML 目录及每章 XHTML，核对顺序、目标、标题和逐段正文；自造样本另测 GB18030、XML 转义、空章、已有目录、缺转换器和坏输入。实物测试需使用文档 05 的特定样书，不提交真实小说和生成物。

本机样书为 12,251,070 字节；默认识别 1,577 条标题，含序共 1,578 章。与 EasyPub EPUB 的 1,578 个去边缘空白标题逐项相符，空正文为章节索引 408、425、437、463。生成的 96,121 个正文段落逐行与源 TXT 对照通过；另有 1,577 行用作标题。spine 与 NCX 均 1,580 项（含封面、目录），HTML 目录 1,578 条，ZIP CRC 通过。这只是本书回归，不是原版全部规则等价的证明。

## 2026-12-26 macOS 实测

使用 Calibre 9.21.0 的 macOS 官方镜像，核对 Homebrew 元数据中的 SHA-256 后只读挂载，显式指定 `ebook-convert` 运行，没有安装到系统。通过本项目 `kindle::inspect` 读取三种产物，不依据后缀推断：

| 自造样本文件 | 容器 | 记录数 | 首头版本 | KF8 头索引 |
| --- | --- | ---: | ---: | ---: |
| `book.mobi` | 双格式 | 30 | 6 | 11 |
| `book-legacy.mobi` | 旧格式 | 11 | 6 | 无 |
| `book.azw3` | 单 KF8 | 21 | 8 | 0 |

自造的 20 场景样本生成 7 章，含一个空章。三种文件分别用 Calibre 转回 EPUB 后均找到 C01–C20 标记和 7 个章节目录项。双格式和 KF8 回读另有目录页条目，旧格式没有这个额外条目。

真实样书生成的双格式 `book.mobi` 为 23,590,133 字节、7,879 条记录，旧头版本 6，KF8 头在记录 3,767。与 EasyPub 的记录数不同是正常现象。回转 EPUB 后 NCX 有 1,579 项，含目录页和 1,578 个章节；忽略空白后章节名与顺序相同，章节文件及所引用锚点均存在。此结果不能替代真机点击验证。

**内容差异**：逐章比较原生 EPUB 和 Calibre 回转 EPUB 的 `body` 文本（包括显示标题，去除常规空白），3,848,699 个字符变为 3,848,698 个。唯一差异在从零编号的 `chapter1169`，少一个 `U+200B` 零宽空格。未定位是正向转换还是回读造成，不能声称 MOBI 逐字符无损。CLI 检测到该字符时会提示；原 TXT 与本项目 EPUB 保留它。转换器还可能改变缩进、封面和排版，不能用回转结果覆盖原书。

## Kindle 真机反馈（2026-12-26）

用户在 Kindle 上试读 `reference/book-kindle-full/book.mobi`，确认本书阅读正常、章节跳转正常。此结论仅覆盖该设备上的这份双格式 MOBI，不代表全部机型或每个目录项都经过人工测试。

已知问题：书库作者显示 `Unknown`。核对原 TXT 未找到明确署名，参考 EPUB 和本次 EPUB 均无 `dc:creator`；本次 MOBI 两个头的 EXTH 100 都是 `Unknown`。对照显式传 `--author 样本组` 的自造样本，两处均为 `样本组`。CLI 在未填写作者的 Kindle 导出中给出提示，不自动猜测作者。正式界面导出前应展示可编辑的书名、作者及缺失提示。

**仍待验证**：EPUBCheck（需 Java 运行时）、Windows 实机黑盒差分、其他 Kindle 格式及设备上的分页/字体/封面/跳转、双平台 IME 手测、签名/公证打包。卷章多级目录、图片封面、字体子集化、EPUB3 与完整桌面工作流此后均已实现（见 [12 复刻对照](12-完整工作流与复刻对照.md) 与 [13 §5.1](13-自动化校对与章节整理实施方案.md)）；本节的 Calibre 三格式与真机反馈为 2026-12-26 的历史实测记录。