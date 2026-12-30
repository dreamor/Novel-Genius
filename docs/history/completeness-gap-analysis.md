# 完成度实证差距分析（历史档案）

> **⚠️ 历史基线（2026-12-28）· 已归档**：本文记录的是 `72c4670` 基线的实证差距，其中多数真缺口已在
> `fix/analysis-round3` 分支修复（NG-001…NG-015、§6–§7 各节）。**本文不能再直接作为当前待办清单**；
> 当前完成度与待办以 [STATUS](../STATUS.md) 为准。

> **基线**：`72c4670`（2026-12-27）+ 本轮未提交改动（2026-12-28，见 [工程分析 §5.5](engineering-plan.md)）。
> **方法**：不以"函数是否存在""测试是否全绿"为完成标准，而以"实际使用者能否一键得到正确成品"为验收目标；
> 但每条结论必须有**当前代码（file:line）**或**实书实测命令输出**佐证，区分三类状态：
> - ✅ **已完成**：当前基线已实现并有证据；
> - 🟡 **真缺口**：当前基线确实未完成、本机可开发；
> - 🔴 **外部阻断**：需 Windows 实机/真机/开发者账号/老工具差分等外部环境，本机不能闭合，**不计为通过**。
>
> **重要更正**：此前一份产品审查列出的 P0 数据安全 bug（01–07）与多项"缺失"论断，经逐条读码与实书实测，
> **绝大多数在当前基线已修复/已实现**，该审查应是针对重构前（[工程分析 §5.1–§5.4](engineering-plan.md) 之前）的旧代码。
> 本文不认领已修复的 bug，也不夸大完成度；只认真正开放的缺口。

---

## 0. 核心结论

1. **产品方向正确**：面向中文小说的"自动化校对/格式整理/章节整理/电子书制作"，编辑器是辅助。当前架构（Rust 核心 + GPUI 桌面 + 统一 `Document` 事务 + `OwnedBook` 模型 + `Plan` 方案 + `Workflow` 流水线 + Calibre 桥接）支撑这一方向，**无需推倒重来**。
2. **一键骨架已存在**：桌面已有「自动整理」（预览）与「自动整理并导出」（整理+成书一次完成）；CLI `--auto` 实测把实书 ??? 告警从 **1574 → 11**；`report.json` 含逐类计数、逐阶段字数差、TXT 往返校验与产物检查。
3. **尚未达到"经验收的完全替代"**：真正开放的是**整合打磨层**（批处理目录化、审核→修复映射、友好报告呈现、完整树编辑、标点覆盖）与**外部验收门槛**（Windows 差分、真机、IME 手测、签名/公证、CI 等）。
4. **数据安全要害已防护**：覆盖防护、重排换行边界、跨卷去重、低置信度保护、规则隐式授权、关窗落盘、恢复存档不受无效方案阻断——均有代码与测试佐证（§2）。

---

## 1. 理想一键流程 vs 当前实现

用户理想操作：`选择 TXT → 选方案（可默认）→ 点「自动整理并制作电子书」→ 得到 TXT/EPUB/MOBI/AZW3`，异常单独报告。

