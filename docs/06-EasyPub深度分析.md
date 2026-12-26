# 06 EasyPub v1.50 深度分析（本体线索与产出样本）

> **审查快照 `3b1a357`**。本文补充 [文档 05 §3](05-老工具兼容规格.md)，不是实现进度报告。M1 未验收，后续回归与进度见 [文档 07](07-正确性审查与回归验证.md)。
> **实物**指可直接读取的文件、元数据或具体输出；**推断**指尚未通过受控实验确认的关系；**计划**指我方实现和验证要求。配置、更新记录和同名文件不能代替一次有操作记录的运行。
> 取证件保留在本地 `reference/`，不入库。只记录事实、格式和必要片段，不搬运反编译代码、真实书籍正文或闭源 CSS 全文。

---

## 1. 取证方法与环境

本次依据 macOS 上的静态分析与已有输出，不以 Windows 本体运行结果作证。原取证环境记录为 Python 3.15，未装 dotnet、ilspycmd 或 monodis。

1. 从 PE 的 CLI 头（DataDirectory[14]）定位 metadata root（BSJB），读取 `#US` 与 `#Strings` 堆，脚本见附录。
2. 核对 SmartAssembly 标记、可读字符串及类型名。能定位保护工具线索，但没有证据说明所有用户字符串、资源或处理逻辑都被加密。
3. 检查 `reference/八十年代渔猎日常.epub` 的 1,587 个 ZIP 条目，包括 1,578 个章节文件；比较样式属性、OPF、NCX、HTML 目录、封面及全部章节的标题与段落分布。
4. 读取 `kindlegen_v2.9.exe` 的原生字符串，区分工具自身的功能线索与 EasyPub 实际传参。
5. 按 PalmDB 记录目录定位两份 Kindle 样本的旧头、分隔记录、KF8 头和 EXTH，再做逐字节比较（§8）。
6. 与 `config.xml`、`ereaders.xml`、`CHANGELOG.txt` 交叉核对。未捕获运行时命令，也没有覆盖所有选项组合。

## 2. 本体保护与技术栈

| 项 | 实物证据 | 解释与限制 |
| --- | --- | --- |
| SmartAssembly | `SmartAssembly` 串 5 处；`#US` 168 B，读到 5 条（`1`、`158`、GUID、`Wrong Header Signature`、`Unknown Header`）；指定明文 `booktitle`、`titlel2`、`line-height`、`kindlegen`、`MyRegExp`、`Created with EasyPub` 未命中 | 有 SmartAssembly 处理痕迹；没有搜到明文，不等于已证明全部加密或静态不可读 |
| 运行时 | `_CorExeMain`、`mscoree.dll`；CHANGELOG 称 v1.50 起需 .NET 4.0 | .NET 应用，版本要求来自更新记录 |
| ZIP | `#Strings` 含 `Ionic.Zip`、`ZipFile`、`CompressionLevel`、`ZipProgressEventType` | 支持使用 DotNetZip 的推断，未追踪具体打包调用 |
| UI | `System.Windows.Forms.Form`、`ListView`、`NativeWindow` | WinForms 线索 |
| 配置 | `EasyPub.Properties.Settings`、`ApplicationSettingsBase`；`config.xml` 的 `XMLVersion=2` | 有 XML 配置，不能据此排除其他设置来源 |
| 嵌入资源 | `.resources` 4 处 | 不能仅凭名称判定压缩、加密方式或内容 |

**计划**：我方用 Rust `zip` 等工具实现 EPUB 打包，按格式和样本结构验证，如 `mimetype` 首条目且不压缩；无需复刻本体保护方式。

---

## 3. config.xml 字段与样本对照

`RecentOptions` 的 XML 注释为「上次的选择」，`AdvancedOptions` 为「高级选项」。下表第二列是**实物值**，不是出厂默认。第三列注明样本现象或待验证解释；即使数值一致，也不能证明这份配置就是产出时的配置，或已找到参数换算公式。

### 3.1 版式与最近选择 RecentOptions

