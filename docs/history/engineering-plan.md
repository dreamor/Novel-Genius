# 工程分析与后续规划（历史档案）

> **📜 已归档（2026-12-28 基线）**：本文保留当日的实测记录与规划，结论会随代码演进而过时；当前状态见 [STATUS](../STATUS.md)。
>
> 2026-12-28 · 本文合并重写原工程分析/验证/规划类文档（07 正确性审查、08 Windows 黑盒对照、09 格式整理与 Kindle 验证、10 TXT 成书、11 桌面 M2 原型、12 完整工作流与复刻对照、13 自动化校对实施方案，以及 03 架构规划中的里程碑与能力验收部分），作为工程状态与后续路线的单一入口；原文档已由本文与 [01](../DESIGN.md)/[03](../reference/txtformat-easypub.md) 取代，工程状态以本文为准。
>
> 架构与模块设计见 [DESIGN](../DESIGN.md)；txtFormat V2.10 / EasyPub v1.50 的老工具规格与实物证据见 [reference/txtformat-easypub](../reference/txtformat-easypub.md)，本文不展开。
>
> **总结论：核心工作流已完整跑通、真书内容零丢失，但不是 100% 复刻。** 本机（macOS）已验证项均有命令输出或测试佐证；EPUBCheck 已于 2026-12-28 通过（§4.6），Calibre 三格式已于 2026-12-27 重验（§4.3）；Windows 老工具本体黑盒差分已于 2026-12-28 在 Windows 实机完成一轮（txtFormat 30 组 + EasyPub 分章/三格式导出对照，核心正则 8/8 逐字节一致，差异与裁定见 §7.5）；真机 Kindle 阅读效果、双平台 IME 人工手测、卷层级与 86 预设全量配对仍待验收（见 §6 路线）。

## 0. 证据与法律边界

- 本文的"通过"指本仓库在本机 macOS 的实测，**不是** Windows 老工具黑盒对照。认知状态分三级：**实物证据 / 推断 / 待验证**；推断须经 Windows 差分才能成为结论，未特别标明的产品规格均为计划。
- `reference/`（真实样书、老软件、字典、对照产物）已 gitignore，仅留本机，不提交、不上传；测试样本库只放自研模拟脏文本，不含受版权保护的小说正文。
- 不搬运老工具的反编译代码；不内置第三方规则/词典——错字/敏感词词典只支持**用户本机导入**，仓库只放自研预设。
- Calibre 由用户自备：本项目只调用本机可信的 `ebook-convert`，不在仓库分发 Calibre 或 kindlegen 二进制；随附 kindlegen_v2.9.exe 为 Windows PE，macOS 不能运行（也不能经 Rosetta 2 直接运行）。
- 编译通过、候选词数、全文相似率都不能替代老工具行为对照；出现任何未经规则授权的丢字或误删即阻断验收。

## 1. 当前完整工作流

以最新更新的权威状态（原 docs/12）为准。

### 1.1 桌面七面板

`cargo run -p novel-genius-app -- "小说.txt"`（或启动后点「打开」）。

```
打开 TXT（原生对话框/命令行）
  → 校对：查找替换（字面/正则+撤销）｜一键排版预览｜规则库（custreg/remove/内置预设）预览→应用
  → 章节：多级目录树（卷→章→节，折叠/展开，显示字数与 `???` 告警，Cmd/Shift 多选）｜合并/删除/上移/下移/拖拽重排/拆分/改名/重编号/按章号重排/删除选中/行内多标题拆分｜按标题或指定字数重新分章｜导出章节标题列表｜告警跳转
  → 编辑：多行软换行编辑器（中文 IME、选区、本地撤销）改当前章
  → 书籍：书名/作者｜文字/图片封面｜简洁/网文护眼/古籍样式
  → 导出：EPUB2/EPUB3 + MOBI 双格式/旧版/AZW3（后台 Calibre）｜可选字体子集化嵌入｜导出 TXT（编码/换行）
  → 项目：.ngproj 保存/加载（正文+章节+元数据+规则库+方案）｜自动保存/崩溃恢复
  → 批处理：多文件套规则库+排版方案+格式，逐文件校对+成书+报告
```

右侧七标签页：**校对 / 规则 / 章节 / 书籍 / 导出 / 项目 / 批处理**。所有改书操作**先预览后确认**，可整体撤销；导入规则与字面清单**默认禁用**。

### 1.2 命令行成书（ng-book）

`ng-book`（`crates/core/src/bin/ng-book.rs`）。默认只分章成书，不自动清洗；整理需显式开关：

```sh
ng-book 小说.txt 新目录 --format epub --epub3 \
  --plan 方案.json --review 错字词对.txt --additional '^\s*(简介|后记)' \
  --convert s2t --embed-font 字体.ttf --title 书名 --author 作者
```

- `--check-only` 仅报告统计与拼音审阅建议；`--heading` 自定义分章；`--encoding` 手动编码（auto/utf8/gb18030/utf16le/utf16be，严格解码，无 BOM 混淆时手动指定）。
- **执行顺序：规则库 → 错字词对 → 拼音还原（用户词表）→ 排版方案（含简繁末步）→ 去重/重排/重编号 → 成书**（词对/拼音先于简繁，确保简体命中；该顺序问题已修复，见 §4.2）。
- `--format`：`epub` 仅 EPUB2；`mobi`（默认）旧版+KF8 双格式；`mobi7` 旧格式；`azw3` 单 KF8；`all` 全部。均保留 `book.epub`；输出到新目录，不覆盖原书与已有产物。
- Kindle 模式调用本机 Calibre `ebook-convert`（`--converter` 显式指定，或 macOS 标准应用目录/PATH 探测）；无转换器或输出格式与请求不同时失败并保留已生成 EPUB。
- `--title` 默认取文件主名；`--author` 缺省时 EPUB 省略作者字段，但 Calibre 可能在 MOBI 写入 `Unknown`（见 §4.1 真机反馈），已知作者请显式传入。
- 规则库导入（`--custreg`/`--remove`/`--rules`）、批处理（`--batch`）、按长度分章（`--split-length`）已于第三轮补齐（§5.3）；工程存档（`--save-project`）、图片封面（`--cover`）、样式选择（`--style`）、`.ngproj` 逐字导出、拼音词表（`--pinyin`）、词组消歧（`--convert-phrases`）、EasyPub 配置报告（`--easypub-config`）已于第四轮补齐（§5.5）。

### 1.3 分章与保真边界

- 默认按去首尾空白的标题行识别"第 N 章/回/节/卷…"和 `Chapter N`；为减少陈述句误判，默认排除以中文句号结尾且章号后没有冒号的行。规则是启发式的，不能保证适用每本小说。
- `--heading` 完全替换默认表达式；用 Rust `regex`，按行、行首匹配，不支持 PCRE2 环视或反向引用；与 txtFormat 清洗规则、EasyPub .NET 方言不同。
- 标题前的文字或空行单列"序"；没有标题的书保留为"正文"；连续标题保留空章。`Book` 借用原文，拼接各章 `heading` 和 `body` 可逐字节还原 LF 规范文本。
- EPUB2 展示标题去首尾空白；正文每个物理行生成一个 `p`，保留缩进、Tab、空行和段内标点；不保留 TXT 的字节编码、换行字节或末尾终止符区别；不同阅读器对 CSS 和空白的渲染可能不同。
- ZIP 首项 `mimetype` 不压缩；包含 `container.xml`、`content.opf`（manifest/spine/guide）、`toc.ncx`、HTML 目录、文字封面、自有 CSS 和从 0 编号的章节 XHTML；文本转义，XML 非法码点报错，不静默删字；临时文件与目标同目录；Kindle 转换先验证容器版本和分界元数据，再发布最终文件。

## 2. 复刻覆盖矩阵与缺口

状态：✅ 已实现并本机验证 ｜ 🟡 部分 ｜ 🔧 需外部工具/平台才能验证 ｜ ⏳ 未实现/延后。

### 2.1 txtFormat V2.10

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| 编码 UTF-8/GB18030/UTF-16LE/BE/BOM/BIG5 | ✅ | 严格解码+手动覆盖；BIG5 仅手选（与 GB18030 字节重叠，不参与自动嗅探） |
| 换行 CRLF/LF/CR | ✅ | 探测/归一/还原（含孤立 CR） |
| 自定义正则 custreg.txt | ✅ | 桌面/API/CLI `--custreg` 导入；真实 21 条验证 |
| 广告字面 remove.txt | ✅ | 保留边缘空白；真实 1202 行验证；桌面/API/CLI `--remove` |
| 正则引擎（PCRE2/`$n`/CRLF 视图/环视） | ✅ | 偏移映射、取消/超时原子性、双行规则丢字防护 |
| 格式整理 1 去行尾空白 | ✅ | `trim_trailing` |
| 2 句号分段 | ✅ | `split_sentences` |
| 3 标点全半角 | ✅ | 中文/半角+URL/数字例外；直引号→弯引号 `normalize_quotes`（行内配对、保守幂等） |
| 4 去非标题空格 | ✅ | `compact_han`（保护标题/拉丁边界） |
| 5 硬回车续行 | ✅ | `join_after` 阈值，无丢字，非法组合校验 |
| 6 字符码还原 | ✅ | `decode_han`（`&#…;`/`#…;` 全半角） |
| 7 去广告 | ✅ | remove 字面清单桌面/CLI `--remove`；内置 Ad 预设+疑似广告告警 |
| 8 排版样式 | ✅ | 缩进/段间/标题空行 + EPUB 三主题 |
| 9 还原屏蔽码 | ✅ | `restore_mask`（高风险显式开启，保留 `安·娜`/`京—沪`） |
| 10 还原带调拼音 | 🟡 | 审阅建议 + 用户词表预览还原（`--pinyin`/桌面导入，默认停用，无内置词典，§5.5）；多音/同音须确认 |
| 11 规范化常见标点 | 🟡 | 省略号/破折号/直引号已验证；组合标点等更广覆盖待老工具差分 |
| 错字/敏感词词典 | 🟡 | 用户词对四格式+预览确认；**内置词典未配对未内置**（取证/法律边界） |
| 内置预设 | 🟡 | 帮助文档 31 条已实现；86 候选名未成可执行规则 |
| 批处理 | ✅ | 桌面/API/CLI `--batch`（逐文件输出子目录，不覆盖） |
| 章节整理：自定义章节名正则 / 重新获取章节名 | ✅ | 桌面「按标题重分」支持自定义主正则与附加表达式，先预览后确认 |
| 章节整理：标题/大小/顺序 `???` 列表 | ✅ | 左栏显示每章正文字数与 `???` 告警标记，告警分页可跳转 |
| 章节整理：规范化章节标题 / 中文↔数字 | ✅ | `heading::normalize` 支持中文/半角/全角数字，不重编号、保留副标题 |
| 章节整理：重排章节顺序 | ✅ | `heading::reorder` 按章号稳定重排卷内章/回；重号保持相对顺序，卷/序/番外/手工边界不动，正文不变；桌面按钮 + CLI `--reorder` |
| 章节整理：删除选定章节 | ✅ | 单章「删除本章」+「删除重复章」+ 列表多选「删除选中」（Cmd/Shift 多选，逆序移除，拒绝全选）均预览确认（§5.5） |
| 章节整理：导出章节标题列表 | ✅ | `heading::export_list` 导出顺序/标题/字数/`???` 原因，并列出完全重复章；桌面 + CLI `--export-chapter-list` |
| 章节整理：按指定大小分割 | ✅ | 桌面「按长度均分」可输入每章字数（默认 3000），替代固定值 |
| 章节整理：辅助正则（缺「第/章」、去点号、重复章等） | 🟡 | 规范化已处理缺字与点号；行内多标题检测+辅助拆分已接 UI（§5.5）；章节前后游离行提取仅报告不自动抽取，不规则章号语义待差分 |
| 快速审核（18 项） | ✅ | `review::quick_audit` 只读审计 18 项（防和谐/半角标点/硬回车/繁体/括号引号匹配/拼音/HTML/数字串等）；桌面「快速审核」面板 + CLI `--audit`，报告命中与样例不改正文 |
| 格式整理选项（全半角切换、段间隔行、行宽、缩进、子目录排序） | 🟡 | `Plan` 与「校对」页支持数字/英文/标点独立方向、段间与标题空行、硬回车阈值和等宽行检测、缩进；递归目录与自然排序尚未完成 |
| 编辑/查看菜单（缩进、大小写、换行符、统计、配色、阅读模式、水线） | ⏳ | 章内编辑器支持撤销/选区/IME/本地撤销；其余外观与编辑辅助未复刻 |
| custerr.txt / replace.txt 导入 | 🟡 | 已按「错→正」词对解析（`parse_custerr/parse_replace`，推断格式）+预览确认；实物样例未取得，待 Windows 差分 |
| UMD/DOC/JAR/CHM/HTML/PDF/RTF 转换 | ⏳ | 未列入实现范围 |