| 阶段 | 理想自动操作 | 当前实现 | 状态 | 证据 |
| --- | --- | --- | --- | --- |
| 导入 | 编码识别/BOM/换行/统计 | `text::decode_strict_with_meta` + `normalize_to_lf`；桌面可手选输入编码 | ✅ | `storage.rs:135`、`panels.rs:246-262` |
| 初步分析 | 书名/作者/章节模式 | `publication::suggest_metadata`（保守，歧义不猜不联网） | ✅ | `batch.rs:120`、`publication.rs` |
| 结构保护 | 卷章结构、保护标题/合法内容 | `heading::parse`/`is_heading` 保护；`Document` 边界校验 | ✅ | `heading.rs`、`document.rs` |
| 文本清洗 | 无效字符/乱码/已授权广告 | `Plan`（trim/compact/decode）+ 已授权 `--custreg`/`--remove` | ✅ | `automation.rs:98-160`、`ng-book.rs:build_library` |
| 正文校对 | 错字词典/干扰符/确认拼音 | `review::parse_pairs` + `pinyin_restore`（用户词表）+ `restore_mask` | ✅ | `review.rs:180`、`workflow.rs:with_pinyin` |
| 标点整理 | 全半角/引号/省略号/破折号/组合 | `Punctuation`(Keep/Chinese/Ascii) + `digits`/`letters` + ellipsis/dash/quotes | 🟡 | `format.rs:9-13,144-188`；**组合标点待扩** |
| 段落整理 | 硬回车/缩进/空行/句号分段 | `detect_wrap`/`join_after`/`indent`/`blank_lines`/`split_sentences` | ✅ | `automation.rs:auto_plan`、`format.rs` |
| 章节整理 | 标题规范化/编号/排序/重复检测 | `normalize`/`renumber`/`reorder`/`duplicate_exact` | ✅ | `heading.rs`；auto_plan 含 `numbers:Keep`+`reorder` |
| 章节排版 | 标题独立成行/标题间距/正文间距 | `blank_lines`/`paragraph_blank_lines`/`space_body` | ✅ | `automation.rs:135-160` |
| 整理后复检 | 重号/缺号/倒序/空章/字数统计 | `heading::analyze` + `Report.before/after` | ✅ | `workflow.rs:84-110` |
| 自动成书 | TXT/EPUB2/3/MOBI/AZW3 | `Outcome::publish` + Calibre 桥接 | ✅ | `publication.rs`、`kindle.rs` |
| 产物验证 | 目录/章数/元数据/结构/报告 | `txt_roundtrip` + `verified` + EPUBCheck（外部 jar） | ✅ | `workflow.rs:354-356`、[工程分析 §4.6](engineering-plan.md) |

**结论**：12 阶段中 11 阶段已落地，唯一 🟡 是标点覆盖范围（组合标点语义需老工具差分）。
但"阶段存在"≠"一键体验完善"——真正的体验缺口见 §4（报告呈现、批处理目录化、审核→修复、树编辑）。

---

## 2. 审查论断更正矩阵（逐条证据）

### 2.1 P0 数据安全论断 —— 当前基线均已防护

| 编号 | 审查论断 | 当前代码证据 | 状态 |
| --- | --- | --- | --- |
| P0-01 | 导出章节清单可覆盖原始小说 | CLI `ng-book.rs:683` 与桌面 `storage.rs:export_chapter_list` 均用 `workflow::write_new` → `tempfile.persist_noclobber`（`workflow.rs:write_new`），拒绝覆盖已存在文件 | ✅ 已防护 |
| P0-02 | 自动重排未修末章换行致标题粘连 | `heading.rs:emit_sorted` 在位移时补齐前章 body/heading 行尾换行；测试 `moving_final_chapter_does_not_glue_lines`、`reorder_fixes_out_of_order_without_losing_any_body` | ✅ 已修复 |
| P0-03 | 合并规则库重新启用已禁用删除词条 | `ng-book.rs:build_library`：`--remove` 前若 `!literals_enabled` 先 `literals.clear()`（注释"不能把 JSON 中禁用的旧词条并入新授权"）；`--custreg` 仅启用新增 `[start..]` | ✅ 已防护 |
| P0-04 | 重复章判断未考虑所属卷/子章节 | `heading.rs:duplicate_exact` 按 `(parent, level, title, h.raw, body)` 分组，`parent` 为卷/章下标；跳过有子节点（`next.level > c.level`）与空正文者 | ✅ 已处理 |
| P0-05 | 自动重排移动低置信度章节 | `heading.rs:reorder` 仅 `confirmed(c)`（`clear && level 匹配 && title==raw.trim`，见 `agrees_with`）且 `Kind::Chapter` 有号者参与；低置信度（clear=false）原位保留 | ✅ 已处理 |
| P0-06 | 无效排版方案阻断项目保存/自动恢复 | `storage.rs:snapshot()` 不调用 `plan.validate()`，`save_recovery`/`save_project` 照常落盘；仅 `export_plan`（导出 JSON）校验 | ✅ 不成立 |
| P0-07 | Mac 关窗未确保防抖保存完成 | `main.rs:838 on_window_should_close` → `prepare_to_close` → `flush_recovery`（取消定时器、同步落盘）；IME 组字中或落盘失败则阻止关窗 | ✅ 已防护 |