| 字段 | 值 | 样本现象或解释 |
| --- | --- | --- |
| `splitmode` / `splitcount` | 0 / 1 | 分章相关；模式编号及计数生效条件未知（§6） |
| `lineheight` | 125 | 样本段落行高 125% |
| `fontsize` | 120 | 样本段落字号 120% |
| `indent` | 0 | `.a` 首行缩进 0em；文本内另有空格 |
| `margintop` | 5 | 样本段落上距 5px |
| `removeblankline` | 1 | 疑为去空行；需含空行样本对照 |
| `addspace` / `addspacecount` | 1 / 2 | 正文段首可见两个全角空格，原文保留还是新增待验 |
| `textalign` | 0 | 对齐方式，枚举未知；标题样式不能证明正文选项含义 |
| `fonttype` | 3 | 字体方案与 `ereaders.xml` 的对应关系待验 |
| `font_subsetting` | 0 | 字体子集选项；样本不覆盖开启后的行为 |
| `font_customized` / `font_embedded` | 空 | 样本 EPUB 未见字体文件 |
| `forcetextcover` | 1 | 样本为文字封面，包含书名和空作者元素 |
| `coverstyle` | 0 | 高级选项中也出现同值，优先级未知 |
| `titlefont` / `authorfont` | 50 / 25 | 疑为封面字号；样本书名 3em，未验证换算 |
| `simple_reg_p1/p2/p3` | 第 / 2 / 章 | 预定义标题相关，`p2` 枚举未知 |
| `simple_reg_leadingspace` | 1 | 疑为行首空白开关 |
| `simple_reg_ext` / `full_reg` | 空 | 不能判断是否自动套用下拉列表中的表达式 |
| `cssoverwrite` / `savecss` | 0 / 1 | CSS 覆盖和保存选项，实际处理顺序待验 |
| `editor` | notepad.exe | 外部编辑器 |
| `outputfolder` | `D:\Download` | 输出目录 |
| `automark` | -5 | 与过短章标记的关系和单位待验 |
| `machineid` | 0 | 含义未确认 |
| `top/bottom/left/right`、页边距及段上距 `*unit` | 0 | 样本页上下边距为 0，单位枚举未验证 |
| `posx1/posy1/posx2/posy2` | 623/421/200/200 | 疑为窗口位置 |

### 3.2 高级选项 AdvancedOptions

| 字段 | 值 | 含义或验证边界 |
| --- | --- | --- |
| `kindlegenexe` | kindlegen_v2.9.exe | 随附 Windows 转换器文件名 |
| `kindlegencompress` | 1 | 旧头显示 PalmDOC 压缩，不能据此恢复命令参数 |
| `kindlegenoption` | 空 | 是否透传、怎样拆分或转义均未知 |
| `mobistrip` | 1 | 与减体积功能可能相关，实现位置未知 |
| `mobisync` | 1 | 与同步功能可能相关，不证明同步可用 |
| `mobiperiodical` | 0 | 更新记录提及期刊输出，实际处理方式未知 |
| `mobiformat` | 0 | 未建立任何值与单/双格式之间的映射 |
| `mobiforceen` | 0 | 语言相关行为待验 |
| `asinstyle` / `mobiasin` | 0 / 空 | 两份输出 ASIN 不同，来源和生成机制未知 |
| `forceemptychapter` / `emptychapterstyle` | 1 / 1 | 样本保留了无正文编号章，触发规则未知 |
| `enable_htmlrawtag` / `htmlrawtag` | 0 / `##` | 疑为裸 HTML 标记，作用范围待验 |
| `flowsize` | 200 | 疑为分块大小，单位和边界待验 |
| `screenwidth` / `screenheight` | 540 / 720 | 阅读器尺寸，版式换算待验 |
| `tocspace` | 0 | 疑为目录间距或缩进 |
| `outputformat` | 0 | 输出格式编号含义未确认 |
| `outputtosrc` | 0 | 更新记录提及输出到源目录 |
| `silentmode` | 0 | 疑为静默模式 |
| `enable_tempdir` / `tempdir` | 0 / 空 | 临时目录选项 |
| `alwaysontop` | 0 | 更新记录提及窗口置顶 |

---

## 4. CSS 样式与标题分布（实物摘要）

样本 `OEBPS/style.css` 为 3,342 B，注释提及参考老牛中文样式。以下只记录兼容所需的属性和结构，不复制模板。单份输出不能区分固定模板与所有可调参数。

| 作用域 | 样本特征 |
| --- | --- |
| 页面与段落 | 页面上下边距为 0；正文段落字号 120%、行高 125%、上距 5px；`.a` 的首行缩进为 0em |
| 封面 | `booktitle`、`bookauthor` 右对齐、右侧边框装饰，作者块后分页 |
| 标题 | `titletoc` 和标准标题有底色、边框；`single` 标题靠右且上方留白较大 |
| 目录 | `toc`、`tocl1` 至 `tocl4` 表达层级；`subtoc`、`subtoclist` 为子目录样式线索 |
| 插图 | `div.centeredimage` 居中，`img.attpic` 最大宽度 100% |