### 2.2 EasyPub v1.50

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| 分章：预定义标题 | 🟡 | 默认正则覆盖 章/节/卷/回/篇/部/集/Chapter/序/楔子/番外/尾声；无原版组合下拉 |
| 分章：自定义正则 | ✅ | CLI `--heading`、桌面 |
| 分章：附加表达式 | ✅ | `--additional` 并集语义 |
| 分章：按长度均分 | ✅ | API 任意长度；桌面可输入每章字数（默认 3000）；CLI `--split-length` |
| 章节树：卷章节多级 | ✅ | `detect_level` + 嵌套 NCX/nav + 桌面折叠树 |
| 合并/拆分/排序/改名/重编号/删章 | ✅ | 桌面按钮齐全；多选删除、拖拽重排、行内多标题辅助拆分（§5.5） |
| 过短章标记/空章保留 | ✅ | 真书 4 空章位置与原版一致 |
| 保存/加载章节信息 | ✅ | `.ngproj` + 自动恢复；真书往返 |
| 目录 NCX/nav 多级 | ✅ | EPUB3 含 landmarks |
| 排版样式 | ✅ | 自研三主题全参数；不复刻原版 CSS 变体 |
| 封面：文字/图片 | ✅ | jpg/png/gif/svg；CLI `--cover`、桌面「导出」页 |
| EPUB2 / EPUB3 | ✅ | mimetype Stored 首条目、guide、结构对齐 |
| MOBI/AZW3/双格式 | ✅ | Calibre 桥接+容器复查；2026-12-27 装 Calibre 9.21.0 重验三格式+回转 EPUB（§4.3）；无 Calibre 优雅失败保留 EPUB |
| kindlegen 高级选项（strip/sync/periodical/ASIN） | ⏳ | 以 Calibre 替代；老选项语义未证实，未复刻 |
| 字体子集化+嵌入 | ✅ | allsorts；66.9MB TTC→约 40KB 子集 |
| 简繁转换 | 🟡 | 字级 s2t/t2s + 保守词组消歧（约 250 词，仅简→繁，默认关）；一简多繁/未覆盖词需人工复核，非 OpenCC（§5.5） |
| ereaders.xml 设备字体映射 | ⏳ | 已解析设备型号与字体清单（只读），映射应用到导出未实现 |
| config.xml / ereaders.xml 导入 | 🟡 | 读取解析侧已实现（`--easypub-config` 只读报告，§5.5）；卷层级行为差分待 Windows |

### 2.3 是否 100% 复刻？——否

**本机可验证已实现**：上表 ✅ 项均有命令输出或测试佐证。

**需外部工具/平台才能验证（未跑）**：
- EPUBCheck 零 error —— 需 Java/epubcheck；
- Windows 黑盒差分（M1/M3 验收门槛）—— 需 Windows 原工具；kindlegen_v2.9.exe 为 Windows PE，macOS 不能运行；
- Kindle Previewer/真机目录、封面、字体验证。

（MOBI/AZW3 实际转换与容器复查已于 2026-12-27 安装 Calibre 9.21.0 后重验通过，见 §4.3。）

**确实未实现/延后**：
1. CLI 仍不暴露工程存档/图片封面/样式选择（规则库导入、广告删除、批处理、按长度分章、自动章节整理本轮已补）；
2. EasyPub config.xml/ereaders.xml 导入（custerr/replace 已按推断词对格式实现，实物样例未取得待差分）；
3. 内置错字/敏感词词典未配对未内置；86 候选预设名未成可执行规则；
4. 拼音仅审阅不自动还原；第 11 项规范化更广覆盖（组合标点等）待老工具差分；
5. EasyPub 预定义标题组合下拉、原版 CSS 变体、设备字体映射、MOBI 高级选项未复刻；
6. txtFormat 杂项格式转换（UMD/DOC/JAR/CHM/HTML/PDF/RTF）、编辑/查看菜单的外观辅助（配色、字体、阅读模式、水线、统计选定内容、大小写转换、Tab/Shift+Tab 缩进、换行符格式切换）未实现；章节列表多选、章节辅助正则（不规则/同行重复章、章节前后行提取）未成专项入口。

**已知行为说明**（是否算缺陷需对照老工具差分裁定）：
- 直引号 `"` 不参与标点转换（仅 `&quot;` 转义）；
- 简繁字级映射一简多繁取最常见字形（如"一只"不作"一隻"），需人工复核；
- `--convert` 与 `--review` 顺序已修复为词对先于简繁（回归测试 `review_pairs_apply_before_convert…`）。

## 3. 正确性审查与修复记录

### 3.1 第一轮：2026-12-26 · 基线 `3b1a357`（原 docs/07）

本轮修复已复现的正文破坏问题。当时结论"继续 Rust + GPUI 双平台方向；M1 仍未验收"中的验收缺口至今仍在（Windows 差分，见 §6）；数据破坏问题本身已修复并有回归断言。

| 级别 | 基线问题（复现） | 修复与回归依据 |
| --- | --- | --- |
| P0 | `remove.txt` 逐行 `trim()` 把全角空格+标点变成单标点，全书正常标点被删 | `legacy_import/txtformat.rs` 仅去文件 BOM、行终止符和空串，保留其余字面内容；全书对照见 §3.2 |
| P0 | 先把小说和模式都转 LF，原规则中本可消费 CR 的字符类转而吞掉行末正文；旧测试把丢字当正确结果 | `rules/compat.rs`、`rules/engine.rs` 保留来源方言，在共享 CRLF 视图匹配，命中与捕获映射回源文本 UTF-8 字节位置；实物双至五行规则分别验证 LF/CRLF，混合换行验证捕获回写 |
| P0 | UTF-16 无 BOM 的 `ABC章` 丢首字符，`ABCD` 误判为含 NUL 的 UTF-8 | `text/encoding.rs` 先判 BOM 与交错 NUL；编码与实际 BOM 分开；严格解码、手动指定、按大小端回写、不可表示时报错 |
| P0 | 三行块第三行缺失被补成空串（截断规则），残缺配置可能删除全部章节名 | 严格按物理行读三行：`名称\n模式` 与 `名称\n模式\n` 报错，`名称\n模式\n\n` 才是明确空替换；空模式拒绝执行 |
| P1 | `\x4e00` 在默认 PCRE2 不是四位码点，规则能编译却不匹配汉字 | 仅在 txtFormat 方言转换四位十六进制转义，保留两位、花括号及转义反斜杠；实物"连续句号"在自造样本核对 `甲。乙。` → `甲，乙。` |
| P1 | 仅 `$n` 可用，不存在的组可能静默消失 | 支持 `$n`/`${n}`/`\1`/`${name}`/`$$` 与字面反斜杠；未知组编译失败，有效但未参与的可选组才渲染为空；扩展语法并非全都已在老工具确认（待验证） |
| P1 | #28 误含说明引号且只高亮；#30 删除换行；#31 可越过行界 | #28 每四个半角或两个全角空格变为 LF；#30 只清空纯空白行内部空白；#31 只匹配行内缩进；#23–27 必须先填入经转义的字面参数；31 项均有命中或结果样本 |
| P1 | 先按位置去重，较早起点的低优先级修改覆盖高优先级 | `rules/pipeline.rs` 按加入顺序决定胜者，再按原文位置应用；同点插入与区间内插入算冲突，右端点可共存；候选记录冲突胜者 |
| P1 | 字面阶段直接删除却称为预筛，演示撤销整本替换 | 分开两阶段坐标，`preview` 不提交；`confirm_apply` 核对原文并回放两阶段编辑，`UndoStack::apply_stages` 保存正逆编辑，单次撤销/重做；预览过期或阶段失败不入栈 |
| P1 | 系统 PCRE2 可能不支持 JIT；Homebrew 动态库不宜成为用户安装前提 | 根 `.cargo/config.toml` 默认用 `pcre2-sys` 自带静态库；JIT 可用才启用，覆盖关闭 JIT 路径；`otool -L` 确认示例不依赖系统/Homebrew PCRE2 |

