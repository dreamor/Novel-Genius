# 两款老工具功能规格（txtFormat V2.10 · EasyPub v1.50）

> 本文是两款老工具的**事实性功能文档**，由原《05-老工具兼容规格》与《06-EasyPub深度分析》去重合并而成，作为兼容对标的唯一行为规格依据。本项目的当前状态见 [../STATUS.md](../STATUS.md)，历史工程记录与验收证据见 [../history/engineering-plan.md](../history/engineering-plan.md)，总体设计见 [../DESIGN.md](../DESIGN.md)。
>
> **认知标签与证据边界**（全文沿用，不得混淆）：
> - **实物**：明文说明、配置、静态字符串或具体输出样本。帮助文档描述的行为不等于已运行 Windows 本体验证；**配置值≠出厂默认**；更新记录（CHANGELOG）≠行为证明。
> - **推断**：尚未通过受控实验确认的关系，须做差分验证；**候选名≠可执行规则**。
> - **计划**：我方设计与验证要求，不能反推老工具行为。
>
> **法律边界**：只提取事实性规则、格式与行为规格，不逐行搬运反编译代码、小说正文或闭源样式表全文。原软件、规则库与受版权文本仅留在本机 `reference/`（gitignored），不提交、不上传；规则与词典从用户本机导入，不内置分发。

---

## 目录