CSS 中可见 `titlel1` 至 `titlel4` 相关选择器及 `top`、`std`、`single` 变体，不是每个层级都有所有变体。**实际 1,578 个章节标题全部是 `h2#title`**：

| class | 数量 | 样本分布 |
| --- | ---: | --- |
| `titlel2std` | 1,573 | 其余编号章节 |
| `titlel2single` | 5 | 序（`chapter0.html`，有一个段落）及 `chapter408.html`、`chapter425.html`、`chapter437.html`、`chapter463.html`（均无正文段落） |

因此 `single` 既不能简单解释为「前置章」，也不能仅凭这个样本定义成「无正文」。有卷时的层级和选择条件待差分。

---

## 5. EPUB2 产出结构（实物）

### 5.1 通用

- 样本 XHTML、OPF、NCX 有 UTF-8 BOM；`container.xml` 和 CSS 无 BOM。这是输出特征，不是所有 EPUB 的强制要求。
- 章节 XHTML 1.1 DOCTYPE，`xml:lang="zh-CN"`，generator 为 EasyPub v1.50，Content-Type 为 `application/xhtml+xml; charset=utf-8`，引用 `style.css`。
- 章节 `<title>` 去掉外围换行后形如 `chapter N - 0`，N 是文件序号；尾部 `0` 是否为卷索引未确认。

### 5.2 container.xml

根文件为 `OEBPS/content.opf`，`media-type="application/oebps-package+xml"`，容器版本 1.0，命名空间 `urn:oasis:names:tc:opendocument:xmlns:container`。

### 5.3 content.opf 与 guide

- `package version="2.0"`，命名空间 `http://www.idpf.org/2007/opf`，`unique-identifier="bookid"`。
- `dc:identifier` 形如 `easypub-<8hex>`，生成机制未知。`dc:title` 为书名，`dc:date` 仅年份（2026），`dc:rights` 为 Created with EasyPub v1.50，`dc:language` 为 zh-CN。本样本无 `dc:creator`，封面作者元素为空。
- manifest：`ncxtoc`（toc.ncx）、`htmltoc`（book-toc.html）、`css`（style.css）、`cover`（cover.html）、`chapter0..1577`。
- spine：`itemref` 的 `linear="yes"`，顺序 cover → htmltoc → chapter0..1577。
- guide 的三个 reference：

| type | href | title |
| --- | --- | --- |
| cover | cover.html | Cover |
| toc | book-toc.html | Table Of Contents |
| text | chapter0.html | Beginning |

### 5.4 toc.ncx

- DOCTYPE ncx 2005-1，`version="2005-1"`；`cover=cover`、`dtb:uid` 同 OPF identifier、`dtb:depth=1`、`dtb:generator="EasyPub v1.50"`、`dtb:totalPageCount=0`、`dtb:maxPageNumber=0`。
- `docTitle/text` 为书名，`docAuthor/text` 为空。navMap 从封面（playOrder 1）、目录（2）到章节依次递增，章节标签为章标题。

### 5.5 book-toc.html（HTML 目录页）

目录标题 `h2.titletoc`，条目结构为 `div.toc > dl > dt.tocl2 > a`，链接指向 `chapterN.html`。本样本无卷层级，不能据 CSS 推定有卷时的实际 DOM。

### 5.6 cover.html（文字封面）

`body > div` 下为 `h1.booktitle` 和 `h3.bookauthor`，后者为空，无封面图。配置中 `forcetextcover=1`，是否由该项单独决定待验。

### 5.7 章节 XHTML

结构示意（占位文本，非原书内容）：

```html
<body>
  <h2 id="title" class="titlel2std">示例标题</h2>
  <p class="a">　　示例段落</p>
</body>
```

标题行内可含空白，正文段首可见全角空格；不能据此反推切分器和缩进开关。无正文的四个编号章仍有标题和章节文件，验收时应独立检查目录与正文，不能自动丢弃这些章节。

---

## 6. 分章配置与算法边界