关键语义边界（审查确立，沿用至今）：

- `parse_custreg` 产生 `Dialect::TxtFormat` 规则，保留原模式与替换串；帮助 17 个功能编号对应实物 21 个三行块（15 非空替换 + 6 空替换）。空替换执行就是删除，不代表允许自动修改书稿；名称以"提取"开头不等于文件有高亮标记。
- 内置预设是原生规则（LF，不套旧方言）；`apply_sequential`（后续规则看到前一条输出）与并行 `Pipeline`（字面删除中间文本后所有正则共享同一输入）**不等价**，字面阶段也不是正则预筛。
- 用户流程先展示 `PipelinePreview::candidates()`，核对单字、高频（同一阶段同来源 ≥100 候选）、空替换、零宽与冲突；`run`/`apply` 是内存计算接口，不代替交互确认。撤销不存整本快照。
- 取消与超时是协作式（PCRE2 匹配/深度限制 + 每条正则时间预算），不能在一次原生匹配调用中强制中断；编辑路径用 `decode_strict_with_meta`/`encode`，旧宽容 `decode` 不能用作无损保存依据；无 BOM 且缺字节序线索的中文 UTF-16 需人工指定。

### 3.2 第一轮本地实物回归（2026-12-26）

样本 12,251,070 字节、4,235,400 个 Unicode 标量（含换行）、97,697 处 CRLF。仅对全书做字面清单阶段的内存回放，**不是**将 21 条自定义规则全部应用于正文。真实 `remove.txt` 1,202 行，38 行含首尾空白，另有 27 个实际单字符词条。自造句子 `他说：你好，世界。` 在基线变成 `他说你好世界`，修复后保持不变。

| 统计 | 原书 | 错误裁剪词条 | 保留字面空白 |
| --- | ---: | ---: | ---: |
| 句号 | 81,519 | 0 | 81,350 |
| 逗号 | 248,070 | 0 | 247,979 |
| 冒号 | 9,537 | 0 | 8,031 |
| 右双引号 | 33,607 | 0 | 33,566 |
| 感叹号 | 20,042 | 0 | 20,040 |
| 字面非重叠命中 | — | 450,761 | 66,756 |

**66,756 是命中次数，不是已确认的广告数**；原词条本身可能含标点和正常内容，该清单不能作为通用默认删除库。回归断言只用于这份固定样本。验证了预览等于应用、全文撤销还原、重做一致、源编码字节往返、测试结束时磁盘原文件未变。当轮 macOS 回归：57 项单元 + 9 项跨模块测试通过，默认跳过的 1 项本地实物测试单独执行通过。

### 3.3 第二轮：2026-12-27 · 审查基线 `c391ba2`（原 docs/13，均已修复，见 §5）

| 编号 | 基线复现 | 修复要求与落地 |
| --- | --- | --- |
| D1 | 第一章正文全选改成无末尾换行的新正文后下一标题粘连，再次通知覆盖第二章；仅移动光标也触发通知（章节操作重切全书） | 选区与内容变化分离；`replace_body` 不重切全书、补必要换行；按稳定章节边界提交；换书/加载项目/恢复解除旧编辑器绑定 |
| D2 | `abc→aXc` 后章内插入 `z`，旧撤销得到 `zbXc`（过期撤销）；预览新增章节后"删除本章"误作用于原书相同下标 | 文本/结构/撤销共同绑定版本；过期操作拒绝；预览期间不允许对异版本索引操作，破坏性动作先确认 |
| D3 | 合并改名后 `to_text → split` 恢复旧标题，均分与手动切点消失；重编号丢副标题并把序当第一章 | 已确认章节是存档与导出依据，不得经默认正则隐式重建；保留正文、序、标题名称、类型与手动边界；`renumber` 保留副标题、跳过序/番外、支持每卷重置 |
| D4 | 打开即覆盖单一恢复文件，旧写任务可能晚于新任务完成；章内编辑与撤销未保存；源编码被写成 UTF-8 | 自动保存按会话串行且拒绝过期写；恢复候选不覆盖、恢复失败可见；真实编码/BOM/换行入档 |
| R1 | 26 固定项 + 21 导入项仅显示 40 条，隐藏的第 42 条 `.*的.*` 会删掉"这是正常的句子。"整行（隐藏规则误删） | 外部规则与字面清单默认禁用（`RuleLibrary::disable_all`），显示全部与风险；检查和删除分离；批处理不能隐式授权 |
| R2 | #29/#30 `mode=delete,replacement=null` 退化成高亮；纯字典删除一次界面报 0 处（内置删除模式退化） | 经预设正式转换接口保留模式；分别报告字面命中、高亮、替换、删除与冲突；高亮单独计数并给有限样例 |
| R3 | 沙盒与执行走不同引擎，`(甲)` → `$2` 可被展开为空 | 共享编译、捕获验证与字面转义；非法 `$n` 引用拒绝；预览与确认版本一致 |

性能与结构审查：基线 `app/main.rs` 2,274 行，窗口同时持有全文、章节索引、编辑器、预览及项目副本；Release 单次观测全书五项格式处理约 54 ms、重建章节约 207 ms、章节告警约 190 ms。要求不得每次按键/重绘做全书工作，`detect_level` 复用已编译表达式，慢任务持只读快照、回传校验版本。桌面已据此重写为四模块（§5）。

### 3.4 老工具证据边界（实物/推断分界）

- **txtFormat**：选用 PCRE2 不代表已确认老引擎（推断）。帮助 §五列 11 项格式整理，不是 4 项。2,369 个候选串、96 个前缀命中不能折算成独立正则；剔除截断重复名后 86 个候选名，18 个与帮助同名、68 个待关联；约 2.8 万个三字串未证实为错词对，不进入自动纠错；#1 复合广告规则未完成。
- **EasyPub**：1,578 章 EPUB2 实物样本含 5 个 `titlel2single`，除序外 4 个无正文编号章；`AdditionalReg` 是预定义标题的附加表达式下拉配置，不能证明有五个独立模式；SmartAssembly 痕迹不足以断言全部字符串加密。
- **Kindle**：两份实物均在记录 0 有版本 6 旧头、4257 有 `BOUNDARY`、4258 有版本 8 的 KF8 头；53 个差异字节还包括时间、UID、EXTH 542 和 DATP 尾部，不能只归因于 ASIN；不能推断 `mobiformat` 枚举、一次导出文件数或具体 CLI 参数。

## 4. 验证记录

### 4.1 历史实测（快照，非当前状态；当前状态见 §1/§2/§4.2）

**格式整理预览契约（原 docs/09，核心库探针阶段）**：`preset/format.rs` 的 `FormatOptions` 默认不启用任何修改；`preview` 返回只读结果与相对原文的 UTF-8 字节编辑，`confirm_apply` 校验当前文字并记为一条增量事务；支持 LF/CRLF/混用，孤立 CR 在导入层处理。当时七项原生策略（不是老工具实测默认值）：

| 选项 | 策略 |
| --- | --- |
| `trim_trailing` | 清行末 Tab/全半角空格，空白行保留换行 |
| `split_sentences` | 中文句号可分段，保留紧跟闭引号，不在行尾额外插换行 |
| `punctuation` | 中式/ASCII 可选；只处理句点、问叹号、冒号、分号、圆括号；保留英文数字上下文、HTTP(S) 地址、连续点号例外 |
| `compact_han` | 仅压缩汉字间水平空白，保留英文与标题间隔 |
| `join_after` | 上一行去首尾空白后字符数严格超阈值且两侧为汉字才建议接行；不跨空白行或识别到的标题 |
| `decode_han` | 仅解码带分号、十进制、合法汉字范围实体；不解码 HTML 标签/控制符/代理值 |
| `indent` | 正文原样/顶格/指定空格或 Tab；标题启发式保护，不能代替人工分章 |

- Release 单次观测：12,251,070 字节、1,659 处候选、预览约 54 ms（不含读盘/解码/确认/撤销；不是 20 条正则组合性能验收，也不意味着所有候选都应接受）。
- 广告字典仍用独立候选预览；屏蔽码、拼音还原和未经确认的错词对应关系不自动执行。
- 标题识别、硬回车阈值、标点细则与步骤顺序仍需对照老工具，不能把本项目输出当作旧版标准。

**Kindle 容器只读核验（原 docs/09）**：

- `kindle::inspect` 只读检查单目录 BOOKMOBI，核对目录偏移、记录范围、头版本、EXTH 121、BOUNDARY 与下一头一致性；区分旧版家族/单 KF8/双格式，不凭后缀判断。
- 两份实物样本均为 `Dual`，8,254 条记录，首头 v6，分隔记录 4257，KF8 头 4258。结构通过不表示正文、资源或目录可读。
- 早期 `kindle_smoke` 只用内置两章中文 HTML，在本机未找到转换器时仅验证了参数构造与缺失失败路径，没有生成新书；转出后还需验证正文不缺字、目录跳转、封面和中文字体，HTML 探针不等于完成 EPUB → Kindle 产品流程。

**Calibre 9.21.0 三格式实测（2026-12-26，原 docs/10）**：使用 macOS 官方镜像，核对 Homebrew 元数据 SHA-256 后只读挂载、显式指定 `ebook-convert`，未安装到系统。自造样本三种产物经 `kindle::inspect` 读取：

| 文件 | 容器 | 记录数 | 首头版本 | KF8 头索引 |
| --- | --- | ---: | ---: | ---: |
| `book.mobi` | 双格式 | 30 | 6 | 11 |
| `book-legacy.mobi` | 旧格式 | 11 | 6 | 无 |
| `book.azw3` | 单 KF8 | 21 | 8 | 0 |

- 自造 20 场景样本生成 7 章（含一空章）；三种文件经 Calibre 转回 EPUB 均找到 C01–C20 标记与 7 个章节目录项；双格式与 KF8 回读另有目录页条目，旧格式没有。
- 真实样书双格式 `book.mobi` 23,590,133 字节、7,879 条记录，旧头 v6，KF8 头在记录 3,767（与 EasyPub 记录数不同属正常）。
- 回转 EPUB 后 NCX 1,579 项（目录页 + 1,578 章），忽略空白后章节名与顺序相同，章节文件及所引用锚点均存在。此结果不能替代真机点击验证。

**U+200B 一字差异（2026-12-26）**：