### 2.2 功能"缺失"论断 —— 当前基线已实现

| 审查论断 | 当前代码证据 | 状态 |
| --- | --- | --- |
| 4.1 正文数字/英文全半角转换缺失 | `Plan.digits/letters: Punctuation`（`automation.rs:20-21`）；`format.rs:144-145` 对 `0-9/０-９`、`A-Z/a-z/Ａ-Ｚ/ａ-ｚ` 按 Chinese 全/Ascii 半/Keep 转换；桌面 UI `panels.rs:371-389` 暴露选项 | ✅ 已实现 |
| 5.1 导出目录重新猜层级，与桌面/项目不一致 | `model.rs:58,88` 转 `Book` 时保留 `level: c.level`；`epub.rs:toc_tree` 直接用 `chapter.level` 建树，不再按标题推断 | ✅ 已统一 |
| 5.2 字体子集漏书名/作者/展示标题/封面/目录 | `epub.rs:font_text` 收集 `"封面目录导航正文0123456789. "` + `book.title` + `author` + 每章 `title`（展示名）+ `heading` + `body` | ✅ 已收集 |
| 自动整理与导出未串联，需手工切面板 | 桌面顶栏「自动整理并导出」`main.rs:792-794` → `auto_export` → `organize(Action::Export(dir))` 一次完成整理+成书 | ✅ 已串联 |
| 没有统一处理报告/产物检查报告 | `workflow.rs:Report`（before/after/formatting/corrections）+ `summary()` + 逐阶段字数差（rules/corrections/deleted/other_delta）；`report.json` 含 `processing`/`summary`/`txt_roundtrip`/`verified`/`warnings` | ✅ 已有（呈现待打磨，§4） |
| 桌面无法手选输入编码，BIG5 仅导出可选 | `storage.rs:135` 打开时应用 `input_encoding`；`panels.rs:246-262` 输入编码选择（"仅下次打开 TXT 生效"） | ✅ 已支持 |
| 批处理不能用 --auto | `ng-book.rs:62` "批处理支持 --auto 和 --review"；`run_batch` 复用 `batch::run_with_pairs` | ✅ 支持（目录化待补，§4） |
| 自动整理不执行用户授权规则/词对 | 桌面 `organize(Action::Apply/Preview)` 用 `authorized_pairs()`/`authorized_pinyin()`；CLI `--auto` 仅与 `--plan` 互斥，可叠加 `--custreg/--remove/--review/--pinyin` | ✅ 已支持 |

### 2.3 核心实证论断 —— 实书实测裁定

> 审查称"自动整理后 1,570 个不规范标题一个都没处理，章节列表充满 ???；字数 -2,826"。

**实测（当前基线，release，实书 1,578 章/383 万字）**：

```sh
ng-book reference/八十年代渔猎日常.txt target/audit-plain --format epub --export-chapter-list target/plain-list.tsv
ng-book reference/八十年代渔猎日常.txt target/audit-auto  --format epub --auto --export-chapter-list target/auto-list.tsv
grep -c '???' target/plain-list.tsv   # 1574
grep -c '???' target/auto-list.tsv    # 11
```

| 指标 | 默认分章（无 auto） | `--auto`（完整 auto_plan） |
| --- | --- | --- |
| ??? 告警行 | **1574** | **11** |
| 剩余告警构成 | — | 重号 6、空章 4、低置信度若干、重复标题 1（按设计留待人工） |
| 非空白正文 | 3,830,563 | 3,827,737（-2,826：破折号 -2,884 + 省略号 +58） |

**裁定**：当前 `--auto`（含 `numbers:Keep` 规范化 + `reorder` + 缩进 + 空行 + 硬回车续行）**消除了 1563/1574 个 ???**。
审查所引"1570 不变"的结果来自 **`Plan::standard` + 标点** 方案（仅 trim/compact/decode + ellipsis/dash/quotes），**不是完整 auto_plan**。
剩余 11 项恰是"无法可靠自动判定"的异常（重号/空章/低置信），符合"异常单独报告"的设计目标。
`report.json` 的 `processing.after.issues` 与 `txt_roundtrip`/`verified` 记录了这些异常与产物校验。