- **实物：XML 注释**。`MyRegExp/AdditionalReg` 是「预定义标题 → 附加表达式」下拉选项，`FullReg` 是「正则表达式」下拉选项。前者包含序言、后记、附录等表达式，后者包含中文章节和 Chapter 形式；原式见文档 05 §3.2。
- **实物：更新记录**。提到按长度均分、保存/加载章节信息、手工按行号添加章节、Shift+Delete 删除、过短章标记、章节改名、空章处理和层级目录。这些是不同功能，不等于同一组选项。
- **推断待验**。`simple_reg_p1/p2/p3` 可能组合成预定义标题，`simple_reg_leadingspace` 可能控制行首空白。`AdditionalReg` 不能据此列为独立模式；没有证据确认五模式或 `splitmode` 数值表。`p2=2` 的数字范围、是否使用 .NET 正则及 `RegexOptions.Multiline`、标题归属、卷层级、空章处理和附加表达式的组合方式均未知。
- **计划**。保留原始配置，用自造标题覆盖中英文数字、前导空格、序、卷、相邻标题、末章无正文；每次只改变一个选项，对照切分点和保存的章节信息。

## 7. kindlegen 桥接：原生串与命令行不是同一证据

`kindlegen_v2.9.exe` 的可读原生串包括：

- HTML Tidy 及 accessibility 检查信息；Xalan-C 1.10、Xerces-C 2.8、`opfgenerate.xsl`、`opf_generation_FB.xsl`、XMDF、`validate_opf`、`validate_content`。
- `mobi7-byteoffset`、`mobi8-byteoffset`，以及 `urn:isbn:`、`XalanEXSLTFunctionAsin` 等元数据线索。
- SVG、HTML5、JPEG cleaner、libpng IHDR/zTXt/iCCP 等处理线索。

样本 EXTH 204/205/206 为 200/2/9，与随附 kindlegen v2.9 相符。以上均不能还原 EasyPub 调用顺序、输入文件和实际参数。尤其不能把 `mobistrip`、`mobisync`、`mobiperiodical` 直接翻译成 `-strip`、`-sync`、`-periodical`，也未证实压缩开关映射或 `kindlegenoption` 原样透传。应在 Windows 记录实际命令和转换前后文件，再区分桥接器行为与 EasyPub 后处理。

---

## 8. MOBI / AZW3 容器与差异（实物）

### 8.1 两份样本的记录布局

两者均为 `BOOKMOBI` PalmDB，**8,254 条记录**，零基索引。记录起点由 PalmDB 目录读取，不能把记录号当作字节偏移。

| 记录索引 | 文件字节偏移 | 实物 |
| ---: | ---: | --- |
| 0 | 66,112 | 旧格式头，MOBI `fileVersion=6`，EXTH 18 项；PalmDOC 压缩 2，正文长度字段 17,400,765 |
| 4257 | 10,205,196 | 8 字节 `BOUNDARY`，不是 KF8 头 |
| 4258 | 10,205,204 | KF8 头，MOBI `fileVersion=8`，EXTH 17 项 |
| 8252 | 20,850,956 | 倒数第二条 `DATP`，长度 15,240 B |
| 8253 | 20,866,196 | 最后一条记录，4 B，两文件相同 |

两头的 MOBI 标识均在记录起点后 16 B，头长 264，`mobiType=2`，`textEncoding=65001`（UTF-8）。旧头 `exthFlag=0x850`。旧格式常称 MOBI7，不代表头版本字段是 7。

| EXTH | 样本值或含义 |
| --- | --- |
| 106 / 109 | 年份 2026 / Created with EasyPub v1.50 |
| 113 | ASIN：`.mobi` 为 `B00HZ2W67B`，`.azw3` 为 `B00FQTCOUX`；各文件的新旧头相同 |
| **121** | 仅旧头有，值 **4258**，指向 KF8 头，不是 `BOUNDARY` 本身 |
| 125 | 旧头 1，KF8 头 0 |
| 129 | `kindle:embed:0001` |
| 204 / 205 / 206 / 207 | 200 / 2 / 9 / 0，与 kindlegen v2.9 相符 |
| 501 | `EBOK` |
| 542 | 两头均有的 4 字节字段，两文件间不同，生成关系未知 |

其余可见记录号为 116、524、525、131、535、547。仅记录存在性，不推定所有字段含义。

### 8.2 逐字节比较

每份文件 **20,866,200 B**，有 **9 个不连续差异区间，共 53 字节**。下表为十进制、零基文件偏移，区间包含两端；只列实际不同的字节，不是字段全长。