- 逐章比较原生 EPUB 与 Calibre 回转 EPUB 的 body 文本（含显示标题、去常规空白），3,848,699 字符变为 3,848,698；唯一差异在从零编号的 `chapter1169` 少一个 U+200B 零宽空格。
- 未定位是正向转换还是回读造成，**不能声称 MOBI 逐字符无损**。CLI 检测到该字符时提示；原 TXT 与本项目 EPUB 保留它。
- 转换器还可能改变缩进、封面和排版，不能用回转结果覆盖原书。

**真实样书逐行对照（原 docs/10）**：

- 样书 12,251,070 字节，默认识别 1,577 条标题，含序共 1,578 章；与 EasyPub EPUB 的 1,578 个去边缘空白标题逐项相符；空正文为章节索引 408/425/437/463。
- 生成的 96,121 个正文段落逐行与源 TXT 对照通过，另 1,577 行用作标题；spine 与 NCX 均 1,580 项（含封面/目录），HTML 目录 1,578 条，ZIP CRC 通过。
- 这只是本书回归，不是原版全部规则等价的证明。

**Kindle 真机反馈（2026-12-26）**：

- 用户在 Kindle 试读 `reference/book-kindle-full/book.mobi`，确认本书阅读正常、章节跳转正常；仅覆盖该设备上的这份双格式 MOBI，不代表全部机型或每个目录项都经人工测试。
- 已知问题：书库作者显示 `Unknown`——原 TXT 无明确署名，参考 EPUB 与本次 EPUB 均无 `dc:creator`，本次 MOBI 两个头的 EXTH 100 都是 `Unknown`；对照显式 `--author 样本组` 的自造样本两处均正常。
- CLI 在未填作者的 Kindle 导出中提示，不自动猜测作者；正式界面导出前展示可编辑书名/作者及缺失提示。

**桌面 M2 原型（历史，原 docs/11 压缩）**：`crates/app` 首个 GPUI 窗口打通「打开 TXT → 章节导航 → 查找替换/校对预览（带撤销）→ 书名/作者 → 导出 EPUB/MOBI」：rfd 原生文件对话框、中文 IME 输入框、预览基线指纹与过期检测、后台线程成书不阻塞 UI、输出新目录不覆盖原书；桌面与 `ng-book` 共用 `publication::suggest_metadata/export`（元数据保守建议，歧义不猜、不联网）。本机验证：自造样本与 12.25 MB 真实小说加载无崩溃，截图确认各面板渲染无重叠，app 5 个单测（字面替换+撤销重做、正则捕获展开、字面 `$` 不展开、无匹配/非法正则、校对预览+应用+撤销+过期检测）通过；正文用可滚动容器而非 `uniform_list`，修复早期文字重叠。该阶段的多行软换行编辑、规则库、多级目录、图片封面、字体子集化、EPUB3、项目/批处理等限制此后均已实现（§1/§5）。

### 4.2 最新一轮（2026-12-28，当前权威口径）

- **测试**：workspace **270 项全绿**（2026-12-28 自动整理与成书重构后：默认 264 项 + 6 项实物忽略项；设 `NOVEL_GENIUS_REFERENCE_TXT`/`NOVEL_GENIUS_EBOOK_CONVERT` 后 `--include-ignored` 270/270 通过，含 Calibre 三格式）；`clippy --workspace --all-targets -D warnings`、`fmt --check` 全绿。（此前口径：第三轮 241、第二轮 199、docs/12 曾记 198。）
- **真实样书**（423.5 万字）：1,578 章、1,577 标题、4 空章、6 重号、1 倒序；与 EasyPub 原版参考 EPUB **全部标题与全部源文行逐项一致**（内容零丢失），4 空章位置（408/425/437/463）与原版一致。
- **CLI 全链路实测通过**：三种编码识别、非法方案拒绝、词对替换、硬回车续行无丢字、字符码还原、附加分章、EPUB3+字体子集+简繁、EPUB 结构核对、无 Calibre 优雅降级。
- **顺序修复**：`--review` 先于 `--convert` 执行（词对先于简繁，确保简体词对命中），回归测试 `review_pairs_apply_before_convert…`。

**真实样书验收基准（实物，不入库；原 docs/13 §3）**：按行首 `第[0-9]+章` 统计，正文长度为去空白的 Unicode 标量数。

| 项目 | 必须保留或检出 |
| --- | --- |
| 结构 | 1,577 个编号标题 + 序，共 1,578；1–1,571 共 1,571 个不同序号，无缺号 |
| 重号 | 42、43、407、423、434、459 各两次；6 组正文均不同，完全相同标题 0 组 |
| 倒序 | 一处 `43→42`；邻域 `40,41,42,43,42,43,44,45` |
| 空章 | 406、422、433、458，文件零基索引 408、425、437、463 |
| 第 459 章 | 重查正文长度 **3,116 / 3,068**（纠正前次汇报首项 1,666 的笔误） |
| 不变量 | 诊断不改书；保留全部副标题与未授权正文；整体撤销可还原；手工结构保存重开与 EPUB 目录一致 |

### 4.3 Calibre 三格式重验（2026-12-27，本机安装 Calibre 后）

本机 `brew install --cask calibre`（**calibre 9.21.0**，`ebook-convert` 链接到 `/opt/homebrew/bin`）。此前因本机无 Calibre 未跑的三格式验收本轮闭合：

- **集成测试**：`NOVEL_GENIUS_EBOOK_CONVERT=/opt/homebrew/bin/ebook-convert cargo test --test book_export calibre_exports -- --ignored` 通过（自造样本三格式互异 + 容器复查）。
- **自造样本 `--format all`**：Dual 28 记录 / Mobi7 11 记录 / KF8 19 记录，`kindle::inspect` 按实际容器判定（不凭扩展名）。
- **真实样书 `--format all`**（1578 章）：Dual **7879** 记录（23.6 MB，与 2026-12-26 历史实测记录数一致）/ Mobi7 3767 记录 / KF8 4115 记录；EPUB 保留。
- **回转对照**：Dual MOBI 经 Calibre 转回 EPUB，得 **1579 个 HTML + 1579 个 NCX navPoint**（1578 章 + 1 前置页），章节完整可读。
- **U+200B**：原文 1 个零宽空格，CLI 提示「EPUB 保留、Kindle 转换或回读可能丢失」，与历史发现一致；不宣称 MOBI 逐字符无损。
- 作者经 `--author` 显式传入正常写入（对照未填作者时 Kindle 显示 Unknown 的历史问题）。

### 4.4 复现命令（仓库根目录，macOS）

默认测试无需 `reference/`；后两条示例依赖本地实物，通配符适用于 macOS shell：

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo run --locked --example preset_check
cargo run --locked --example clean_demo
cargo run --locked --example import_check -- reference/txtFormat*/custreg.txt reference/txtFormat*/remove.txt
cargo test --locked --test local_reference -- --ignored --nocapture
```

- `local_reference` 仅在显式指定时运行，不提交书稿、旧软件或配置文件；`clean_demo` 只用内联演示文本，传外部配置时默认只预览，追加 `--apply` 也只在内存样本上演示确认、撤销和重做。
- 本机有参考 TXT、同名 EasyPub EPUB 和 Calibre 时可额外运行（替换成实际路径）：

```sh
export NOVEL_GENIUS_REFERENCE_TXT="$PWD/reference/样本.txt"
export NOVEL_GENIUS_EBOOK_CONVERT="/Applications/calibre.app/Contents/MacOS/ebook-convert"
cargo test --locked --lib chapter::tests::reference_txt -- --ignored
cargo test --locked --test book_export -- --include-ignored
```

- `book_export` 解析本项目 ZIP 内的 OPF、NCX、HTML 目录及每章 XHTML，核对顺序、目标、标题和逐段正文；自造样本另测 GB18030、XML 转义、空章、已有目录、缺转换器和坏输入。实物测试用特定样书，不提交真实小说和生成物。
- Windows `actual/` 缺件和 Calibre 未安装会使相关命令以非零状态退出，**不能把缺件计为通过**。

### 4.5 性能验收（2026-12-28，release，本机 macOS）

验收基准：真实样书 1,578 章、非空白正文 3,830,563 字、全文 4,137,703 字符（含标题/空白）。`examples/perf_harness.rs` 只读计时，`tests/perf.rs` 为受 `NOVEL_GENIUS_REFERENCE_TXT` 门控的 ignored 回归（上限刻意宽松，debug 亦可通过）。release 实测：

| 项目 | 实测 | 目标 |
| --- | --- | --- |
| 整理（20 条组合规则 + auto_plan） | ~207 ms | 1–2 s |
| 全书统计扫描（对应桌面 refresh 重负载） | ~37 ms | 后台不卡 UI |
| 字级简→繁（全文） | ~50 ms | — |
| 词组简→繁（全文，保守 curated） | ~100 ms | — |
| 仅 auto_plan（无规则，隔离规则开销） | ~138 ms | — |

- 字级简繁原为 `O(字数 × 2063)` 线性查表（4.1M 字约 87 亿次比较），已改 `OnceLock<HashMap>` 查表（§5.5），4.1M 字降至 ~50 ms。
- 桌面 refresh 的全书统计已移入 `background_executor`，序号守卫丢弃过期回传，不置 busy、不阻塞导航/编辑（§5.5）。
- 复现：`cargo run --release --example perf_harness -- reference/样本.txt`；`NOVEL_GENIUS_REFERENCE_TXT=… cargo test --release --test perf -- --ignored --nocapture`。
- 词组简繁非幂等（对简体输入单向；保留简体键的词组如「干预/诗云」二次仍会转换），仅简→繁启用，须复核。

### 4.6 EPUBCheck 结构校验（2026-12-28，本机 macOS）

W3C EPUBCheck v5.4.0（Java 27，`/opt/homebrew/opt/openjdk/bin/java`）。`scripts/epubcheck.sh` 用自造样本生成 EPUB2/EPUB3 并校验；`tests/epubcheck.rs` 为受 `NOVEL_GENIUS_EPUBCHECK_JAR` 门控的 ignored 回归。实测均 **0 fatals / 0 errors / 0 warnings / 0 infos**：

| 样本 | 规则版本 | 结果 |
| --- | --- | --- |
| 自造样本 EPUB2 | 2.0.1 | 零错误零警告 |
| 自造样本 EPUB3（nav.xhtml） | 3.4 | 零错误零警告 |
| 自造样本 EPUB3 + 图片封面 + classic 样式 + 字体子集嵌入 | 3.4 | 零错误零警告 |
| 真实样书 EPUB3（6.6 MB，1578 章） | 3.4 | 零错误零警告 |

- 复现：`bash scripts/epubcheck.sh`；`NOVEL_GENIUS_EPUBCHECK_JAR=…/epubcheck.jar cargo test --test epubcheck -- --ignored --nocapture`。
- jar 下载：`https://github.com/w3c/epubcheck/releases/download/v5.4.0/epubcheck-5.4.0.zip`，解压到 `target/tools/epubcheck-5.4.0/`（不入库）。
- EPUBCheck 校验结构/目录/链接合规，**不代表**设备阅读效果或 EasyPub 逐字节一致（§6.0）。