---

## 3. 两款软件复刻覆盖（当前基线）

### 3.1 txtFormat 11 项格式整理

| 原版项 | 当前实现 | 状态 |
| --- | --- | --- |
| 去行尾空白 | `Plan.trim_trailing` | ✅ |
| 以句号重新分段 | `Plan.split_sentences` | ✅ |
| 全半角及标点转换 | `Punctuation` + `digits`/`letters` 独立 | ✅（组合标点待扩 🟡） |
| 去除非标题行空格 | `Plan.compact_han`（汉字间空格，标题保护） | ✅ |
| 自动处理硬回车 | `detect_wrap`/`join_after`（阈值+保护） | ✅ |
| 十进制字符码还原 | `Plan.decode_han` | ✅ |
| 自动去广告 | 已授权 `--custreg`/`--remove` + `PossibleAd` 审阅 | 🟡 完整自动策略待老工具差分 |
| 文档排版样式 | `indent`/`blank_lines`/`paragraph_blank_lines` | ✅ |
| 屏蔽码还原 | `Plan.restore_mask`（部分干扰符） | 🟡 覆盖待扩 |
| 带声调拼音还原 | 检测 + 用户词表 `pinyin_restore`（无内置词典） | 🟡 多音/同音须确认 |
| 常用标点规范化 | ellipsis/dash/quotes | 🟡 组合标点待扩 |

> 快速审核 18 项（`review::quick_audit`）是**只读检测**，与"自动修复"尚未建立完整对应（§4 真缺口）。

### 3.2 EasyPub 成书

| 能力 | 状态 | 备注 |
| --- | --- | --- |
| 自动/自定义/附加/按长度分章 | ✅ | |
| 卷章节多级目录 + 折叠树 | ✅ | 导出直接用已确认 level（§2.2） |
| 合并/拆分/重排/改名/重编号/删章/多选/拖拽 | ✅ | 完整树编辑（重父级/跨卷）🟡 |
| .ngproj 保存恢复 + 自动恢复 | ✅ | |
| EPUB2/EPUB3 | ✅ | EPUBCheck 零错误（[工程分析 §4.6](engineering-plan.md)） |
| MOBI 双格式/MOBI7/AZW3 | ✅ | Calibre 实测（[工程分析 §4.3](engineering-plan.md)） |
| 文字/图片封面、三套样式、字体子集 | ✅ | 子集用字已含书名/作者/封面（§2.2） |
| EasyPub config.xml/ereaders.xml 导入 | 🟡 | 读取解析侧已实现（`--easypub-config` 只读报告）；卷层级行为差分 🔴 |
| 阅读设备字体映射 | 🟡 | 已解析设备/字体清单，映射应用到导出未实现 |
| 正文插图/HTML 内容 | 🟡 | 未完整实现（原未承诺） |

---

## 4. 本机缺口实施状态（2026-12-28 第二轮开发后）

> 第一轮实证差距列出后，本轮把**本机可开发**项尽量落地。状态：✅ 已完成（有测试）／🟡 部分（本机机制已做，语义/完整应用待外部差分）／🔴 延后或外部阻断。

### P1 —— 整合与体验
1. ✅ **友好结果报告面板**：`Report::detail_lines()` 分项报告（每类改动数+字数差+异常清单）；桌面 `result_panel`（分项/产物/打开输出目录/撤销/关闭），organize 完成后填充 `last_result`。测试 `report_detail_lines_breaks_down_changes_and_exceptions`。
2. ✅ **审核→修复闭环**：`review::audit_fixes` 把 18 项检测映射到 Plan 补丁/拼音导入/结构去重/人工（`FixKind`）；桌面审核面板每项显示建议+「应用并预览/导入拼音词表/删除重复章」按钮（`apply_audit_fix`）。测试 `audit_fixes_map_detect_to_plan_and_apply_reduces_hits`。
3. ✅ **批处理目录化**：`batch::collect_inputs`（目录展开/递归/`.txt` 过滤/自然排序去重）+ `natural_cmp`；`BatchControl`（取消/重试）；CLI `--recursive`/`--retry`、桌面选择目录/递归开关/重试次数/取消按钮。测试 `collect_inputs_expands_dirs_recursively_and_sorts`、`controlled_batch_applies_pinyin_and_cancels`、CLI `batch_directory_recursive_natural_sort_and_pinyin`。
4. ✅ **批处理拼音**：`BatchControl.pinyin` 经 `Workflow::with_pinyin` 应用；CLI 批处理允许 `--pinyin`，桌面用 `authorized_pinyin`。