| 字段或位置 | 偏移 | 差异字节数 |
| --- | --- | ---: |
| PalmDB 创建、修改时间字段 | 39、43 | 2 |
| 两个 MOBI 头的 UID | 66144–66147、10205236–10205239 | 8 |
| 两头 EXTH 542 | 66470–66473、10205562–10205565 | 8 |
| 两头 EXTH 113（ASIN） | 66672–66678、10205752–10205758 | 14 |
| 记录 8252 的 DATP 尾部 | 20866175–20866195 | 21 |

两份文件都是旧格式与 KF8 共存的双格式容器，**不只 ASIN 不同**。最后 21 个差异字节在倒数第二条记录内，不是末记录 padding。不能把 UID、EXTH 542 或 DATP 的差异归因于 ASIN 派生、校验或填充。

### 8.3 不能由样本推出的行为

- 扩展名不能判定内部格式；也不能证明两文件是一次操作同时写出的。
- CHANGELOG v1.50 提到直出单 MOBI7/单 KF8，但两个样本都不是单格式。`mobiformat=0` 只是保存值，**0/1/2 的语义均未确认**。
- 不同的 ASIN 与空的 `mobiasin` 不足以证明随机生成、生成算法、默认前缀或写入者。

### 8.4 对 M3 的影响（计划）

- 以统一书籍模型为内容来源，**优先 MOBI**，并支持 AZW3/KF8、EPUB2 兼容输出和 EPUB3 现代输出。中间 EPUB 按转换器需要生成，不是唯一真源。
- 根据目标格式与桥接器能力选择输出，回读实际头版本、记录边界和元数据。不按未知枚举选格式，不用改扩展名代替转换，不仿造样本 ASIN。
- 随附 `kindlegen_v2.9.exe` 是 Windows PE，**Rosetta 不能直接运行 Windows PE**。Windows 可对照随附工具，macOS 评估原生 Calibre `ebook-convert` 等可用桥接器；缺少工具应明确报告。

---

## 9. 与文档 05 的交叉核对

| 文档 05 | 本文补充 | 核对重点 |
| --- | --- | --- |
| §3.1–3.3 | §2、§3、§6、§7 | 区分静态线索、已保存选项、实际命令和运行时行为 |
| §3.4 | §4、§5 | OPF guide、spine、目录、标题分布与无正文编号章 |
| §3.5 | §8 | 旧头和 KF8 头版本、分隔记录、EXTH 与 53 字节差异归属 |

## 10. 仍存缺口与 M3 验证计划

| 缺口 | 验证途径 |
| --- | --- |
| 分章、数字模式、标题归属、空章和卷层级 | Windows 逐项改变配置，记录界面、保存值、章节列表及目录目标；对照多卷、空章与不同 `top`/`single` 样式 |
| kindlegen 命令与后处理 | 对照 Windows 实际进程命令、日志、中间文件及最终输出，不按字段名猜参数 |
| `mobiformat` 与 ASIN | 分别选择可用格式并重复同一操作，记录配置变化、文件数量、头版本、EXTH 及 DATP；另测显式 ASIN |
| 字体子集与内嵌字体路径 | 用可授权字体切换子集化，结合 `ereaders.xml` 对照资源及缺字情况 |
| 图形封面、插图和 HTML 标记 | 自制带图样本，核对 manifest、引用、尺寸、转义与渲染 |
| 出厂默认值 | 无历史配置的全新环境对照首次运行与保存后的配置 |

**验收门槛**：同一输入先核对章节顺序、正文、空章与跳转，禁止丢字、误删、漏章；MOBI 优先检查实际容器与 EXTH，再用 Kindle Previewer 或真机验证封面、目录、字体。EPUB2/3 分别验证 OPF、目录、XHTML、关键样式及 EPUBCheck 零 error。时间戳、标识符等差异应单独记录，不用整包字节相等替代内容正确性。

---

## 附：本地取证件（不入库）

- `reference/_unpack/easypub_extract.py`：PE 与 .NET metadata 堆解析脚本。
- `reference/_unpack/easypub_strings.txt`：`#US`（5 条）和 `#Strings`（4,044 条）提取结果。
- `reference/_unpack/easypub_epub_sample/`：container、OPF、NCX、目录、封面、样式及章节抽样（0/1/2/789/1577）。章节分布统计依据完整 EPUB，不能只看抽样。