## 5. 实施进展（原 docs/13 §5/§5.1，本机 macOS 验证）

产品四项主功能：**校对、正文排版、章节整理与排版、电子书制作**。目标是保存一次方案，单本预览、批量应用，导出干净 TXT 或优先 MOBI 的电子书；编辑器承载检查与精修，不要求用户逐个组合正则。

### 5.1 第一轮（feat/automation-workflow）

- **P0 数据安全**：`document::Document` 为唯一权威状态，正文/结构/元数据共用版本与增量撤销；`replace_body` 不重切全书、补必要换行；`apply_stages` 拒绝跨标题/吞换行/越界编辑；过期预览拒绝提交。导入规则与字面清单默认禁用（`RuleLibrary::disable_all`）；内置删除模式不再退化为高亮，高亮单独计数并给有限样例；沙盒与执行共用编译与捕获校验，非法 `$n` 拒绝。
- **P1-B 正文排版**：`automation::Plan` 可序列化、默认无动作；共用 `heading::is_heading` 保护标题；实体先展开后去空白；续行/分句/标点/缩进/段间与标题空行幂等；`安·娜`、`京—沪` 等连接符保留；省略号/破折号规范化可选。11 项格式整理均已落地于 Plan（拼音仅审阅）。执行顺序为本项目设计、待对照老工具：字符实体 → 经确认的清理规则 → 断行/对话 → 标点 → 空白与缩进 → 章节规范化与空行 → 复检。
- **P1-C 章节整理**：统一 `heading::parse` 用于保护/切分/复检；`normalize` 只改明确物理标题、保留副标题与类型、幂等（规范化不等于重编号）；`renumber` 保留副标题、跳过序/番外、支持每卷重置；`analyze` 报告重号/倒序/缺号/空章/同标题/长短/低置信/疑似广告/疑似拼音（仅审阅）。
- **P1-D 方案与批处理**：`batch::run_with_plan` 与单本共用 Plan 与边界保护；CLI `--plan`/`--check-only` 复用同一 Plan，导出不再二次默认分章。
- **桌面**：重写为工作区/预览/存储/面板四模块；预览确认/放弃/跳过本章、章内草稿编辑（完成/放弃）、自动保存按会话串行且拒绝过期写、恢复候选不覆盖、最近文件；七面板含全部排版选项与规则分页。
- **拼音审阅**：`heading::pinyin_spans` 仅提示带声调音节，不自动替换。

章节检查规则（检查先于修正）：同卷内分别报告缺号、重号、倒序、重复标题、空章、异常长短和不规范标题；缺号按去重集合算，不把倒序后的回跳当缺号，大间隔用范围表示；相似正文和重复章号不能直接授权删除或重排；不得把年份、价格、正文提及的章号改成标题；保护（上）（下）（一）（大结局）；求票、字数、更新时间等仅作清理建议，不整行删除。

该轮真实样书回归：1,578 章、6 重号、1 倒序、4 空章、0 缺号；第 459 章两篇 3,116/3,068 字；诊断与规范化不改未授权正文；EPUB3+项目往返、Calibre 三格式（当时环境可用）、逐段对照均通过。最新一轮本机无 Calibre，三格式未重跑（§2/§6）。

### 5.2 第二轮补完（P2 可行项）

- **字体子集化与嵌入**：`font::subset_ttf`（纯 Rust `allsorts`，TTF/TTC/OTF，复合字形组件自动补入，重建 Unicode cmap）；`publication::export_with_options` 按全书用字逐文件子集化写入 `font.ttf`、追加 `@font-face`，单本与批处理各自裁剪不缺字；CLI `--embed-font`、桌面「导出」页选择字体/开关。实测大体积中文字体（66.9 MB 级 TTC）子集化后仅数十 KB；默认不嵌入时输出与旧版逐字节一致。
- **简繁转换（字级提前落地）**：`convert` 内置常用字级映射约 2,000 对；`Plan.convert` 为可选末步；CLI `--convert s2t|t2s`、桌面「校对」页开关。一简多繁（发/干/后等）取最常见字形，**需人工复核**；未收录字原样保留；词级/语境消歧待后续（§6 P3）。
- **错字/敏感词替换对**：`review::parse_pairs` 兼容制表符/等号/空格/两行一组四格式，去 BOM/注释/空行、首胜去重；桌面「规则」页导入→预览逐章确认（仅替换正文），CLI `--review`；`review::pinyin_suggestions` 内置带声调音节表给"需人工确认"建议，仅审阅不自动替换。
- **EasyPub 附加表达式分章**：`chapter::split_with_additional` 主规则与附加表达式取并集、同行去重只切一次、空串/非法正则报错；CLI `--additional`、桌面「章节」页附加正则；`split` 保持原签名薄包装。
- **多级目录树 UI**：章节列表按 `level` 缩进，卷行可折叠/展开下属章/节（折叠全部卷/展开全部卷），告警跳转自动展开所属卷；EPUB NCX/nav 嵌套目录已实现并测试。
- **CLI `--epub3`**：导出 EPUB3（nav.xhtml）。

验证：fmt/clippy/test 全绿（含 font/review/split_additional/convert/嵌入字体新增测试）；真实样书 `--check-only` 统计与基准一致，EPUB3+项目往返通过。

### 5.3 第三轮补完（txtFormat 缺口，合并 main 的 Windows 实机功能后）

先合并 main 的实机新增：`heading::reorder`（按章号稳定重排卷内章序）、`export_list`（带 `???` 告警的章节清单）、`duplicate_exact`（完全重复章检测）、桌面章字数/告警显示、按长度均分自定义字数、Windows 去控制台窗口。本轮再补：

- **BIG5 编码**：`Encoding::Big5`（encoding_rs），严格解码/编码、���目标签 `big5`；**不参与自动嗅探**（与 GB18030 字节重���，实测自动会误判为 GB18030），仅手动指定；CLI `--encoding big5`、桌面编码选项。7 测试。
- **快速审核 18 项**：`review::quick_audit` 只读单遍扫描（防和谐间隔符/半角标点/硬回车/繁体字/字母串/PS 行/括号与不匹配/重复章节名/拼音/干扰符/中文间空格/特殊字符/引号不匹配/不规则标点/HTML/数字串），返回命中数+≤3 样例；`convert::traditional_char_count` 用 OnceLock 字集高效判繁���桌面「快速审核」面板 + CLI `--audit`。4MB 约 50ms（release）���21 测试。
- **直引号→弯引号**：`Plan.normalize_quotes`/`FormatOptions`，行内配对（奇数整行不动、跨行不配对）、单引号需 CJK 邻接、URL/英文词内例外、幂等、标题保护；与分句闭引号归并协同。桌面「校��」开关、CLI 经 plan JSON。8 测试。
- **CLI 规则库与批处理**：`--custreg`/`--remove`（显式传入即授权启用）、`--rules`（原生 JSON，尊重文件内启用标记）、`--batch <目录> <多输入>`（复用 `batch::run_with_plan`，逐文件子目录不覆盖，`--check-only` 只统计）；单本专属开关在批处理下明确拒绝。执行顺序：规则库 → 错字词对 → 排版方案（含简繁末步）。
- **CLI 按长度分章**：`--split-length <字数>`（与 `--heading/--additional` 互斥）。
- **custerr/replace 导入**：`legacy_import::parse_custerr/parse_replace` 按「错→正」词对解析（推断格式，同 `review::parse_pairs`），桌面替换对导入兼容。
- **桌面删除重复章**：`remove_duplicate_chapters` 完全重复组保留首个、其余删除，预览确认。

验证：fmt/clippy/test 全绿（241 项）；CLI 冒烟实测审核 18 项、规则库+词对+直引号成书、批处理双输入、BIG5 手选正确/自动误判、`--split-length` 均通过。

**macOS 应用打包与实机启动**：新增 `scripts/bundle-macos.sh` + `crates/app/macos/Info.plist`，构建 release 并组装 `target/NovelGenius.app`（arm64，ad-hoc 签名）。实机启动加载真实样书（1578 章）截图确认：左栏多级目录/`???` 告警/字数、右栏七面板、本轮新增「直引号转弯引号」「简繁转换」开关均正常渲染，无崩溃。ad-hoc 签名仅本机运行，对外分发需 Developer ID + 公证（M5）。

### 5.4 自动章节整理核心验证 + CLI 补齐（Mac 工作流理顺）

**核心逻辑逐项验证正确**（`tests/chapter_organize.rs` 打印真实结果）：分章识别含全角/中文数字（第02章/第１章/第零三二章）；`analyze` 正确报倒序/重号/缺号/过短；`reorder` 按章号稳定重排（1,1,2,2,3,5,10,32）；`normalize` 中文数字（第02章→第二章、第零三二章→第三十二章，保留副标题）；`renumber` 连续编号保留副标题；`duplicate_exact` 仅认标题+正文逐字相同；`export_list` 带 `???` 告警。

**CLI 补齐**（此前仅桌面有）：`--reorder`、`--renumber <起始>`（`--reset-volume` 每卷重置）、`--delete-duplicates`、`--export-chapter-list <文件>`；标题规范化经 `--plan` 的 `numbers`。执行顺序：分章 → 规则库 → 错字词对 → 排版方案 → **去重 → 重排 → 重编号** → 导出清单/成书。单本专属，批处理下明确拒绝。

**端到端实测**：脏样本去重（3→2 章）+重排+重编号后倒序/重号/缺号全消除、EPUB 章节顺序正确；真实样书 `--reorder` 修复唯一 1 处倒序、1578 章与内容保留、重号 6 按设计留待人工判断。桌面章节面板接线齐全（重排/重编号/改名/拆分/合并/删除/去重/均分/重分/导出清单/规范化）。