### P2 —— 功能覆盖扩展
5. 🟡 **标点覆盖扩展**：新增 opt-in `normalize_punct_runs`（连续重复全角终止标点 。。。→。 等，默认关、预览确认、仅汉字邻接、幂等），接入 Plan/FormatOptions/Counts/报告/审核映射/桌面开关。测试 `punct_runs_opt_in_collapses_fullwidth_terminal_runs_only_near_han`。**组合标点完整语义仍须老工具差分（🔴）**。
6. ✅ **完整章节树编辑**：`model::set_level`（重父级 0/1/2，只改层级不动文本）+ `insert_volume`（插入空卷）；桌面升为卷/设为章/设为节/插入卷按钮（结构预览）。跨卷移动由 `move_chapter`+拖拽支持。测试 `tree_edit_set_level_and_insert_volume_preserve_text`。
7. ✅ **屏蔽码安全扩充**：`restore_mask` 覆盖防和谐间隔符（`* ＊ | ｜ ^ ＾`）+ 装饰性干扰符（`▁▂▃▄▅▆▇█░▒▓〓﹏﹋﹌〰`，与 review JAM_CHARS 对齐，汉字间绝非合法文字）。**仍不删 `·/•`（人名间隔号）与 ★→ 等可能合法符号**。测试 `restore_mask_removes_decorative_jam_but_keeps_interpunct`。完整语义（哪些字符 txtFormat 实际删除）仍待老工具差分确认。
8. 🟡 **设备字体映射**：`easypub::device_fonts`/`font_mapping_report` 只读查询+报告（测试覆盖）。**设备专属字体映射完整应用到导出须 EasyPub 行为差分（🔴）**；本项目导出按用户选定字体子集化。
9. ✅ **正文插图嵌入**：`![描述](路径)` 引用约定，相对路径以源文件目录解析（CLI/批处理/桌面均已接 `image_base`）；存在且为核心图片类型（png/jpeg/gif/svg）才嵌入，去重写入 `images/`、OPF manifest、插图 CSS；缺失/不支持/无基准的引用**保留字面文本不丢字**；回读校验器计入 `<img>`（`epub::line_expectation`）。测试 `illustration_embedded_and_unresolved_reference_preserved`、CLI `cli_illustration_embeds_relative_image_from_source_dir`；插图 EPUB3 实测 EPUBCheck 零错误。**有限 HTML 子集安全透传**：白名单成对标签 `em/strong/b/i/sub/sup`（无属性、内层无 `<`、开闭一致）与 `<br>` 透传，其余/带属性/不配对标签 XML 转义为字面；回读校验计入这些子元素（`epub::ExpectedChild`）。测试 `html_whitelist_passes_through_and_unknown_escaped`；含 HTML 的 EPUB3 实测 EPUBCheck 零错误。任意/嵌套 HTML 仍转义（保 well-formed）。