- 上篇 txtFormat 文本校对 V2.10
  - [1. 编码、换行与正则语法](#1-编码换行与正则语法)
  - [2. 外部规则文件：custreg / remove / custerr / replace](#2-外部规则文件custreg--remove--custerr--replace)
  - [3. 「格式整理」11 项逐项规格](#3-格式整理11-项逐项规格)
  - [4. 内置预设与词典：静态候选取证](#4-内置预设与词典静态候选取证)
  - [5. 批处理、章节整理与界面行为](#5-批处理章节整理与界面行为)
- 下篇 EasyPub v1.50
  - [6. 运行环境与技术栈](#6-运行环境与技术栈)
  - [7. 分章配置与算法边界](#7-分章配置与算法边界)
  - [8. config.xml 结构与实物值](#8-configxml-结构与实物值)
  - [9. 章节树管理与校验线索](#9-章节树管理与校验线索)
  - [10. 目录：NCX 与 HTML 目录页](#10-目录ncx-与-html-目录页)
  - [11. 排版样式与标题变体](#11-排版样式与标题变体)
  - [12. 封面](#12-封面)
  - [13. EPUB2 实物结构取证](#13-epub2-实物结构取证)
  - [14. MOBI / AZW3 实物取证](#14-mobi--azw3-实物取证)
  - [15. 字体子集化与 ereaders.xml](#15-字体子集化与-ereadersxml)
  - [16. kindlegen v2.9 桥接线索](#16-kindlegen-v29-桥接线索)
  - [17. 期刊与同步（Whispersync）线索](#17-期刊与同步whispersync线索)
- [附：取证方法、实物清单与法律边界](#附取证方法实物清单与法律边界)

---

# 上篇 txtFormat 文本校对 V2.10

## 1. 编码、换行与正则语法

- **实物**：随附规则与说明文件（`custreg.txt`、`remove.txt`、帮助文档）均为 **GB18030** 编码；`custreg.txt` 为 **CRLF** 行尾。规则文本同时含显式 `\r\n` 与 `\n`，不能机械改写为同一种模式。
- **实物**：规则可见 `(?<=…)` 后顾、`(?!…)` 前瞻、`(?:…)` 非捕获、模式内 `\1` 反向引用、`[\x4e00-\x9fa5]`、全角数字 `０-９` 等写法。**原正则引擎及选项未知**，不能凭语法判定为 PCRE，也不能假设各引擎对码点转义的解释相同。
- **帮助说明（实物）**：替换用 `$n` 引用捕获组，按左括号顺序编号，未引用的组可以省略。示例：`【([一二三四五六七八九十].{0,6})、(.*?)】` → `第$1章 $2`。模式内 `\1` 不证明替换串也接受 `\1`。
- **换行陷阱（推断，差分须覆盖）**：双行合并规则在 CRLF 文本中，`[^”。！？…]` 可消耗 `\n` 前的 `\r`；先转 LF 后，回溯会把最后一个正文字符留给这个未捕获的字符类，`$1$2` 因而漏字。例如自造输入 `“甲乙\r\n丙丁”` 应保留为 `“甲乙丙丁”`，直接在 LF 上跑原式可能得到 `“甲丙丁”`。这是换行转换引入的错误，**不是老软件已证实的行为**；CRLF、LF 和混合换行都要验证，禁止把丢字写成正确预期。
- **计划**：用 PCRE2 JIT 做兼容实现，逐条验证字符类、锚点、跨行、捕获和替换；换行适配应保持捕获内容和原文区间可逆。替换串保留原串，区分换行、转义反斜杠和 `$n` 引用，用实际输出验证展开顺序，不能以编译成功判定替换正确。

## 2. 外部规则文件：custreg / remove / custerr / replace

### 2.1 custreg.txt：三行格式与执行策略

**实物**：`custreg.txt` 2,033 B，按 GB18030 解码 **63 行 = 21 × 3**，CRLF 行尾，最后一行也有终止符，没有额外的分隔行。帮助文档第 706–709 行明确三行格式：

```text
<说明，显示于下拉列表，冒号不是必要分隔符>
<正则表达式>
<替换内容，保留空行表示删除匹配内容>
```

- **解析约束**：读取时必须先取满三行，不能过滤空行。若容忍组间空行，只在期待下一条说明时处理；缺第三行须报错，不能当成删除。
- **实物双行规则样例**（引号内硬回车合并）：

```text
引号引住的多行硬回车的处理(双行):
(“[^”“\n]{0,})[^”。！？…]\n(?:[ 　\t]+)?([^”“\n]{0,}”)
$1$2
```

- **覆盖范围（实物说明）**：引号内双至五行及非引号硬回车、补「第」「章」、标题去点、不规则/同行重复章节、提取章节前后行、引号独行、连续句号、添加页码、提取建议行/的得地行、右引号前补叹号、超长段落、重复行、冒号后引号合并或补全。另有《自定义正则合集功能介绍.txt》（6,038 B）给出 17 条规则的示例与用法。
- **文件语义**：21 条中 **15 条非空替换、6 条空替换**。按帮助说明，执行替换时这 6 条都是删除；文件没有独立的高亮标志。
- **转义（实物）**：可见 `$1章 $2\r\n` 等字面转义，须按 §1 的计划验证展开。
- **计划（我方启发式，不是文件语义）**：按「查找/提取」名前缀把其中 5 条（章节前后行、建议行、的得地行、超长段落、重复行）建议为 Highlight，「同行重复章节」为 Delete；分别保留原始替换与执行策略，明确提示差异，删除前预览确认，高亮不得修改文本。
- **边界**：既有自检（21 条可编译、1,202 行可解析）只说明导入通路可用，不代表语义等价或行为验证通过。

### 2.2 remove.txt：字面删除清单

- **帮助 §二（实物流程）**：勾选正则且表达式合法时可收集匹配串；查找和替换框均空时使用默认广告规则。检查结果写入 `remove.txt`，由用户逐行检查，尤其核对首尾是否夹带正文，再执行「自定义替换」删除相符内容。**检查和删除是两个动作**。
- **实物**：41,190 B，**1,202 行**，包含方括号、网址、标点等；其中 **38 行**与去掉首尾空白后的结果不同。**词条不是正则**。解析时去掉行终止符即可，**不得强制 `trim`**，否则会扩大删除范围。空串不得作为删除模式，纯空白或可疑词条应单独提示。
- **计划**：用 Aho-Corasick 做多模式字面匹配，预览命中区间；对前后空白、重复和重叠词条单测，不把扫描命中等同于已授权删除。

### 2.3 custerr.txt / replace.txt：仅文件名线索

**实物**：静态扫描仅见 `custerr.txt`、`replace.txt` 文件名，未确认结构、编码、用途或替换方向，**不能据此承诺导入格式**。取得真实样例后再定义导入规则，并核对词对方向与上下文（错字词典线索见 §4）。

## 3. 「格式整理」11 项逐项规格

**实物说明**：帮助文档《关于 txtFormat (正则表达式).txt》（32,730 B，GB18030）第 109–134 行。以下按文档顺序列出，**不表示已验证内部执行顺序或默认开关**；阈值与例外照录原文要点。

1. **去行尾空白**：去除每行行尾的半角空格、全角空格和制表符。
2. **句号分段**：若选「以句号为段落标记重新分段」，遇句号提行。
3. **标点转换**：按设置转换标点（如半角与全角互转）。**例外（不转换）**：数字间的小数点、英文字符间的标点、`/-*|\c1=^@,#&[]<>`（照录）及空格；`http` 后的 `:`、数字和字母后的 `;`、数字和字母前后的 `.?%` 也不转换。
4. **去行内空格**：按设置去除**非标题行**中的空格。注意：行首缩进单位（Tab、半角或全角空格）和 Tab/Shift+Tab 增减缩进属于编辑设置，**不是本项**。
5. **硬回车处理**：若行尾不是正常的行终止符，且行长大于设定长度，将此行续写到前一行尾部。**阈值单位和终止符集合待验证**。
6. **十进制字符码还原**：把十进制字符码（如 `#29234;`、`&#29234;`，`&`、`#` 也可能为全角）转换成相应中文字符。
7. **去广告**：去除可识别的广告文本。
8. **排版样式**：按设置应用文档排版样式。
9. **屏蔽码还原**：还原简单的屏蔽码。
10. **拼音还原**：还原带音调的汉语拼音。
11. **标点规范化**：规范化常见标点符号。

**计划**：做成可单独预览的结构化预设，区分第 3 项标点转换与第 11 项规范化；广告、屏蔽码、拼音等有歧义的命中须复核。11 项的实际开关与执行次序仍待 Windows 差分（见附录取证缺口）。

## 4. 内置预设与词典：静态候选取证

- **取证范围（实物）**：对 UPX 加壳的 `txtFormat2.10.exe`（2.25 MB）副本解包（**2,255,360 → 5,787,136 B**），按奇偶偏移扫描 UTF-16LE，在约 **4.81M–4.87M** 字节区间收集候选。提取件 `_unpack/txtformat_builtin_presets.txt`（99 KB，带偏移）中 **2,369 个候选串 → 96 个前缀命中 → 87 个候选名**，包含截断片段和非规则字符串。**不是 96 条完整预设**，也不能从相邻位置认定名称、正则、替换一一对应。
- **可检索主题（核对线索，不是可直接执行的规则库）**：广告、更新时间/字数、半角标点、括号、叠字、分隔线、章末干扰、缺章号、重复章名/重复行、标题空格、的得地、拼音、硬回车、空白行、引号、PS、日期、网址、HTML、OCR 修正、按条件筛行、章节顶格、句号分段、数字或 Chapter 标题改写等。
- **错字与敏感词（实物+边界）**：约 **2.5M–3.3M** 区域的约 **2.8 万个三字串**不是 2.8 万组完整词对。相邻片段不能证明替换方向、上下文或词典完整性。`_unpack/txtformat_typo_dict_sample.txt`（20 KB）只是三字串抽样，不是完整词典，不能直接用于自动替换。
- **其他字符串线索（实物，调用关系未验证）**：简繁相关标签 **GBK2GB、BIG52GB、GB2BIG5、GB2GBK**；AkelEdit/AkelPad、`AkelFiles\AkelUpdater.exe`、`db.db`、SQL 片段、UMD/DOC/JAR/CHM/HTML/PDF/MOBI/RTF 和 `desilx.exe` 等。
- **计划**：逐条比对帮助示例、Windows 下拉项、实际模式、替换串和输入输出；未核实的候选不自动启用，不随产品分发。简繁转换列为远期可选项。

## 5. 批处理、章节整理与界面行为

### 5.1 「章节整理 / 文件分割」规格（帮助 §八、§九与实机界面）

**实物证据**：`关于 txtFormat (正则表达式).txt` 第 714–729、738–744 行；`TxtFormat使用方法.jpg` 的「文件分割/章节整理」对话框；`自定义正则合集功能介绍.txt` 第 3–7、10、11 项；v2.10 实机菜单与「格式整理选项」「快速审核」对话框。

| 老工具功能 | 行为与风险 |
| --- | --- |
| 章节名正则 + 重新获取章节名 | 默认 `第[一二三四五六七八九十○零百千0-9０-９]{1,12}(章\|节\|節\|回\|集\|部\|卷)`，可自定义；生成章节列表 |
| 章节列表三列 | 章节标题、章节大小、顺序；顺序号后带 `???` 表示短章、重号、不规范标题等需核对 |
| 规范化章节标题 | `第032章`、`第０３２章`、`第零三二章` → `第三十二章`；保留数值与副标题 |
| 章节序数中文↔数字转换 | 中文/数字单选切换，只改标题不重排 |
| 重排章节顺序（2012-09-30） | 按章号恢复顺序，修复倒序；重号须人工判断 |
| 删除选定章节 | 连标题带正文一起删除，用于删重复章；不可自动授权 |
| 导出章节标题列表 | 导出清单供人工核对 |
| 按指定大小分割文件 | 按 MB/KB 或指定大小切分输出文件 |
| 章节检查 | 重复、缺失、异常长短、标题前后行广告 |
| 章节辅助正则 | 缺「章」/缺「第」、去标题点号、不规则/同行重复章节、章节前后空行、章节前后行提取 |

### 5.2 格式整理选项对话框（实机）

数值/英文字符/标点符号各自可选择全角、半角或不转换；段落间「隔一行/不隔行/不处理」；「文档中包含有广告」「自动处理硬回车」+ 行宽；行首缩进（半角空格/全角空格/制表符/无缩进）+ 个数；文件排序（按文件名/按文件名中的数字）；处理子目录中的文件。

### 5.3 快速审核对话框（实机，18 项）

防和谐间隔符、半角标点符号、硬回车、繁体字、字母串、含 PS 的行、【】/各种括号/不匹配括号、重复章节名、拼音、干扰符、中文间空格、不常见特殊字符、引号不匹配、不规则标点、HTML 标识、数字串。

### 5.4 编辑/查看菜单（实机）

撤销/恢复、剪切/复制/粘贴、删除/全选、转到、上下查找、插入符号/日期、选择与缩进（Tab/Shift+Tab、空格/Shift+Space、去首字符、去尾空格、大小写转换）、换行符格式（DOS/Unix/Mac）；字体/背景色/文字色、只读、自动换行、总在最前、状态栏、阅读模式/整理模式、自动卷屏、显示水线、统计选定(全部)内容；串替换的查找上一个/下一个、替换此处、全部替换、全部替换选定、批处理所有文件、区分大小写、编码转换（utf8/Ansi/Unicode）与多格式转换按钮组。

### 5.5 批处理与其他交互

- **实物（帮助文档）**：自定义规则的说明行显示于**下拉列表**；「查找/替换」两个输入框均空时触发默认广告规则；「自定义替换」是独立执行动作，与检查（生成 `remove.txt`）分离。
- **实物（编辑设置）**：行首缩进单位可选 Tab、半角或全角空格；Tab/Shift+Tab 增减缩进（属编辑设置，见 §3 第 4 项辨析）。
- **待验证**：11 项格式整理的内部执行顺序与出厂默认值、撤销行为的逐例语义，仍须在 Windows 本体上逐项差分记录。
- **计划**：黑盒差分时比较命中区间、捕获、替换、未命中正文及撤销结果，覆盖 CRLF/LF/混合换行、空替换与高亮、边缘空白、全半角、硬回车及重叠规则；未经确认的删除、丢字或无关正文改动一律视为不兼容，总体相似率不能抵消单例错误。

---

# 下篇 EasyPub v1.50

## 6. 运行环境与技术栈

| 项 | 实物证据 | 解释与限制 |
| --- | --- | --- |
| SmartAssembly | `SmartAssembly` 串 5 处；`#US` 堆 168 B，仅 5 条（`1`、`158`、GUID、`Wrong Header Signature`、`Unknown Header`）；指定明文 `booktitle`、`titlel2`、`line-height`、`kindlegen`、`MyRegExp`、`Created with EasyPub` 未命中 | 有 SmartAssembly 处理痕迹；没搜到明文不等于已证明全部加密或静态不可读 |
| 运行时 | `_CorExeMain`、`mscoree.dll`；CHANGELOG 称 v1.50 起需 **.NET 4.0** | .NET 应用（`EasyPub.exe` 1.26 MB）；版本要求来自更新记录，非运行验证 |
| ZIP | `#Strings` 含 `Ionic.Zip`、`ZipFile`、`CompressionLevel`、`ZipProgressEventType` | 支持使用 DotNetZip 的**推断**，未追踪具体打包调用 |
| UI | `System.Windows.Forms.Form`、`ListView`、`NativeWindow` | WinForms 线索 |
| 配置 | `EasyPub.Properties.Settings`、`ApplicationSettingsBase`；`config.xml` 的 `XMLVersion=2` | 有 XML 配置，不能据此排除其他设置来源 |
| 嵌入资源 | `.resources` 4 处 | 不能仅凭名称判定压缩、加密方式或内容 |

**正则方言（推断待验）**：可能使用 .NET 正则；逐行扫描还是全文匹配、是否启用 `RegexOptions.Multiline` 均未确认。导入时保留原表达式，测试锚点、空白、命名组等差异，不能直接假定 PCRE2 等价。

## 7. 分章配置与算法边界

**实物**：`config.xml`（3,294 B，UTF-8 BOM）中的分章表达式原文：

```xml
<MyRegExp>
  <AdditionalReg>
    <data>^\s*(简介|序言|序[1-9]|序曲|简介|后记|尾声)</data>
    <data>^\s*(前言|自序|附录)</data>
  </AdditionalReg>
  <FullReg>
    <data>^\s*[第卷][0123456789一二三四五六七八九十零〇百千两]*[章回部节集卷].*</data>
    <data>^\s*Chapter\s*[0123456789]*</data>
  </FullReg>
</MyRegExp>
```

- **实物（XML 注释）**：`AdditionalReg` 是「预定义标题 → 附加表达式」下拉选项，`FullReg` 是「正则表达式」下拉选项。**附加表达式不是已证实的独立切分模式**。
- **实物（RecentOptions）**：`splitmode=0`、`splitcount=1`、`simple_reg_p1/p2/p3=第/2/章`、`simple_reg_leadingspace=1`、`simple_reg_ext`/`full_reg` 为空。**不能据此建立五模式枚举或确定数字模式含义**；空值也不能判断是否自动套用下拉列表中的表达式。
- **推断待验**：`simple_reg_p1/p2/p3` 可能组合成预定义标题，`simple_reg_leadingspace` 可能控制行首空白；`p2=2` 的数字范围、标题归属（标题归上章还是下章）、卷层级、空章处理和附加表达式的组合方式均未知。
- **实物（CHANGELOG，功能存在≠同一组选项）**：按长度均分分段、保存/加载章节信息、手工输入行号加章、Shift+Delete 彻底删章、标记过短章。这些是不同功能，不等于都属于 `splitmode`。
- **计划**：保留原始配置，用自造标题覆盖中英文数字、前导空格、序、卷、相邻标题、末章无正文；每次只改变一个选项，对照切分点和保存的章节信息。

## 8. config.xml 结构与实物值

`RecentOptions` 的 XML 注释为「上次的选择」，`AdvancedOptions` 为「高级选项」。下表第二列是**实物值，不是出厂默认**；即使数值与样本一致，也不能证明这份配置就是产出时的配置，或已找到参数换算公式。CHANGELOG 说明版式「X」表示使用阅读器默认值。

### 8.1 RecentOptions（版式与最近选择）

| 字段 | 值 | 样本现象或解释 |
| --- | --- | --- |
| `splitmode` / `splitcount` | 0 / 1 | 分章相关；模式编号及计数生效条件未知（§7） |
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
| `simple_reg_ext` / `full_reg` | 空 | 不能判断是否自动套用下拉表达式 |
| `cssoverwrite` / `savecss` | 0 / 1 | CSS 覆盖和保存选项，实际处理顺序待验 |
| `editor` | notepad.exe | 外部编辑器 |
| `outputfolder` | `D:\Download` | 输出目录 |
| `automark` | -5 | 与过短章标记的关系和单位待验 |
| `machineid` | 0 | 含义未确认 |
| `top/bottom/left/right` 及段上距 `*unit` | 0 | 样本页上下边距为 0，单位枚举未验证 |
| `posx1/posy1/posx2/posy2` | 623/421/200/200 | 疑为窗口位置 |

### 8.2 AdvancedOptions（高级选项）

| 字段 | 值 | 含义或验证边界 |
| --- | --- | --- |
| `kindlegenexe` | kindlegen_v2.9.exe | 随附 Windows 转换器文件名 |
| `kindlegencompress` | 1 | 旧头显示 PalmDOC 压缩，不能据此恢复命令参数 |
| `kindlegenoption` | 空 | 是否透传、怎样拆分或转义均未知 |
| `mobistrip` | 1 | 与减体积功能可能相关，实现位置未知 |
| `mobisync` | 1 | 与同步功能可能相关，不证明同步可用（§17） |
| `mobiperiodical` | 0 | 更新记录提及期刊输出，实际处理方式未知（§17） |
| `mobiformat` | 0 | 未建立任何值与单/双格式之间的映射（§14） |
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

## 9. 章节树管理与校验线索

- **实物（CHANGELOG）**：章节改名、保存/加载章节信息、手工按行号添加章节、**Shift+Delete 彻底删章**、过短章标记（配置 `automark=-5`，单位待验）、空章处理和层级目录。功能存在不代表已运行验证。
- **实物（样本）**：无正文的四个编号章（§11）仍有标题和章节文件；配置 `forceemptychapter=1`、`emptychapterstyle=1`。校验时应独立检查目录与正文，**不能自动丢弃这些章节**。
- **待验证**：有卷时的层级结构与标题样式选择条件、空章触发规则、章节信息与切分结果的保存格式。
- **计划（验收原则）**：同一输入先核对章节顺序、正文完整性、空章与跳转，禁止丢字、误删、漏章；差异须可定位且有解释。

## 10. 目录：NCX 与 HTML 目录页

**实物（样本 `OEBPS/toc.ncx`，251,548 B）**：

- DOCTYPE ncx 2005-1，`version="2005-1"`；`cover=cover`、`dtb:uid` 同 OPF identifier、`dtb:depth=1`、`dtb:generator="EasyPub v1.50"`、`dtb:totalPageCount=0`、`dtb:maxPageNumber=0`。
- `docTitle/text` 为书名，`docAuthor/text` 为空。navMap 从封面（playOrder 1）、目录（2）到章节依次递增，章节标签为章标题。

**实物（样本 `OEBPS/book-toc.html`，133,476 B）**：目录标题 `h2.titletoc`，条目结构 `div.toc > dl > dt.tocl2 > a`，链接指向 `chapterN.html`。本样本无卷层级，**不能据 CSS 推定有卷时的实际 DOM**。CSS 中 `toc`、`tocl1`–`tocl4`、`subtoc`、`subtoclist` 为层级与子目录样式线索；`tocspace=0` 疑为目录间距或缩进。

## 11. 排版样式与标题变体

- **实物**：程序目录 `css/…autosave….css` 仅 3 B（BOM 占位），产出样式以 EPUB 内 `OEBPS/style.css`（**3,342 B**）为准，注释提及参考老牛中文样式。只记录兼容所需的属性与结构，不复制模板；单份输出不能区分固定模板与所有可调参数。

| 作用域 | 样本特征 |
| --- | --- |
| 页面与段落 | 页面上下边距 0；正文段落字号 120%、行高 125%、上距 5px；`p.a` 首行缩进 0em（缩进可由文本中的两个全角空格提供） |
| 封面 | `booktitle`、`bookauthor` 右对齐、右侧边框装饰，作者块后分页 |
| 标题 | `titletoc` 和标准标题有底色、边框；`single` 标题靠右且上方留白较大 |
| 目录 | `toc`、`tocl1`–`tocl4` 层级；`subtoc`、`subtoclist` 子目录线索 |
| 插图 | `div.centeredimage` 居中，`img.attpic` 最大宽度 100%（尺寸限制） |

- **标题变体（实物）**：CSS 可见 `titlel1`–`titlel4` 选择器及 `top`、`std`、`single` 变体，**不是每个层级都有所有变体**。实际 **1,578 个章节标题全部是 `h2#title`**：

| class | 数量 | 样本分布 |
| --- | ---: | --- |
| `titlel2std` | 1,573 | 其余编号章节 |
| `titlel2single` | 5 | 序（`chapter0.html`，有一个段落）及 `chapter408.html`、`chapter425.html`、`chapter437.html`、`chapter463.html`（均无正文段落） |

- **边界**：`single` 既不能简单解释为「前置章」，也不能仅凭这个样本定义成「无正文」；有卷时的层级和选择条件待差分。
- **计划**：只比对属性与结构，自行实现参数化样式，不搬运闭源 CSS 全文。

## 12. 封面

- **实物（样本 `OEBPS/cover.html`，565 B）**：`body > div` 下为 `h1.booktitle` 和 `h3.bookauthor`，后者为空，**无封面图**（文字封面）。样本书名字号 3em。
- **配置对照**：`forcetextcover=1`、`coverstyle=0`、`titlefont=50`、`authorfont=25`；是否由 `forcetextcover` 单独决定文字封面、字号换算公式均待验证。OPF 中本样本无 `dc:creator`，与空作者元素一致。
- **待验证**：图形封面路径（自制带图样本核对 manifest、引用、尺寸与渲染）。

## 13. EPUB2 实物结构取证

样本为同一本书的 EPUB 2.0 输出（6.99 MB，1,587 个 ZIP 条目，其中 1,578 个章节文件）。

### 13.1 文件清单（实物）

```text
mimetype                       (20 B, application/epub+zip, Stored 首条目)
META-INF/container.xml         (241 B → OEBPS/content.opf)
OEBPS/content.opf              (202,934 B, package version=2.0, unique-identifier=bookid)
OEBPS/toc.ncx                  (251,548 B, depth=1)
OEBPS/book-toc.html            (133,476 B, HTML 目录页)
OEBPS/cover.html               (565 B, 文字封面)
OEBPS/style.css                (3,342 B)
OEBPS/chapter0.html … chapter1577.html
```

### 13.2 字节与编码细节（实物）

- 样本 XHTML、OPF、NCX 有 **UTF-8 BOM**；`container.xml` 和 CSS **无 BOM**。这是输出特征，不是所有 EPUB 的强制要求。
- `mimetype` 为首条目且 **Stored 不压缩**（20 B）。
- `container.xml`：根文件 `OEBPS/content.opf`，`media-type="application/oebps-package+xml"`，容器版本 1.0，命名空间 `urn:oasis:names:tc:opendocument:xmlns:container`。
- 章节 XHTML 1.1 DOCTYPE，`xml:lang="zh-CN"`，generator 为 EasyPub v1.50，Content-Type `application/xhtml+xml; charset=utf-8`，引用 `style.css`。
- 章节 `<title>` 去掉外围换行后形如 `chapter N - 0`，N 是文件序号；**尾部 `0` 是否为卷索引未确认**。

### 13.3 content.opf 与 guide（实物）

- `package version="2.0"`，命名空间 `http://www.idpf.org/2007/opf`，`unique-identifier="bookid"`。
- `dc:identifier id="bookid"` 形如 **`easypub-<8位hex>`**，生成机制未知。`dc:title` 为书名，`dc:date` 仅年份（2026），`dc:rights` 为 `Created with EasyPub v1.50`，`dc:language` 为 `zh-CN`；本样本无 `dc:creator`。
- manifest：`ncxtoc`（toc.ncx）、`htmltoc`（book-toc.html）、`css`（style.css）、`cover`（cover.html）、`chapter0..1577`。
- spine：`itemref` 的 `linear="yes"`，顺序 **cover → htmltoc → chapter0..1577**。
- guide 三个 reference：

| type | href | title |
| --- | --- | --- |
| cover | cover.html | Cover |
| toc | book-toc.html | Table Of Contents |
| text | chapter0.html | Beginning |

### 13.4 章节 XHTML 结构示意（占位文本，非原书内容）

```html
<body>
  <h2 id="title" class="titlel2std">示例标题</h2>
  <p class="a">　　示例段落</p>
</body>
```

标题行内可含空白，正文段首可见全角空格；**不能据此反推切分器和缩进开关**。NCX 细节见 §10。

## 14. MOBI / AZW3 实物取证

### 14.1 双格式容器与记录布局（实物）

同名 `.mobi` 与 `.azw3` 各 **20,866,200 B**，均为 `BOOKMOBI` PalmDB，**8,254 条记录**，零基索引。记录起点由 PalmDB 目录读取，**不能把记录号当作字节偏移**。两份文件都是旧格式与 KF8 共存的**双格式容器**。

| 记录索引 | 文件字节偏移 | 实物 |
| ---: | ---: | --- |
| 0 | 66,112 | 旧格式头，MOBI `fileVersion=6`，EXTH 18 项；PalmDOC 压缩 2，正文长度字段 17,400,765 |
| 4257 | 10,205,196 | 8 字节 `BOUNDARY`，**不是 KF8 头** |
| 4258 | 10,205,204 | KF8 头，MOBI `fileVersion=8`，EXTH 17 项 |
| 8252 | 20,850,956 | 倒数第二条 `DATP`，长度 15,240 B |
| 8253 | 20,866,196 | 最后一条记录，4 B，两文件相同 |

两头的 MOBI 标识均在记录起点后 **16 B**，头长 **264**，`mobiType=2`，`textEncoding=65001`（UTF-8）。旧头 `exthFlag=0x850`。旧格式常称 MOBI7，**不代表头版本字段是 7**。

### 14.2 EXTH 字段（实物）

| EXTH | 样本值或含义 |
| --- | --- |
| 106 / 109 | 年份 2026 / Created with EasyPub v1.50 |
| 113 | ASIN：`.mobi` 为 `B00HZ2W67B`，`.azw3` 为 `B00FQTCOUX`；各文件的新旧头相同 |
| **121** | 仅旧头有，值 **4258**，指向 KF8 头记录，**不是 `BOUNDARY` 记录本身** |
| 125 | 旧头 1，KF8 头 0 |
| 129 | `kindle:embed:0001` |
| 204 / 205 / 206 / 207 | 200 / 2 / 9 / 0，与随附 kindlegen v2.9 相符 |
| 501 | `EBOK` |
| 542 | 两头均有的 4 字节字段，两文件间不同，生成关系未知 |

其余可见记录号为 116、524、525、131、535、547。仅记录存在性，不推定所有字段含义。

### 14.3 逐字节比较：53 字节差异（实物）

两文件等长，有 **9 个不连续差异区间，共 53 字节**。下表为十进制、零基文件偏移，区间包含两端；只列实际不同的字节，不是字段全长。

| 字段或位置 | 偏移 | 差异字节数 |
| --- | --- | ---: |
| PalmDB 创建、修改时间字段 | 39、43 | 2 |
| 两个 MOBI 头的 UID | 66144–66147、10205236–10205239 | 8 |
| 两头 EXTH 542 | 66470–66473、10205562–10205565 | 8 |
| 两头 EXTH 113（ASIN） | 66672–66678、10205752–10205758 | 14 |
| 记录 8252 的 DATP 尾部 | 20866175–20866195 | 21 |

**不只 ASIN 不同**：最后 21 个差异字节在倒数第二条记录（DATP）内，不是末记录 padding。不能把 UID、EXTH 542 或 DATP 的差异归因于 ASIN 派生、校验或填充。

### 14.4 不能由样本推出的行为（边界）

- 扩展名不能判定内部格式；也不能证明两文件是一次操作同时写出的。
- CHANGELOG v1.50 提到直出单 MOBI7/单 KF8，但两个样本都不是单格式。`mobiformat=0` 只是保存值，**0/1/2 的语义均未确认**；单格式能力须另做受控差分。
- 不同的 ASIN 与空的 `mobiasin` 不足以证明随机生成、生成算法、默认前缀或写入者。
- **计划**：回读实际头版本、记录边界和元数据验证输出；不按未知枚举选格式，不用改扩展名代替转换，不仿造样本 ASIN；时间戳、标识符等差异单独记录，不用整包字节相等替代内容正确性。容器验证后再用 Kindle Previewer 或真机验证目录、封面和字体。

## 15. 字体子集化与 ereaders.xml

- **实物**：`ereaders.xml`（1,728 B，UTF-8 BOM）按设备映射 `res:///…` 字体路径（Nook、SONY 等阅读器）。
- **实物（CHANGELOG）**：v1.0 起不再需要外部 SubsetFont.exe；具体子集化流程待验证。
- **配置对照**：`font_subsetting=0`、`font_customized`/`font_embedded` 为空、`fonttype=3`；样本 EPUB 未见字体文件，不覆盖开启子集化后的行为。
- **计划**：用可授权字体切换子集化，结合 `ereaders.xml` 对照资源引用及缺字情况；字体与词典一样从用户本机获取，不内置分发受版权字体。

## 16. kindlegen v2.9 桥接线索

- **实物**：随附 `bin/kindlegen_v2.9.exe`（7.9 MB）是 **Windows PE**。**Rosetta 不能直接运行 Windows PE**，须在 Windows 环境验证；macOS 可评估 Calibre `ebook-convert` 等原生桥接器，缺少工具应明确报告。
- **实物（可读原生串，工具自身功能线索）**：HTML Tidy 及 accessibility 检查信息；Xalan-C 1.10、Xerces-C 2.8、`opfgenerate.xsl`、`opf_generation_FB.xsl`、XMDF、`validate_opf`、`validate_content`；`mobi7-byteoffset`、`mobi8-byteoffset`、`urn:isbn:`、`XalanEXSLTFunctionAsin` 等元数据线索；SVG、HTML5、JPEG cleaner、libpng IHDR/zTXt/iCCP 等处理线索。
- **交叉证据**：样本 EXTH 204/205/206 = 200/2/9，与随附 kindlegen v2.9 相符（§14.2）。
- **边界**：原生字符串与命令行不是同一证据；其中输入参数与压缩开关已由下方 Windows 实机捕获证实（`kindlegencompress=1` → `-c1`）。**不能把 `mobistrip`、`mobisync`、`mobiperiodical` 直接翻译成 `-strip`、`-sync`、`-periodical`**（本轮未观测到这些参数透传）。
- **Windows 实机捕获（2026-12-28，自造样本导出，仅事实记录）**：进程轮询抓到 EasyPub 直接拉起 `bin\kindlegen_v2.9.exe`，实际命令行为 `"…\kindlegen_v2.9.exe"  content.opf -c1  -o easypub-<8hex>_out.mobi`（输入是工作目录中的 `content.opf`，非 `.epub`；`-c1` 对应 `kindlegencompress=1`；输出前缀与 `dc:identifier` 的 `easypub-<8hex>` 同源）。`mobiformat` 取 `0`、`1`、`2` 时命令行**完全相同，均不传 `-t1`/`-t2`**：kindlegen 先产双格式 MOBI，再由 EasyPub 后处理裁成 `mobiformat` 指定形态（`0`=Dual 含 `BOUNDARY` 与 `EXTH 121`、`1`=单 MOBI7 无 `BOUNDARY` 且 `EXTH 121=0xFFFFFFFF`、`2`=单 KF8 无 `BOUNDARY`），与文件扩展名 `.mobi`/`.azw3` 无关。
- **仍未验证**：`kindlegenoption` 非空时的透传格式、`mobistrip` 0/1 切换是否触发后处理、期刊与同步输出行为。

## 17. 期刊与同步（Whispersync）线索

- **实物**：`mobiperiodical=0`；CHANGELOG 提及期刊输出能力。实际处理方式（是否走 kindlegen 期刊管线、目录/条目结构如何组织）未知。
- **实物**：`mobisync=1`；与同步功能可能相关（**推断**：或对应 Kindle 的 Whispersync 类同步元数据），**不证明同步可用**，样本中未取证相应结构。
- **边界**：两项均为配置值+更新记录线索，无行为证明；须按 §16 的方法在 Windows 捕获实际命令与输出后再补规格。

---

## 附：取证方法、实物清单与法律边界

### A. 取证方法与环境

本次依据 macOS 上的静态分析与已有输出，**不以 Windows 本体运行结果作证**。原取证环境记录为 Python 3.15，未装 dotnet、ilspycmd 或 monodis。方法：

1. 从 PE 的 CLI 头（DataDirectory[14]）定位 metadata root（BSJB），读取 `#US` 与 `#Strings` 堆（分别 5 条 / 4,044 条）。
2. 核对 SmartAssembly 标记、可读字符串及类型名；能定位保护工具线索，但没有证据说明所有用户字符串、资源或处理逻辑都被加密。
3. 检查样本 EPUB 的 1,587 个 ZIP 条目（含 1,578 个章节文件）；比较样式属性、OPF、NCX、HTML 目录、封面及**全部章节**的标题与段落分布（分布统计依据完整 EPUB，不能只看抽样）。
4. 读取 `kindlegen_v2.9.exe` 原生字符串，区分工具功能线索与 EasyPub 实际传参。
5. 按 PalmDB 记录目录定位两份 Kindle 样本的旧头、分隔记录、KF8 头和 EXTH，再做逐字节比较（§14.3）。
6. 与 `config.xml`、`ereaders.xml`、`CHANGELOG.txt` 交叉核对。未捕获运行时命令，也没有覆盖所有选项组合。
7. txtFormat：对 UPX 副本解包后按奇偶偏移扫描 UTF-16LE 候选串（§4）；规则/帮助文件按 GB18030 解码。

### B. 实物清单（相对 `reference/`，仅本机保留）

| 文件 | 大小 | 编码或类型 | 取证用途 |
| --- | --- | --- | --- |
| `txtFormat…/custreg.txt` | 2,033 B | GB18030 | 21 条三行规则（§2.1） |
| `txtFormat…/remove.txt` | 41,190 B | GB18030 | 1,202 行待删除文本（§2.2） |
| `txtFormat…/关于 txtFormat (正则表达式).txt` | 32,730 B | GB18030 | 查找替换语法、广告检查、格式整理说明（§1、§3） |
| `txtFormat…/自定义正则合集功能介绍.txt` | 6,038 B | GB18030 | 17 条规则示例与用法 |
| `txtFormat…/txtFormat2.10.exe` | 2.25 MB | UPX | 副本静态扫描（§4） |
| `_unpack/txtformat_builtin_presets.txt` | 99 KB | UTF-8 | 带偏移的 2,369 个候选串 |
| `_unpack/txtformat_typo_dict_sample.txt` | 20 KB | UTF-8 | 三字串抽样，非完整词典 |
| `EasyPub/config.xml` | 3,294 B | UTF-8 BOM | 分章表达式、上次选择、高级选项（§7、§8） |
| `EasyPub/ereaders.xml` | 1,728 B | UTF-8 BOM | 阅读器字体路径映射（§15） |
| `EasyPub/CHANGELOG.txt` | 4,495 B | UTF-8 BOM | 版本行为差异线索 |
| `EasyPub/css/…autosave….css` | 3 B | BOM | 占位；产出样式见 EPUB（§11） |
| `EasyPub/bin/kindlegen_v2.9.exe` | 7.9 MB | Windows PE | 随附转换器（§16） |
| `EasyPub/EasyPub.exe` | 1.26 MB | .NET | SmartAssembly 痕迹（§6） |
| `八十年代渔猎日常.txt` | 12,251,070 B | UTF-8 | 约 423.54 万字性能与差分样本 |
| 同名 `.epub` | 6.99 MB | EPUB2 | 1,578 个章节文件（§13） |
| 同名 `.mobi` / `.azw3` | 各 20,866,200 B | PalmDB | 双格式样本（§14） |
| `_unpack/easypub_extract.py` | — | Python | PE 与 .NET metadata 堆解析脚本 |
| `_unpack/easypub_strings.txt` | — | UTF-8 | `#US`（5 条）与 `#Strings`（4,044 条）提取结果 |
| `_unpack/easypub_epub_sample/` | — | 抽样件 | container/OPF/NCX/目录/封面/样式及章节抽样（0/1/2/789/1577） |

### C. 仍需验证的缺口（事实性待办，验证执行归 02 文档）

1. **txtFormat**：🟡 部分已实测（见 `02` §7.5）。8 组 CRLF 自造正则（含前后断言、`\1`、`$1/$2`、`\x4e00-\x9fa5`、`\r\n` 转义、空替换、行首前瞻）在 CRLF 下与 PCRE2 预期输出逐字节一致且撤销完整；但 LF 下显式 `\r\n` 不匹配且 r04 触发丢字（老工具按原换行符处理、不转 CRLF 视图），`remove` 清单为行序顺序替换且执行后删除工作 `remove.txt`；内置下拉多数「查找…」预设默认替换串为空（直接执行即删文）；格式整理 `6060` 表现为固定预设；11 项完整开关语义与次序、批处理及 87/86 候选名全配对仍未闭合。
2. **txtFormat**：取得 `custerr.txt`、`replace.txt` 真实样例后再定义导入规则；核对词对方向和上下文（本轮自造 `custreg`/`remove` 已完成，实物词对样例仍未取得）。
3. **EasyPub**：🟡 部分已实测（见 `02` §7.5 与 §16）。已实测正则 `splitmode` 下标题归属、前导全角空白剥离、`chapter0`/`chapter5` 连续标题空章保留、kindlegen 实际命令与 EasyPub 后处理裁切、`mobiformat` 0/1/2 枚举与 ASIN/扩展名关系、文字封面与 NCX/HTML 目录结构。**仍未闭合**：卷/章/节多级卷层级行为、`single`/`std`/`top` 标题样式变体选择条件、字体子集化流程、期刊与同步行为、`mobistrip` 切换效果、出厂默认值（本轮沙盒沿用带历史 `config.xml` 的非出厂配置，如 `outputfolder`/`removeblankline`/`addspace` 等需与出厂区分）。
4. **Windows PE（EasyPub 本体、kindlegen 与 txtFormat）已在 Windows 实机运行验证（2026-12-28）**；macOS 的 Rosetta 不能直接运行 Windows PE 的结论不变。

### D. 法律与仓库边界

- 只提取事实性规则、格式与行为规格；**不逐行搬运反编译代码**、受版权小说正文或闭源 CSS 全文（样本统计数字与占位示例除外）。
- 原软件、规则库、词典与受版权文本仅留在本机 `reference/`（gitignored），**不提交、不上传**；仓库只放自研脏文本与预期结果。
- 规则与词典从用户本机导入，**不内置分发**；未核实的候选不自动启用。
- 黑盒差分与验收门槛（M1/M3）的执行计划见 [../history/engineering-plan.md](../history/engineering-plan.md)；总体架构见 [../DESIGN.md](../DESIGN.md)。