**自动整理与成书**：单本、批处理和桌面整理预览共用 `workflow::Workflow`。默认 `auto_plan` 在基础清洗和标点处理之外，使用明确标题规范化、卷内稳定重排、连续等宽断行检测、两格缩进、标题及段间各一空行。用户可改方案；禁用词表不会因合并新词表重新启用。自动整理不重编号、不删章，不确定项保留。`Outcome::publish` 另存 TXT、EPUB、可选 Kindle 和 `report.json`，不回写输入。预览确认提交已展示的快照，自动整理无需逐章确认。

**样书复测（本地 CLI）**：1,578 个节点含序，1,570 个标题规范化，倒序 1→0；复检 33 条（重号 6、空章 4、低置信度 4、疑似拼音 18、重复标题 1）。非空白正文 3,830,563→3,827,737，破折号 1,435 处净 −2,884 字，省略号 66 处净 +58 字。整理后的 TXT 重开再整理变更 0 章。EPUB2 目录和逐段回读通过，Calibre 成功生成三种 Kindle 容器；不代表每处标点符合原意，也不代表已通过设备阅读或桌面交互验收。

### 5.5 第四轮补完（性能、EPUBCheck、CLI 补齐、拼音/词组、章节交互）

本轮把 §6 路线中本机可开发项尽量落地，外部阻断项如实保留（§6.1）。fmt/clippy/test 全绿，全部可门控 ignored 回归（实书/Calibre/EPUBCheck/性能）通过。

- **A0 简繁查表性能**：`convert::to_traditional/to_simplified` 由线性扫描改 `OnceLock<HashMap>`（`s2t_map/t2s_map`，首胜去重），新增 `traditional_char`。4.1M 字 ~50 ms（§4.5）。回归断言查表与线性参考全表一致、10 万字快速。
- **A1 性能验收**：`examples/perf_harness.rs`（只读计时）+ `tests/perf.rs`（ignored，门控 `NOVEL_GENIUS_REFERENCE_TXT`，宽松上限）。实测见 §4.5。
- **A2 桌面 refresh 后台化**：全书统计（告警分析/逐章字数/字符汉字行计数/标记集合）抽为纯函数 `workflow::compute_stats`，refresh 先克隆快照结束借用，移入 `background_executor`，`stats_sequence` 序号守卫丢弃过期回传，不置 busy；标题/作者字段同步仍同步。导航/编辑不被 O(全书字符) 阻塞。
- **B EPUBCheck**：`scripts/epubcheck.sh` + `tests/epubcheck.rs`（ignored，门控 `NOVEL_GENIUS_EPUBCHECK_JAR`）。自造 EPUB2/EPUB3、封面+样式+字体、真实样书 EPUB3 均零错误（§4.6）。
- **C CLI 补齐**：`--cover <图片>`（png/gif/svg/jpg/jpeg→ mime）、`--style simple|webnovel|classic`、`.ngproj` 源逐字导出已确认书（拒绝 `--heading/--additional/--split-length/--encoding` 重切）、`--save-project <路径>`（成书后存档，不覆盖旧文件，`--check-only` 下拒绝）。批处理拒绝单本专属开关。6 项集成测试（`tests/cli_extras.rs`）。
- **D EasyPub 配置读取**：`legacy_import::easypub` 解析 `config.xml`（去 BOM，roxmltree）/`ereaders.xml`，提取 XMLVersion、AdditionalReg/FullReg、RecentOptions/AdvancedOptions、设备型号与字体；`report()` 只读列出正则与选项并标注「.NET 方言」需差分。CLI `--easypub-config <文件>` 仅报告不改正文。**仅读取解析侧，卷层级行为差分待 Windows（§6.2）**。
- **G 拼音还原（用户词表+预览）**：`review::pinyin_restore(text, pairs)` 仅替换用户确认词表精确命中的带声调拼音区间（`toned_spans`），保留间隙与顺序、计数；`Workflow::with_pinyin` 在错字词对后、去重前应用。CLI `--pinyin <词表>`；桌面「规则」页导入拼音词表→预览逐章确认，`pinyin_enabled` 默认关，授权后自动整理直接还原。**无内置词典，多音/同音须用户确认**。
- **H 简繁词组消歧（保守 curated，部分覆盖）**：`convert::to_traditional_phrased` 单遍最长匹配（首字索引），约 250 条 curated 词组纠正字级默认（头发/皇后/山谷/餅乾/方便麵/放鬆等）；`Plan.convert_phrases` 默认关、仅 Traditional 生效。CLI `--convert-phrases`（须 `--convert s2t`）；桌面「校对」页简→繁下开关。**非 OpenCC 质量，未覆盖词仍走字级，须复核；非幂等**。
- **E1 章节多选删除**：目录 Cmd（platform）点击切换多选、Shift 点击按可见顺序选范围、单击单选；`selected_set` 文档变化后清空；「删除选中」逆序移除、结构预览确认、拒绝空选/全选。
- **E2 行内多标题（检测先于修正）**：`heading::detect_inline_titles` 仅在空白边界复用 `parse` 且只计 `clear` 标题（散文「见第1章或第2章」不误判），`analyze` 报 `InlineTitles`（仅提示）；`break_inline_titles` 仅插入换行（去换行后逐字一致）；桌面「行内多标题拆分」把本章拼接标题断行后重分本章，结构预览确认。
- **F 目录拖拽重排**：level≥1 章/节行 `on_drag`/`on_drop`（卷不动、锁定禁用），落点 `move_chapter` 生成结构预览；幽灵标签跟随指针。与既有上移/下移并存。

验证：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全绿；门控 ignored（`local_reference`/`heading::reference_diagnostics`/`book_export` Calibre 双格式/workflow Calibre/`epubcheck`/`perf`）在提供实物与工具后均通过。**Windows 差分、真机 Kindle、双平台 IME 手测、词典配对、标点语义、EasyPub 卷层级差分、KFX、签名公证、Windows 发布、CI 仍为外部阻断（§6.1/§6.2/§6.3），未计为通过。**

### 5.6 第五轮补完（整合体验与本机缺口闭合，2026-12-28）

依据 [history/completeness-gap-analysis](completeness-gap-analysis.md) 的本机真缺口清单开发（更正旧基线误判后）：

- **友好结果报告**：`Report::detail_lines` 分项报告（每类改动数+字数差+异常清单）；桌面结果面板（分项/产物/打开输出目录/撤销/关闭），一键整理/成书后呈现。
- **审核→修复闭环**：`review::audit_fixes` 把 18 项检测映射到 Plan 补丁/拼音导入/结构去重/人工（`FixKind`）；桌面审核面板每项「应用并预览/导入拼音词表/删除重复章」。
- **批处理目录化+拼音+取消+重试**：`batch::collect_inputs`（目录递归/`.txt` 过滤/自然排序去重）、`natural_cmp`、`BatchControl`（pinyin/cancel/retries）；CLI `--recursive`/`--retry`、批处理允许 `--pinyin`；桌面选择目录/递归/重试/取消按钮。
- **完整章节树编辑**：`model::set_level`（重父级）+`insert_volume`（插入空卷）；桌面升为卷/设为章/设为节/插入卷（结构预览）。
- **标点连击归一（opt-in）**：`normalize_punct_runs`（。。。→。 等，默认关、预览、仅汉字邻接、幂等）；组合标点完整语义待老工具差分。
- **设备字体查询**：`easypub::device_fonts`/`font_mapping_report` 只读；完整设备专属导出映射待 EasyPub 差分。
- **方案预设**：`conservative_plan`/`webnovel_plan`/`preset_plan`（智能/保守/网文精校/Kindle）；桌面「方案预设·一键日常」+ 三主按钮。
- **文件拖入/Finder 打开（机制）**：根容器 `on_drop::<ExternalPaths>`、`Application::on_open_urls` 队列、`url_to_path`/`percent_decode`、Info.plist `.ngproj` 文档类型+导出 UTI；bundled 交互需实机手测。
- **屏蔽码保守不扩**：`restore_mask` 不扩充 `·/•` 间隔号（避免误删马克·吐温类人名），保真优先。
- **插图/HTML 嵌入延后**：原未承诺的较大独立特性，单独立项再做。

验证：fmt/clippy/test 全绿（约 308 默认测试，app 9）；门控 ignored（实书/Calibre/EPUBCheck/性能）全通过。剩余语义差分与外部验收门槛见 [差距分析 §4/§5](completeness-gap-analysis.md)，未计为通过。

### 5.7 第六轮（GUI 实机冒烟 + 自审 + CI + 插图嵌入，2026-12-28）

- **GUI 实机冒烟（macOS）**：`bundle-macos.sh` 打包 ad-hoc 签名 .app，`open --args 自造样本` 启动加载成功；窗口截图（`docs/assets/gui-smoke-presets.png`）确认三主按钮、章节 ??? 告警、方案预设四按钮、输入编码选择渲染无重叠无崩溃。动作触发面板与 tab 切换的交互手测仍需人工点击（远程环境无法自动点击）。
- **Part2 自审修复**：`collect_dir` 符号链接环防护（canonical 访问集合，含测试）；`apply_audit_fix` Plan 补丁触发自动保存。
- **CI 工作流**：`.github/workflows/ci.yml`——macOS 全量 fmt/clippy/test/bundle；ubuntu/windows 核心交叉；Windows 桌面实验性（continue-on-error）。app 补 Windows 后端依赖 `gpui-pre-windows`（target 限定，实机待验证）。
- **P2-9 正文插图嵌入**：`![描述](路径)` 约定，`image_base` 以源文件目录解析（CLI/批处理/桌面）；核心图片类型（png/jpeg/gif/svg）存在才嵌入，去重写入 `images/`+OPF manifest+插图 CSS；缺失/不支持/无基准引用保留字面不丢字；回读校验器计入 `<img>`（`epub::line_expectation`）。插图 EPUB3 实测 EPUBCheck 零错误。任意行内 HTML 仍默认 XML 转义（保 EPUB 合规）。

验证：fmt/clippy/test 全绿（约 312 默认测试，app 9）；门控 ignored 全通过；插图 EPUB3 EPUBCheck 零错误。

### 5.8 第七轮（屏蔽码安全扩充 + HTML 子集透传 + Windows 脚本 + CI，2026-12-28）