### P3 —— 产品体验打磨
10. ✅ **桌面交互简化 + 方案预设**：核心 `conservative_plan`/`webnovel_plan`/`preset_plan`（智能整理/保守整理/网文精校/Kindle成书）；桌面「方案预设·一键日常」按钮行 + 既有三主按钮（打开小说/自动整理/自动整理并导出）。测试 `plan_presets_differ_conservatively`。
11. ✅ **文件拖入 / Finder 打开（机制）**：根容器 `on_drop::<ExternalPaths>` 拖入 `.txt/.ngproj` 打开（`drop_open`）；macOS `Application::on_open_urls` 共享队列 + render 排空 + `url_to_path`/`percent_decode`；Info.plist 增 `.ngproj` 文档类型与导出 UTI。测试 `url_to_path_handles_file_urls_and_plain_paths`。**bundled app 的 Finder「打开方式」与拖入交互需实机手测（🔴 外部）**。
12. ✅ **一键吃授权规则**：桌面 `organize(Apply/Preview/Export)` 已用 `authorized_pairs()`/`authorized_pinyin()`；预设仅定义 Plan，授权规则/词对/拼音由用户在规则页显式启用（默认关，符合保真）。CLI `--auto` 仍为固定安全方案（与 `--plan` 互斥，可叠加 `--custreg/--remove/--review/--pinyin`）。

### 4.1 本轮验证
- `cargo fmt --all --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo test --locked --workspace` 全绿（约 308 默认测试，app 9）。
- 门控 ignored（实书 `perf`/`local_reference`/`heading::reference_diagnostics`、Calibre `book_export`×2/`workflow`、`epubcheck`）提供实物与工具后全通过。
- **GUI 实机冒烟（macOS）**：`scripts/bundle-macos.sh` 打包 ad-hoc 签名 .app，`open --args 自造样本.txt` 启动加载成功；窗口截图（`docs/assets/gui-smoke-presets.png`，自造样本无 copyrighted）确认顶栏三主按钮、左侧章节 ??? 告警、中央正文、右侧「方案预设·一键日常」四预设按钮、输入编码选择渲染无重叠、无崩溃。**动作触发面板（结果报告/审核修复）与 tab 切换的交互手测仍需人工点击确认（远程环境无法自动点击）**。
- **CI 流水线（GitHub Actions）**：本仓库为 **SHA-256 对象格式**，`actions/checkout` 默认 sha1 init 致算法不匹配；改用手动 `git clone`（协商 sha256）修复。实测 `core-cross (ubuntu-latest)`✓、`core-cross (windows-latest)`✓、`desktop-windows`✓（gpui Windows 后端 app 构建成功）；`desktop-macos` 因 macOS runner 排队未跑（macOS 已本机 fmt/clippy/test + GUI 冒烟验证）。
- **Windows 侧补充（2026-12-28）**：`calibre::locate` 增加 Windows 常见安装位置（`ProgramFiles`/`ProgramFiles(x86)`/`LOCALAPPDATA` 下的 `Calibre2\ebook-convert.exe`）与 PATH 探测，桌面导出面板新增「Calibre 转换器路径」输入框与「选择程序」按钮并传给两处 `publish`，GUI 实测状态提示正确；`scripts/bundle-windows.ps1` 实机跑通，生成 5.88 MB 便携 zip（NSIS 安装器需安装 `makensis` 后实测）；CI 将 `desktop-macos` 改为仅手动触发（arm64 公共 runner 排队超时），`desktop-windows` 转为正式必过项。
- **仍开放**：P2-5 组合标点完整语义、P2-7 屏蔽码完整语义、P2-8 设备字体完整应用（均待老工具/EasyPub 差分 🔴）；任意/嵌套 HTML 透传（有限子集已做）；Windows NSIS 安装器实测；以及 §5 全部外部验收门槛。

---

## 5. 外部阻断项（🔴 不计为通过）

| 项 | 阻断原因 |
| --- | --- |
| Windows 实机黑盒差分与 GUI/IME | 🟡 部分已完成：2026-12-28 Windows 实机完成 txtFormat 30 组与 EasyPub 分章/三格式/`mobiformat` 对照（8/8 正则逐字节一致，其余差异已定位并记录于 [工程分析 §7.5](engineering-plan.md)）；本机 Windows GUI 与 Calibre 三格式导出已验证；CI `desktop-windows` 必过项已通过。**仍阻断**：`remove` 顺序替换与换行语义裁定、卷层级与 86 预设全配对、Windows/mac 双平台 IME 与鼠标人工手测 |
| 真机 Kindle / Kindle Previewer 阅读效果 | 需设备/预览器人工验证分页/字体/封面/目录跳转 |
| 双平台 IME 与鼠标手测 + 桌面拖入/Finder 打开手测 | 需人工在窗口确认候选窗/光标/对话框/拖入交互 |
| 内置词典配对（86 候选名） | 需行为差分 + 用户本机导入（法律边界：不内置分发） |
| 标点/屏蔽码语义裁定、设备字体完整应用 | 需老工具/EasyPub 差分确认语义 |
| EasyPub 卷层级行为差分 | 需原版对照 |
| 任意/嵌套 HTML 透传 | 有限白名单子集已实现并 EPUBCheck 合规；任意/嵌套 HTML 仍转义保 well-formed |
| Windows NSIS 安装器实测 | 便携 zip 已用 `scripts/bundle-windows.ps1` 实机打包通过；本机未安装 `makensis`，安装/卸载尚未验证 |
| KFX、期刊/同步 | kindlegen 高级选项语义未证实 |
| Apple 签名 + 公证、Windows 发布 | 需 Developer ID/ notarization、Windows 打包 |
| CI 运行（macOS 作业） | Windows/ubuntu/core-cross 在 GitHub Actions 已通过（`desktop-windows` 已纳入必过门槛）；`desktop-macos` 已改为手动触发，最近两次均因 `macos-latest` arm64 公共 runner 排队约 15 分钟取消且 `steps: []` 未执行代码；mac 代码逻辑本机保留但当前未在 CI 云端重跑通过 |

> 替代工具说明：Calibre `ebook-convert` 已集成并验证（首选引擎）；epub3-kindle/Kindling/InkFerry 为可选替代，非必需，不解除上述门槛；Kindle Previewer 免费可本机装，但其校验仍是人工 GUI/设备验收。

---

## 6. 最终验收标准（产品目标）

用户拿到一本未经整理的中文小说 TXT，打开 Novel-Genius，点一次「自动整理并导出」，无需理解正则/章节编号/电子书制作细节，即可得到：
- 排版统一、章节正确、目录可跳转、适合 Kindle 阅读的成品（TXT/EPUB/MOBI/AZW3）；
- **原始文件不受影响**（输入只读、输出 noclobber）；
- 无法确定的问题**单独报告**（重号/空章/低置信/拼音等），不擅自删改；
- 一份**可读的处理报告**说明每类改动数量与字数变化、产物校验结果。

**当前达成度**：骨架与数据安全已具备（§1/§2），实书 ??? 1574→11、EPUBCheck 零错误、Calibre 三格式通过；
第二轮已闭合 P1 全部（友好报告/审核→修复/批处理目录化+拼音）、P2-6 树编辑、P3 预设/拖入/Finder 机制（§4）。
**尚差**：P2-5 组合标点完整语义、P2-7 屏蔽码扩充、P2-8 设备字体完整应用（待老工具/EasyPub 差分 🔴）、任意行内 HTML 透传（保守转义），以及全部外部验收门槛（§5）。
**完全替代两款老软件：尚未达到**（须剩余语义差分 + §5 外部验收通过）。

---

## 7. 复现命令（仓库根目录，macOS）

```sh
# 默认测试（无需 reference/）
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace

# 实书 ??? 对比（本文 §2.3 证据）
cargo build --release -p novel-genius-core --bin ng-book
./target/release/ng-book reference/样本.txt target/audit-plain --format epub --export-chapter-list target/plain-list.tsv
./target/release/ng-book reference/样本.txt target/audit-auto  --format epub --auto --export-chapter-list target/auto-list.tsv
grep -c '???' target/plain-list.tsv   # 期望 ~1574
grep -c '???' target/auto-list.tsv    # 期望 ~11

# 性能 / EPUBCheck / Calibre（门控 ignored，提供实物与工具后）
NOVEL_GENIUS_REFERENCE_TXT="$PWD/reference/样本.txt" cargo test --release --test perf -- --ignored --nocapture
bash scripts/epubcheck.sh
NOVEL_GENIUS_REFERENCE_TXT=… NOVEL_GENIUS_EBOOK_CONVERT=… cargo test --release --test book_export -- --include-ignored
```

> 实物（reference/ 实书/旧软件/词典）仅本机读取，不入库；测试样本全为自造脏文本。缺件不能计为通过。