- **屏蔽码安全扩充**：`restore_mask` 增装饰性干扰符（`▁▂▃▄▅▆▇█░▒▓〓﹏﹋﹌〰`，与 review JAM_CHARS 对齐）；仍不删 `·/•` 人名间隔号与 ★→ 等可能合法符号。测试覆盖。
- **有限 HTML 子集透传**：白名单成对 `em/strong/b/i/sub/sup`（无属性/内层无`<`/开闭一致）+ `<br>` 透传，其余转义；统一段解析 `epub::line_segments`/`Segment`，回读校验 `ExpectedChild` 适配。含 HTML 的 EPUB3 EPUBCheck 零错误。
- **Windows 打包**：`scripts/bundle-windows.ps1`（release+便携 zip+可选 NSIS）已实机运行通过，生成 `target/NovelGenius-windows-portable.zip`（5.88 MB）；`scripts/windows/installer.nsi`（MUI2 安装/卸载）需安装 `makensis` 后实测。
- **CI**：`ci.yml` 增 `workflow_dispatch` 与 `permissions: contents: read`。**根因：本仓库为 SHA-256 对象格式**，`actions/checkout` 默认以 sha1 init 致 `mismatched algorithms: client sha1; server sha256`；改用手动 `git clone`（自动协商 sha256）+ `git checkout --detach ${{ github.sha }}` 修复。macOS runner 排队较慢。

验证：fmt/clippy/test 全绿（约 315 默认测试，app 9）；门控 ignored 全通过；插图/HTML EPUB3 EPUBCheck 零错误。

## 6. 后续规划（优先级路线）

合并原 03 §7 里程碑（M4/M5/M6）、原 13 §4 验收门槛与 §2 复刻矩阵缺口。原 M0–M3 的本机可实现范围已落地（§1/§5），但 **M1/M3 的 Windows 差分与外部验收门槛未闭合**，发布前须按能力对照表（原 03 §1.3，规划部分归 [DESIGN](../DESIGN.md)）与本文 §2 矩阵逐项核对。**当前基线的逐条实证差距（含已修复 bug 更正、真缺口与外部阻断）见 [history/completeness-gap-analysis](completeness-gap-analysis.md)。**

### 6.0 验收总则（各优先级通用）

- 每项修复有失败复现与回归断言；自造脏文本覆盖有效输入与反例；单本与批量输出一致；禁止只验证规则可编译或按钮存在。
- 黑盒差分所有差异须解释并复核；"全文一致率 99%"不能抵消哪怕一例未授权丢字；丢字、越界误删、无关改动、撤销不还原均阻断。
- `write_epub2` 与本项目默认选项生成字节相同，不等于与 EasyPub 逐字节相同；执行顺序是本项目设计，待对照，不宣称是旧版内部顺序。
- 性能单独报告：423.5 万字、20 条组合规则目标 1–2 秒且后台不卡 UI（原 M1 验收），不能以速度换正确性。
- 进度以 PR 代码、测试与明确标注的未验收项记录，不预先勾选后续计划；实物与对照产物不入库。

### 6.1 P1 —— 外部工具/平台验证（发布阻断）

1. **Windows 实机黑盒差分**（M1/M3 门槛）：🟡 **部分完成**（2026-12-28 Windows 实机）。txtFormat 已完成 30 组对照（≥20 目标达成，`r01`–`r08` 8/8 与预期逐字节一致，其余差异见 §7.5）；EasyPub 已完成正则分章、EPUB/MOBI/AZW3 导出及 `mobiformat` 0/1/2 对照（§7.5）；Windows 桌面 GUI 已本机实测 Calibre 自动探测与「全部」三格式导出成功（CI `desktop-windows` 为必过项且通过）。**尚未闭合**：`remove` 行序替换与本项目单遍最长匹配裁定、换行方言裁定、卷层级对照、86 候选预设全量配对，以及双平台 IME/鼠标人工手测（第 5 条）。所有实物、截图、清单和输出留在本机 `reference/windows/`，不提交、不上传。
2. **Calibre 三格式重验** ✅ 已完成（2026-12-27）：本机 `brew install --cask calibre`（9.21.0），自造样本与真实样书 `--format all` 生成双格式/旧版/AZW3 + `kindle::inspect` 容器复查 + 回转 EPUB 对照通过（§4.3）。无 Calibre 优雅失败保留 EPUB 亦已验证。
3. **EPUBCheck** ✅ 已完成（2026-12-28）：EPUBCheck v5.4.0 + Java 27，自造 EPUB2/EPUB3、封面+样式+字体嵌入、真实样书 EPUB3 均 0 error/0 warning（§4.6）；`scripts/epubcheck.sh` + 门控 ignored 测试。目录与全文链接合规由 EPUBCheck 校验；设备阅读效果仍待真机（下条）。
4. **真机 Kindle / Kindle Previewer**：其他格式与设备上的分页、字体、封面、目录跳转；2026-12-26 真机仅覆盖一台设备的一份双格式 MOBI（§4.1），作者 `Unknown` 提示需在正式界面复核。
5. **双平台 IME 与鼠标手测**：Win 微软拼音/搜狗/微信，mac 原生拼音/搜狗；无崩溃、候选窗不飞屏；对话框/按钮/编辑器光标需人工在窗口确认（无头验证只覆盖逻辑与加载）。

### 6.2 P2 —— 功能补齐（本机可开发）

1. **CLI 补齐** ✅ 已完成（2026-12-28，§5.5）：`--save-project` 工程存档、`--cover` 图片封面、`--style` 样式选择、`.ngproj` 逐字导出（规则库导入/广告删除/批处理/按长度分章已于第三轮补齐，§5.3）。
2. **老配置导入** ✅ 读取侧已完成（§5.5）：EasyPub `config.xml`/`ereaders.xml` 解析+只读报告（`--easypub-config`），custerr/replace 按推断词对格式实现。**卷层级行为与词对语义仍待实物差分确认（§6.1 Windows）**。
3. **内置词典配对**：86 候选预设名未成可执行规则（18 与帮助同名、68 待关联）；约 2.8 万三字串未证实为词对。**法律边界：词典需用户本机导入，不内置分发**；配对须经行为差分，不能用名称覆盖率替代。
4. **拼音自动还原** ✅ 已完成（用户词表+预览，§5.5）：`review::pinyin_restore` + `Workflow::with_pinyin`，CLI `--pinyin`、桌面导入→预览确认，默认停用、授权后自动整理还原。**无内置词典；多音/同音须用户确认词表，未确认不替换**。
5. **标点补齐（剩余）**：第 11 项规范化从省略号/破折号/直引号扩展到组合标点等（直引号→弯引号已于第三轮实现，§5.3），须老工具差分裁定语义。
6. **章节辅助正则专项** ✅ 检测+辅助拆分已完成（§5.5）：`detect_inline_titles`/`break_inline_titles` 行内多标题检测与预览拆分、章节列表多选删除。**章节前后游离行提取仍仅报告不自动抽取；不规则章号语义待老工具差分**。
7. **目录拖拽重排** ✅ 已完成（§5.5）：level≥1 章/节 `on_drag`/`on_drop` 落点重排（结构预览），与上移/下移/折叠并存。
8. **EasyPub 卷层级差分对照**：与原版卷/章/节层级行为逐项核对（配合 §7 Windows 对照）。

### 6.3 P3 / M6 —— 可选增强与发布打磨

- **简繁词级/语境消歧** 🟡 部分完成（保守词组，§5.5）：`to_traditional_phrased` 约 250 条 curated 词组单遍最长匹配，纠正字级默认（头发/皇后/山谷等），`Plan.convert_phrases`/CLI `--convert-phrases`/桌面开关，默认关、仅简→繁。**非 OpenCC 质量、未覆盖词仍走字级、非幂等，须复核**；完整语境消歧仍待自研纯 Rust 方案（OpenCC 为 C 绑定需 libopencc，不可用）。
- **KFX、期刊与同步能力评估**：kindlegen 高级选项（strip/sync/periodical/ASIN）语义未证实，以 Calibre 替代，不预设参数；**HTML/插图嵌入**（章节内嵌 HTML/图片）。
- **M4 Windows 发布**（前置：P1 Windows 差分通过）：单 exe + NSIS + 免安装 zip；性能 pass（`lto=fat`/`codegen-units=1`/`strip`）；设置页、错误兜底、跨平台日志；用户手册 + txtFormat/EasyPub 迁移指南；`windows-latest` CI。验收：能力对照表 txtFormat 项全过；423.5 万字性能回归达标。
- **M5 macOS 发布**：.app + **签名 + 公证** + dmg（预留 Apple Developer 账号与 notarization 流程）；`macos-latest` CI；mac IME 手测。验收：能力对照表 mac 项全过；同编码、同换行、同规则的 TXT 与 Windows 逐字节一致；成书输出按内容、结构与显示效果比较，单独记录时间、标识符等差异。
- **规则插件、自动更新、无障碍（accesskit）**。
- **按需评估（原未列入实现范围，不承诺）**：BIG5 编码；UMD/DOC/JAR/CHM/HTML/PDF/RTF 杂项转换；EasyPub 预定义标题组合下拉、原版 CSS 变体、ereaders.xml 设备字体映射。

## 7. Windows 黑盒对照操作要点

**已于 2026-12-28 在 Windows 实机完成一轮本体黑盒对照**（结论见 §7.5）；下方操作要点仍保留用于后续增量补测。对照范围与老工具规格见 [reference/txtformat-easypub](../reference/txtformat-easypub.md)。只用自造样本；原软件、设置、截图及全部工作文件留在本机 `reference/windows/`，不提交、不上传。

### 7.1 准备工作副本

在项目根目录运行 `cargo run --locked --example windows_compare -- prepare`。默认工作目录为 `reference/windows/`；目录已存在时，在 `prepare` 和 `check` 后都追加同一个新路径，如 `reference/windows/run02`。

- 源文件在 `crates/core/tests/fixtures/txtformat/`（UTF-8 无 BOM、LF）。把工作目录的 `input/` 原样复制到 Windows；三份 TXT 均为 GB18030、CRLF，保留末行换行、空行、Tab 和行尾空格。不要经剪贴板或编辑器转存。
- `input/input.txt` 是每次重开的原文。`expected/` 是本项目独立计算的预期，**不能复制到 `actual/`**。`actual/` 只放 Windows 实测九份正文，其他证据放同级 `notes/`。
- 用 txtFormat V2.10 的独立副本，关闭程序后将工作版 `custreg.txt`、`remove.txt` 放到副本的同名文件位置。记录 Windows 版本、系统代码页、软件版本、实际读写编码和换行、开关及执行顺序。若只支持 ANSI，注明实际代码页，不假定等于 GB18030。

### 7.2 txtFormat：九次独立操作

**每次重开原文，光标回文首，范围全文，只做一项一次**，关闭额外整理。先查找并记录命中位置、可见捕获及次数，确认后替换，按原编码和行尾另存；再撤销核对原文，关闭不回存。无命中也保留真实另存结果；报错则留截图并注明缺项，不代填。

1. 勾选正则，从自定义合集分别选择 `r01` 至 `r08`，逐次"全部替换"，另存 `actual/r01.txt` … `actual/r08.txt`。每组三行是名称、模式、替换。`r07` 第三行确为空，查找或高亮不应改文；确认执行替换才删除，不输入引号或空格。
2. 重开原文，核实副本仍用自造 `remove.txt`，审阅后只执行字面清单"自定义替换"，正文另存 `actual/remove.txt`，不是复制清单。不要先运行广告检查，它会改写清单。

| 样本 | 观察点（不是旧工具实测值） |
| --- | --- |
| C03–C05 | r01 全半角双位数与 `$2`、`$1` 换序；r02 前后断言与模式内 `\1`；r03 四位码点与非汉字对照 |
| C06–C07 | r04 消耗换行前一字符，r05 显式 `\r\n`，都要检查"灯"是否丢失；r06 区分新行、Tab 与字面 `\n` |
| C10–C12 | 清单首项有前导全角空格，第二项有尾随半角空格；核对普通逗号、无空格标签、点号、重复与重叠词。r07 只针对两位数字试投标记，核对两侧正文 |
| C02、C17–C20 | r08 检查行首、缩进、中文及全半角章号，区分句中章号与英文标题 |

### 7.3 补测：每项仍从原文开始，结果分开放 `notes/`

- **换行**：从工作原文另制 LF 版和混合版（仅 C06 "灯"后改 LF），编码不变。各自重跑 r04、r05，保留输入和四份结果，记录打开或保存时是否自动统一行尾。
- **广告检查**：在另一程序副本中清空查找和替换框，单做默认检查。留存生成的清单，检查 C12 网址前后是否夹带正文，不执行删除。
- **格式整理**：先存可选项全关的基线，再每次仅开启一项并截图；不可分开的注明联动。C02、C08–C09、C17 看标题与正文空格、尾空白、空行及排版缩进；C13 半角转全角看小数、英文、网址和符号例外；C14 对照十进制码与坏码；C15 分测屏蔽码、拼音、标点规范和句号分段；C16 硬回车阈值设 8（不支持则记录实际值），比 7、8、9 字及句号结尾。
- **EasyPub v1.50**：从原文选正则分章，自造表达式 `^[ 　\t]*(序言|第[一二三0-9０-９]+章|Chapter +[0-9]+).*`。固定书名"试灯"、作者"样本组"，保存分章列表和选项截图，核对 C01、C19 连续标题形成的空章、C17–C18 分界及 C20 末行。分别尝试导出 EPUB、MOBI、AZW3，保留实际产物及日志，缺项注明原因。检查 EPUB 的 OPF 顺序、NCX 与 HTML 目录跳转、章节正文及封面；Kindle 文件按实际头版本、BOUNDARY 和 EXTH 121 判断单双格式，不凭扩展名推断。证据边界见 §3.4 与 [reference/txtformat-easypub](../reference/txtformat-easypub.md)。

### 7.4 回收与判定

原样带回 `actual/` 和 `notes/`，在项目根目录运行 `cargo run --locked --example windows_compare -- check`。逐项核对缺件、编码、行尾和首个差异，保留原始文件。九项一致也不代表全部兼容；丢字、越界误删、无关改动或撤销不还原均阻断验收。

### 7.5 本轮 Windows 实测结论与差异裁定（2026-12-28，仅事实记录）

全部在本地沙盒副本上运行（原安装目录未改动，自造样本未改动），后期采用屏外非激活消息驱动验证，证据文件与截图仅留在本机 `reference/windows/notes/`、`reference/windows/easypub_outputs/`。共完成 **txtFormat 30 组**（官方 9 + 换行 4 + 内置正则预设 8 + 格式整理 8 + 广告检查 1）与 **EasyPub 多组导出/参数对照**。

1. **官方正则 `r01`–`r08`：8/8 逐字节一致。** `windows_compare check` 确认均为 GB18030、无 BOM、CRLF；老工具弹窗命中数为 `2,1,2,1,1,1,2,5`，与项目预期一致；另存后撤销均完整还原原文。
2. **`remove` 清单：行为差异，非随机偏差（待产品裁定）。** 老工具按 `remove.txt` **行序逐行顺序替换**（先删 `潮报` 使 `潮报加页` 变为残留 `加页`，后续 `潮报加页` 不再命中；首处差异 15:15，输出 955 B vs 本项目 951 B），而本项目 `LiteralRemover` 为 Aho-Corasick 单遍最长匹配。此外老工具执行自定义删除后**物理删除工作目录下的 `remove.txt`**（本项目不删用户文件，保留此安全行为）。
3. **换行语义：老工具保留原换行，且 LF 下 r04 有丢字缺陷（待裁定）。** 纯 LF 与混合换行输入另存后仍保持 LF/原 CRLF 分布（不统一改 CRLF）；r05（显式 `\r\n`）在 LF 下 **0 命中**；r04 在 LF 与混合换行下合并时**丢掉汉字「灯」**（少 2 GBK 字节），CRLF 下正常。本项目 `CrLfView` 将 LF 补成 CRLF 视图再匹配，4 组均保留「灯」且 r05 在 LF 下可命中——避免了老工具的丢字缺陷，但与老工具严格换行匹配语义不同，按差异记录，不宣称逐字节兼容。
4. **内置下拉预设：多数是「查找」预设，默认替换串为空（重要阻断性证据）。** 除「嵌套的双引号」（替换 `‘$2’`）外，「引号不匹配 / 屏蔽字 / 防和谐间隔符 / 半角标点符号 / 字母串 / 数字串 / Unicode 码」默认替换框均为空，直接「全部替换」会**删除匹配内容而非转换**（如 Unicode 码预设把 `&#28783;` 删去而非还原成汉字；半角标点、字母串、数字串预设会删掉正常标点/文字）。实证「候选名 ≠ 可执行替换规则」，本项目维持不内置未配对规则的策略。
5. **格式整理（`6060` 执行）表现为固定预设（观察项）。** `6090` 选项对话框各单选切换关闭重开后确已持久化，但 8 组不同开关下 `6060` 输出 sha256 全同（1004 B）：数值统一半角化、C15 `?!`→`？！` 而 `......` 保留、C14 十进制码未还原，不随数值/英文/标点不转换开关变化。
6. **广告检查夹带正文，检查/删除分离与人工审阅不可省。** 内置第 1 项（模式长 12,626 字符）点检查后弹「共找到 14 种不同类型的对象 16 条」，正文未改，工作 `remove.txt` 由 49 B 变为 264 B（15 个非空词条）；词条包含夹带前文的网址行、`3.14 A.B ...` 等正常正文整行，以及 `' 。'`、`'　，'` 等带空白短词条。若不经审阅直接删除会造成严重误删。
7. **EasyPub 分章与本项目一致，EPUB 目录/正文跳转结构正常。** 固定书名「试灯」、作者「样本组」与 §7.3 正则：EasyPub 分出 **7 章**（行号 1/2/29/31/33/35/36），去前导全角空格但保留内部全角空格；句中 `第3章` 不误判；`chapter0`（序言 C01）与 `chapter5`（第5章 C19）**两个连续标题空章均保留**（`forceemptychapter=1`）；`removeblankline=1` 下第 1 章 24 段正文、末行 `末行：灯还在。` 完整。本项目 `chapter::split` 同样分出 7 章，7 个标题与逐章非空正文行 **100% 一致**（含两个空章位置）。EasyPub EPUB：`mimetype` 首项 Stored；OPF/NCX/章节 HTML 有 BOM，`container.xml`/CSS 无 BOM；spine `cover → htmltoc → chapter0..6`（本次 `cover` `linear="no"`，与 1578 章实物样本 `linear="yes"` 不同，属配置相关）；NCX 9 项（封面+目录+7 章）、HTML 目录 7 项，链接与章节文件全部对应；文字封面 `cover.html` 在，无图片封面。
8. **EasyPub Kindle 格式与 `mobiformat` 实测（修正旧「扩展名推断」边界）。** `mobiformat`（`config.xml`）决定内部格式，与 `.mobi`/`.azw3` 扩展名无关：`0`=Dual（v6 头 rec0 + `BOUNDARY` rec10 + v8 头 rec11，`EXTH 121=11`、`125=1`）；`1`=纯 MOBI7（仅 v6 头，无 `BOUNDARY`，`EXTH 121=0xFFFFFFFF`，7,827 B）；`2`=纯 KF8（仅 v8 头，无 `BOUNDARY`，12,724 B）。默认 `0` 下 `.mobi` 与 `.azw3` 都是双格式，文件大小同为 16,372 B，仅 32 个字节位置不同（Palm 时间戳、两处头 UID/时间与两处 `EXTH 113` ASIN），与实物样本规律一致。
9. **捕获 EasyPub 实际 kindlegen 调用（解开 §16 待验项）。** 命令为 `"…\bin\kindlegen_v2.9.exe"  content.opf -c1  -o easypub-<8hex>_out.mobi`（输入是生成目录的 `content.opf` 而非 `.epub`，`-c1` 对应 `kindlegencompress=1`）。`mobiformat` 0/1/2 三次 kindlegen 命令**完全相同，不传 `-t1`/`-t2`**，也未见 `-strip`/`-sync` 透传——单双格式由 **EasyPub 拿到 kindlegen 双格式产物后自行后处理裁切**实现。
10. **Calibre 与本机 Windows GUI 补充验证**：Calibre 9.21.0 安装于标准目录可被 `calibre::locate()` 自动探测；core 三格式测试、CLI `ng-book` 默认探测、桌面「全部」三格式导出（`book.mobi` 含 `BOUNDARY`、`book-legacy.mobi` 无 `BOUNDARY`、`book.azw3` KF8，退出码 0、无 `panic.log`）均通过。CI Windows 必过项通过；macOS `desktop-macos` 手动触发因 arm64 公共 runner 排队 15 分钟取消（`steps: []` 未执行代码），mac 默认 Calibre 路径优先级代码未改动。

**仍未闭合（不计为通过）**：卷/章/节多级层级行为、`custerr.txt`/`replace.txt` 实物样例、86 候选预设全配对、`mobistrip` 0/1 切换对产物的影响、全新无配置环境的出厂默认值、Kindle 真机阅读效果、双平台 IME 人工手测。
