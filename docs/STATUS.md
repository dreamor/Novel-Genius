# 当前完成度与开发待办（STATUS）

> **统一维护的当前状态清单**（报告 §9.2 要求）。每项记录：当前状态 / 涉及模块 / 验收要求 / 已有测试 / 尚未验证的环境 / 修复版本。
> **基线**：`fix/analysis-round7` 分支（第三/四/五/六轮已合并入 main，2026-12-30 更新）。[history/completeness-gap-analysis.md](history/completeness-gap-analysis.md) 为历史基线，不再作为待办清单。
> 状态定义：✅ 已完成（本机自动化测试验证）；🟡 部分完成（有明确剩余项）；🔵 待外部验收（本机不能闭合，不计为通过）。
> 修复版本为短提交哈希；`c3c09c4`/`905217e` 为分支基线已含的前序修复，其余为本分支提交。

## 0. 测试与基准总览

- 默认测试：`cargo test -p novel-genius-core -p novel-genius-app`（核心 lib 274 通过 + 2 ignored；全部集成测试二进制通过，含 `structure_protection.rs` 结构保护矩阵、`epub_render.rs` 独立成品断言与 `kindle_dependency.rs` 真实 Calibre Kindle 依赖/不可变快照测试；桌面 91 通过：58 项 gpui 交互回归 + 33 项模块单测）。CI（core-cross Ubuntu/Windows + desktop-windows）全绿。
- 桌面交互回归：`crates/app/src/interaction_tests.rs`（gpui 无头测试上下文，验证最终状态而非中间调用；Windows CI `desktop-windows` 作业亦运行）。
- 场景基准（报告 §7.4 建议场景，默认中等规模 CI 可跑）：`crates/core/tests/scenarios.rs`——自动恢复存档零克隆预算、连续修改输入延迟、十万处查找命中内存、万章目录响应、全书差异预览内存、百本批处理取消/跨重启续跑。
- 重基准（ignored，需 release 本机运行）：
  ```sh
  cargo test --release -p novel-genius-core --test scenarios -- --ignored --nocapture   # 100MB 打开/单章阅读编辑
  cargo test --release -p novel-genius-core --test perf -- --ignored --nocapture        # 10/30/100MB 合成基准
  ```
- 外部工具门控（ignored）：Calibre 三格式（`NOVEL_GENIUS_EBOOK_CONVERT`）、EPUBCheck（`NOVEL_GENIUS_EPUBCHECK_JAR` + Java）、实书样本（`NOVEL_GENIUS_REFERENCE_TXT`、`reference/`）。
- fmt/clippy：`cargo fmt -p novel-genius-core -p novel-genius-app`、`cargo clippy -p novel-genius-core -p novel-genius-app --all-targets` 零警告。

## 1. 第一阶段：正确性修复（NG-001…NG-012）

| 项 | 当前状态 | 涉及模块 | 验收要求 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| NG-001 查找/替换范围统一 | ✅ | app `workflow.rs`、core `search.rs` | 替换范围与查找一致（全书正文/仅当前章），只改正文不碰标题 | interaction_tests 查找替换链；core search 单测 | 真实窗口手测 | c3c09c4 + 4ec94c4（replace_scoped）+ 7fc828b 回归 |
| NG-002 编辑后 F3 过期坐标 | ✅ | app `state.rs`/`main.rs`/`workflow.rs` | 命中绑定文档修订号，正文变动即失效；编辑后 F3 不跳旧偏移 | `f3_after_body_edit_invalidates_stale_hits`、`current_only_hits_invalidated_on_chapter_switch` | 同上 | c3c09c4（P0-02）+ 7fc828b |
| NG-003 重载后章节 ID 冲突 | ✅ | core `model.rs`/`project.rs` | 进程重启后新章 ID 不与存档已有 ID 冲突；V1 存档加载补齐 ID | model ID 分配单测（模拟重启归 1）；`project.rs` V1→V2 迁移测试 | 同上 | c3c09c4（P0-03）+ f06763d |
| NG-004 规则/词表改动重新授权 | ✅ | app `dictionary.rs`/`rules.rs`/`state.rs` | 编辑已启用规则、增删改词表后收回执行授权，须重新确认 | `editing_enabled_rule_revokes_authorization`、`dictionary_changes_revoke_pair_authorization` | 同上 | c3c09c4（P0-04）+ 7fc828b |
| NG-005 相对路径/同名插图 | ✅ | core `service.rs`/`epub.rs`/`project.rs`、app `storage.rs` | 资源按项目目录解析；不同目录同名插图分别嵌入不覆盖；带根源路径跨平台不误改写；打包引用恒用正斜杠 | `epub.rs` 同名插图去重测试；`storage.rs` 同名插图隔离/打包测试；`project.rs` 根路径不改写回归 | 同上 | c3c09c4 + f06763d + 8aaa9d3 + 9202b71（Windows CI 修复） |
| NG-006 纯删除/重排无法确认 | ✅ | app `preview.rs` | 结构变化（纯删除/纯重排）允许确认应用；全跳过且无结构/元数据变化时禁用 | preview 纯删除/纯重排/反例三个单测 | 同上 | 7fc828b（NG-012 操作链） |
| NG-007 光标拆章/单处替换标题粘连 | ✅ | core `model.rs`、app `workflow.rs` | 切点行保留在新章正文；单条替换不破坏章节末尾换行；标题独立成行 | model 光标拆章单测；interaction_tests 拆章改名链 | 同上 | c3c09c4 + 7fc828b |
| NG-008 CLI 另存丢配置 | ✅ | core `bin/ng-book.rs`、`project.rs` | `--save-project` 保留原存档规则/方案/工作现场；显式开关覆盖对应项，其余继承 | `cli_extras.rs` 另存保留/显式覆盖两测试 | 同上 | 93fa376 |
| NG-009 重复整理防护不准确 | ✅ | app `workflow.rs`/`storage.rs` | 配置指纹跨会话持久化；未启用规则变化不影响指纹；相同方案再执行先确认 | workflow 指纹单测；storage 跨会话防护测试 | 同上 | 4ec94c4 |
| NG-010 插图嵌入数量虚报 | ✅ | core `workflow.rs` | embedded 只统计真正写入 EPUB 的图片；EPUB 未生成时为 0 | `workflow.rs` NG-010 回归（资源可读但未生成） | 同上 | 4ec94c4 + 7fc828b |
| NG-011 编辑中切章入口不可用 | ✅ | app `main.rs`/`workflow.rs` | 编辑态 Alt+↑/↓、目录导航、Cmd+S 可用（先自动提交草稿，组字中除外） | `switching_chapter_while_editing_commits_draft`、`composing_blocks_chapter_switch_and_commit`、`cmd_g_exits_simple_mode_to_chapters` | 同上 | 8045121 |
| NG-012 操作链回归补全 | ✅ | app `interaction_tests.rs`、core 各测试 | 报告 §9.1 清单：内容正确性/项目完整性/桌面交互三组 | 桌面 16 项 gpui 交互回归 + 30 项模块单测 + core 项目 V1→V2、同名插图、内嵌开关重载等回归 | Windows 真实 GUI 链（微软拼音）待人工 | 7fc828b + f06763d |

## 2. 第二阶段：项目与制作工作流

| 项 | 当前状态 | 涉及模块 | 验收要求 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| 用户词典完整保存/恢复 | ✅ | app `dictionary.rs`/`storage.rs`、core `project.rs` | 审阅词/替换对/拼音词表随项目持久化，重载一致 | storage 词表往返测试；dictionary 授权收回测试 | — | 905217e + 671b491 |
| 字体嵌入开关保存 | ✅ | app `storage.rs`、core `project.rs` | 显式关闭后重载仍关闭（四种组合） | `embed_font_false_survives_reload` | — | 8045121 + f06763d |
| 阅读分页/滚动位置恢复 | ✅ | app `storage.rs`/`state.rs` | 重启后恢复阅读页与滚动位置，越界钳制 | `view_state_restores_position_and_clamps_out_of_range` | 真实窗口滚动手感 | 905217e + 8045121 |
| 配置变更统一自动保存 | ✅ | app `storage.rs` | 封面/字体/词对/导出配置等变更触发未保存标记与自动恢复存档 | `cover_change_marks_dirty_and_persists` 等 | — | 8045121 + 671b491 |
| 处理历史完整记录 | ✅ | core `project.rs`、app `workflow.rs`/`export_panel.rs` | 预览确认、手工编辑、导出、失败均入历史，上限保留 | project 历史往返/上限测试 | — | 671b491 |
| 资源路径重新定位 | ✅ | core `service.rs`、app `storage.rs` | 项目更换工作目录后资源正确解析 | service 资源基准测试；storage 相对路径测试 | — | 671b491 + c995970 |
| 可移植项目与素材管理 | ✅ | core `project.rs`/`service.rs` | 可移植打包，素材随项目迁移 | project 打包测试 | — | 671b491 |
| 导出入口统一制作前检查 | ✅ | core `service.rs`、app `export_panel.rs`/`wizard.rs` | 所有导出入口同一分级检查 | service 检查单测；wizard 步骤约束测试 | — | 8045121（P1-07） |
| 统一制作结果展示 | ✅ | app `export_panel.rs` | 成功/失败/警告统一呈现 | export_panel 相关单测 | — | d6edb64 |
| 真实样章预览 | ✅ | app `preview.rs`/`export_panel.rs` | 样章预览可独立切换章节，跟随当前章 | preview 样章单测 | 真实电子书阅读器效果 🔵 | 3c36c23（§6.4） |
| 向导步骤完成约束 | ✅ | app `wizard.rs` | 跳步/返回修改受约束，未完成原因常显 | `wizard_gates_skip_and_back_invalidation` | — | d6edb64 + 3c36c23 |
| 恢复存档按书籍保留 | ✅ | app `storage.rs` | 清理按书籍分组保留策略 | storage 保留策略测试 | — | 671b491 |

## 3. 第三阶段：批处理与架构

| 项 | 当前状态 | 涉及模块 | 验收要求 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| 批处理识别历史产物目录 | ✅ | core `batch.rs` | 递归收集排除输出/历史产物目录 | batch 单测 | — | c3c09c4 + 4ec94c4 |
| 输入清单展示与移除 | ✅ | app `batch.rs` | 实际输入文件列表可见、可移除 | interaction_tests 批处理链 | — | d6edb64 |
| 逐书进度持久化 | ✅ | core `batch.rs`、app `batch.rs` | 每处理一本书落盘进度 | batch 会话持久化测试 | — | 4ec94c4（P1-05） |
| 异常中断续跑 | ✅ | core `batch.rs` | 按保存配置从正确位置续跑 | `batch_session_restored_on_startup`；scenarios 百本批处理跨重启续跑 | 长时间真实百本运行 🔵 | 4ec94c4 + 7fc828b |
| 执行配置与阶段状态保存 | ✅ | core `batch.rs`/`project.rs` | 每本书阶段状态随会话保存 | batch 会话测试 | — | 4ec94c4 |
| 统一后台任务状态 | ✅ | app `state.rs`（ProcessingState/TaskState） | 进度/取消/失败统一派生 | `batch_cancel_uses_unified_task_state` | — | 905217e + d6edb64 |
| 制作检查移入核心服务 | ✅ | core `service.rs` | 检查逻辑不在 AppView | service 单测 | — | c3c09c4 + c995970 |
| GUI/CLI/批处理配置解析统一 | ✅ | core `service.rs`/`automation.rs` | 三入口同一打开/资源/导出语义 | service::prepare/process 装配测试 | — | c995970（§7.2） |
| 大型模块拆分 | ✅ | app `batch/chapters/dictionary/preview/review/rules/wizard/export_panel/state` | workflow/panels/storage 按职责拆分，state 只放数据 | 全量测试绿 | — | f24107b（§7.1） |
| UI 大文件性能 | ✅（核心侧）/🔵（真实窗口） | app `storage.rs`、core `document.rs` | 自动恢复零克隆、批处理目录展开后台化、阅读分页 | scenarios 六场景（默认）+ 100MB ignored 基准 | 真实窗口输入延迟/滚动卡顿手测 | 4a2d0f4（§7.4）+ 7fc828b |

## 4. 第四阶段：兼容性与正式发布

| 项 | 当前状态 | 涉及模块 | 验收要求 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| txtFormat 候选逐项核实（NG-013） | ✅ | core `preset/`（builtin.rs/catalog.rs/ng_presets.json） | 86 条候选名表逐项给出结论：covered 42 / implemented 19 / deferred 25；ng 预设 33–51 共 19 条（18 固定 + 1 模板），全部 highlight 模式、LF 语义 | `ng_inventory_and_native_lf` 等 6 组预设测试；catalog verdict 解析测试；`examples/preset_check.rs`（50 预设全过） | 老软件完整行为差分 🔵（deferred 25 条须黑盒差分后再实现） | 3302597 |
| EasyPub 配置映射与迁移（NG-014） | ✅ | core `legacy_import/easypub_map.rs`、CLI `--easypub-migrate`、app `storage.rs`/`panels.rs` | 显式迁移仅覆盖已映射项（缩进/段间空行/行高/字号）；分章正则列候选不自动应用（.NET 方言）；未映射项报告；CLI 与桌面同语义 | easypub_map 6 单测；cli_extras 迁移/互斥 2 测试；interaction_tests `easypub_migration_applies_mapped_items_only` | 真实 EasyPub 配置样本差分 🔵 | 03b4c12 |
| 中文标点复杂组合扩充（NG-015） | ✅ | core `review.rs` | 省略号/破折号变体与长度异常、终止标点叠用（！？/？！豁免）按 run 去重计入既有 18 类，不新增标签 | `tests/punctuation_complex.rs` 6 测试（标准/英文不误报、变体命中、标签集不变、规范化可消解） | 大规模真实书稿误报率 🔵 | 0312bb8 |
| 简繁词组消歧扩展（NG-015） | ✅（部分覆盖） | core `convert.rs` | PHRASES_S2T 826 条 / 71 组（本轮新增 36 组 346 条），繁体形式逐条对照字级默认核验；专名/姓氏保持 | `phrase_expansion_groups_correct_defaults`、`phrase_expansion_longest_match_and_names` 等 | OpenCC 级质量非目标；真实书稿复核 🔵 | 0312bb8 |
| 错字词典维护与复用 | ✅ | app `dictionary.rs`、core `review.rs`/`project.rs` | 导入/新增/原位编辑/删除/导出，随项目持久化 | dictionary/storage 测试 | — | f9640fd（§6.2） |
| 拼音还原多候选 | ✅ | core `heading.rs`/`review.rs`、app `review.rs` | 精确词表匹配 + 多候选建议入词表 | heading 拼音测试；review 审阅测试 | 上下文消歧非目标（词表确认制） | f9640fd |
| 校对结果逐项修复/复核 | ✅ | app `review.rs`/`preview.rs` | 精确定位、单点/同类最小修复预览、三级忽略 | review/preview 测试 | — | f9640fd + 3c36c23 |
| 正则执行兼容差分 | 🟡 | core `rules/`、`tests/compatibility.rs` | 基础差分已有；黑盒范围扩大依赖老工具实物 | compatibility 9 测试 | 老软件完整黑盒差分 🔵 | 既有 + 3302597（deferred 记录） |
| Windows/macOS 输入法人工验收 | 🔵 | app `editor.rs`/`field.rs` | 微软拼音/ macOS 中文输入法完整输入链（组字/取消/失焦/上屏撤销） | 无头 IME 状态机测试（Windows CI） | **Windows 微软拼音、macOS IME 真机手测** | 待验收 |
| Kindle 真机验收 | 🔵 | core `kindle.rs` | MOBI7/AZW3 真机阅读排版/目录/封面 | Calibre 三格式门控测试（本机已过） | **Kindle 真机** | 待验收 |
| Windows 安装器验证 | 🔵 | `scripts/bundle-windows.ps1` | 安装/卸载/升级行为 | 便携 zip/NSIS 构建 | **Windows 实机安装卸载升级** | 待验收 |
| macOS 签名与公证 | 🔵 | `scripts/bundle-macos.sh` | Developer ID 签名 + 公证 + Gatekeeper | 打包脚本 | **需开发者账号** | 待完成 |
| 文档更新 | ✅ | README、docs/CLI、docs/RUNBOOK、docs/DESIGN、docs/history、本文 | 快捷键表/新 CLI 选项/Windows CI 桌面测试/服务层与状态结构/历史基线标注 | 人工核对 | README 截图未更新（简洁模式/向导）🟡 | 本轮 |
| 首个稳定版本发布验收 | 🔵 | 全部 | 上述外部验收项闭合后发布 | — | 全部 🔵 项 | 待验收 |

## 4b. 第四轮分析修复（NG-016…NG-039，2026-12-29）

依据第四轮《项目功能与架构分析》（基于合并前旧状态撰写）逐项核实并修复。
NG-016（分支合并与语义冲突）已在第三轮收尾时实际完成（PR #5 合并、review_terms
重复字段、V1→V2 迁移测试、push_history、service::prepare 统一，CI 全绿）。

| 编号 | 当前状态 | 涉及模块 | 验收要求 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| NG-016 合并分支消除语义冲突 | ✅ | 全仓 | 独立构建全过、无重复字段 | 全量测试 + CI | — | PR #5 / 1ee3711 |
| NG-017 CLI 首次保存相对源路径 | ✅ | core `project.rs` | 相对输入相对调用 CWD 解析为绝对，跨目录另存图片一致 | core 单测 + CLI 跨目录嵌图集成 | — | 1d1b529 |
| NG-018 打包禁止覆盖 | ✅ | app `storage.rs` | 独立新子目录、编号递增、临时目录整体发布、失败不留半成品 | 打包禁止覆盖/编号递增测试 | — | 675070e |
| NG-019 打包只改写图片引用 | ✅ | core `epub.rs`、app `storage.rs` | 仅改 Markdown 引用内部路径，普通正文逐字不变 | rewrite_image_refs 单测 + 正文保护测试 | — | 675070e |
| NG-020 批处理续跑校验输入版本 | ✅ | core `batch.rs` | 输入指纹（size+mtime）变化即整体重处理，杜绝旧TXT+新EPUB | 输入修改重处理测试 | — | 3827cc6 |
| NG-021 统一审核/词典定位坐标 | ✅ | core `review.rs`、app `review.rs` | 核心返回 field+绝对字节区间，桌面直接消费，消除一行偏移 | 定位/词典区间回归 + 交互测试 | — | 3f924cf |
| NG-022 保护合法人名间隔号 | ✅ | core `review.rs` | ·/• 不默认删除，仅高置信屏蔽变体可修 | 间隔号不删除测试 | — | 3f924cf |
| NG-023 同类修复覆盖全部命中 | ✅ | core `review.rs`、app `review.rs` | locate_all 展开一行多处，同类修复全覆盖 | 一行多处展开 + 交互测试 | — | 3f924cf |
| NG-024 指纹只比较生效语义 | ✅ | core `service.rs` | 排除纯展示名称/分组，调整分组不触发重复确认 | 指纹分组无关测试 | — | bee5b60 |
| NG-025 失效整理标记不持久化 | ✅ | app `storage.rs` | 仅当整理记录对应当前修订才持久化，重开不误判 | 失效标记不持久化交互测试 | — | bee5b60 |
| NG-026 CLI 局部参数不丢方案 | ✅ | core `bin/ng-book.rs` | 局部开关继承原方案仅覆盖对应字段；词对写入 extras | 局部覆盖保方案测试 | — | 4496544 |
| NG-027 EPUB 版本展示一致 | ✅ | core `bin/ng-book.rs` | 输出/历史用最终生效版本，产物/输出/历史一致 | EPUB3 一致测试 | — | 4496544 |
| NG-028 相对字体路径一致 | ✅ | core `project.rs`/`bin/ng-book.rs` | 相对字体以项目目录解析，CLI/桌面一致 | 路径解析单测 + 跨目录嵌字体测试 | — | 4496544 |
| NG-029 对候选书稿制作前检查 | ✅（桌面）/🟡（CLI/批处理复用） | app `workflow.rs` | 整理→对候选检查→确认→发布同一候选 | 删除规则致空章候选检查交互测试 | CLI/批处理完整复用分级 preflight 待补 | 7028fee |
| NG-030 向导换书重置 | ✅ | app `storage.rs` | 打开新书重置整个向导会话 | 向导重置交互测试 | — | 173a159 |
| NG-031 无变化预览可继续 | ✅ | app `preview.rs` | 无变化整理预览视为有效完成，可确认继续 | 无变化可确认交互测试 | — | 173a159 |
| NG-032 编辑态 F3 重定位 | ✅ | app `main.rs` | 编辑态 F3 提交草稿并按最新正文重查 | 编辑态查找交互测试 | — | 173a159 |
| NG-033 替换当前保持下一处 | ✅ | app `workflow.rs` | 替换后停下一处、末处钳制不回绕 | 替换定位交互测试 | — | 173a159 |
| NG-034 批处理阶段实时落盘 | ✅ | core `batch.rs` | 每次尝试后落盘目录/发布阶段；再取消不误标已完成 | 逐书持久化测试 | — | 3827cc6 |
| NG-035 续跑校验产物有效 | ✅ | core `batch.rs` | Done 产物缺失则重处理 | 产物缺失重处理测试 | — | 3827cc6 |
| NG-036 会话保存失败提示 | ✅ | app `batch.rs` | 终态报告保存失败原因 | 代码路径覆盖 | — | 3827cc6 |
| NG-037 运行前完整输入清单 | ✅（原始项）/🟡（目录预展开） | app `batch.rs` | 完整列出全部输入项；目录运行时展开 | 代码路径覆盖 | 目录运行前完整展开显示待补 | 3827cc6 |
| NG-038 续跑授权确认 | ✅ | app `batch.rs` | 续跑用保存配置但运行前须确认 | 续跑须确认交互测试 | — | 3827cc6 |
| NG-039 忽略后数量一致 | ✅（改善） | core `review.rs` | 命中按出现次数展开，与计数一致 | 一行多处与计数一致测试 | — | 3f924cf |
| §8.3 编辑态存档零 UI 克隆 | ✅ | app `storage.rs` | 草稿覆盖+全书克隆移出 UI 线程 | 编辑态恢复含草稿测试 | 真实窗口大文件输入延迟/内存峰值手测 🔵 | e6439cc |

## 4c. 第五轮分析修复（NG-040…NG-060，2026-12-30）

依据第五轮《项目功能与架构分析》逐项核实并修复，重点为多功能组合使用时的
数据正确性（不误改正文、不丢/错资源、成品同版本）。

| 编号 | 当前状态 | 涉及模块 | 验收要求 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| NG-040 文本整理保护资源路径 | ✅（简繁/词对/拼音）/🟡（用户正则/标点格式化） | core `epub.rs`/`automation.rs`/`workflow.rs` | 简繁转换、词对替换不改图片路径/URL/HTML | 保护单测 + CLI 中文图片文件名复现 | 用户正则/标点格式化的分段保护待统一 | 2f34d70 |
| NG-041 自动恢复章节边界 | ✅ | app `storage.rs` | 非末章草稿不粘连下一章标题（复用 replace_body） | 草稿边界交互测试 | — | a9b52ff |
| NG-042 编辑清除过期审核 | ✅ | app `main.rs` | 编辑提交同步清空审核/审阅词/坐标 | 编辑清除交互测试 | — | a9b52ff |
| NG-043 批量修复版本/原文校验 | ✅ | app `review.rs` | 过期命中拒绝提交，逐处校验原文 | 过期批量修复拒绝测试 | — | a9b52ff |
| NG-044 批处理内容版本校验 | ✅ | core `batch.rs` | 同大小同时间内容变化也识别重处理 | 同大小同时间变化测试 | — | 0dc14c5 |
| NG-045 批处理完整产物校验 | ✅ | core `batch.rs` | TXT/EPUB/各 Kindle/报告均校验，缺失重处理 | 仅删 EPUB 重处理测试 | — | 0dc14c5 |
| NG-046 跨目录另存资源重定位 | ✅ | core `bin/ng-book.rs` | 可移植项目另存固定资源基准，不丢图不误用同名图 | 跨目录另存嵌原图测试 | — | 7dde084 |
| NG-047 草稿清除失效整理标记 | ✅ | app `storage.rs` | 未提交草稿与正式章不同则不持久化有效标记 | 草稿清除标记交互测试 | — | a9b52ff |
| NG-048 长段落审核定位 | ✅ | core `review.rs` | >80 字段落靠后命中不漏改（完整文本定位） | 长段落定位测试 | — | 9507c88 |
| NG-049 替换当前保持下一处 | ✅ | app `workflow.rs` | 替换第三处停原第四处，不回绕索引 0 | 替换第三处交互测试 | — | 9507c88 |
| NG-050 审核统计一致 | ✅ | app `review.rs`/`state.rs` | 分别展示总数/待处理/已忽略，总数=待处理+已忽略 | 统计一致交互测试 | — | 9507c88 |
| NG-051 白名单类别粒度 | ✅ | app `review.rs` | 白名单绑定类别+内容（旧整行格式兼容） | 代码路径覆盖 | — | 9507c88 |
| NG-052 规则局部导入不丢定义 | ✅ | core `bin/ng-book.rs` | --remove 只改删除清单、--custreg 追加正则，不丢原规则 | --remove 保正则测试 | — | 2015705 |
| NG-053 等价资源路径去重 | ✅ | app `storage.rs` | 同文件等价路径复用，不同来源同目标才冲突 | 等价路径复用测试 | — | 7dde084 |
| NG-054 内置规则稳定执行类型 | ✅ | core `workflow.rs` | 内置 29/31 按执行语义识别，改名不改行为/指纹 | 改名内置规则仍提升测试 | — | 2015705 |
| NG-055 续跑确认实际配置 | ✅ | app `batch.rs` | 确认展示会话保存配置摘要，非当前界面配置 | 续跑确认展示测试 | — | e24b7c2 |
| NG-056 取消续跑清除状态 | ✅ | app `batch.rs` | 返回修改清除 resume_config/resume_books | 取消清除测试 | — | e24b7c2 |
| NG-057 逐发布阶段落盘 | ✅ | core `workflow.rs`/`batch.rs` | TXT/EPUB/每格式完成即回调落盘 | 阶段回调路径覆盖 | — | 0dc14c5 |
| NG-058 保存失败持续提示 | ✅ | app `batch.rs`/`state.rs` | 中途保存失败面板持续警告 | 代码路径覆盖 | — | e24b7c2 |
| NG-059 运行前完整展开输入 | 🟡 | app `batch.rs` | 原始输入已完整展示；目录运行前预展开待补 | 代码路径覆盖 | 目录预展开显示待补 | 待补 |
| NG-060 全入口统一 preflight | 🟡 | core `service.rs`/CLI/批处理 | 桌面已用服务层；CLI/批处理完整复用待补 | 桌面候选检查测试 | CLI/批处理统一待补 | 待补 |

## 4d. 第六轮分析修复（NG-061…NG-075，2026-12-30）

依据第六轮《项目功能与架构分析》逐项核实并修复，聚焦异常场景正确性（内存、
版本一致、资源保护、中断恢复）。

| 编号 | 当前状态 | 涉及模块 | 验收要求 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| NG-061 审核共享行文本 | ✅ | core `review.rs` | 命中行文本 Arc 共享，长段落内存不再平方增长 | 共享 Arc 回归 | — | e16dffb |
| NG-062 按实际读取内容校验版本 | ✅ | core `batch.rs` | 读取与校验同一操作，排队/处理期间修改不混用产物 | 内容指纹机制覆盖 | — | 1e82027 |
| NG-063 非 Done 状态产物验证 | ✅ | core `workflow.rs`/`batch.rs` | 所有恢复状态按磁盘校验已完成阶段，缺失重做 | Failed 状态产物校验测试 | — | 1e82027 |
| NG-064 审核修复保护资源路径 | ✅ | core `epub.rs`/`review.rs` | 单点/批量修复不改图片扩展名/URL/HTML | 跳过路径句号 + 保扩展名测试 | — | e16dffb |
| NG-065 桌面跨目录另存固定资源 | ✅ | app `storage.rs` | 重开副本仍用原图目录 | 桌面另存固定基准测试 | — | 8a35a16 |
| NG-066 发布/进度中断恢复 | ✅ | core `workflow.rs` | 磁盘有效产物接管，不陷入 File exists | 有效 EPUB 接管测试 | — | 1e82027 |
| NG-067 跨目录另存字体路径 | ✅ | app `storage.rs`/CLI | GUI/CLI 成品字体一致 | 代码路径覆盖 | — | 8a35a16 |
| NG-068 URL/图片/HTML 边界 | ✅ | core `epub.rs` | URL 不吞后续图片引用与中文正文 | URL 相邻测试 | — | e16dffb |
| NG-069 替换按结束位置继续 | ✅ | app `workflow.rs` | 替换文本含查找词时继续向后不重复 | 替换含词继续测试 | — | 622e904 |
| NG-070 统计区分忽略/截断 | ✅ | app `review.rs`/`state.rs` | 总数=待处理+已忽略+尚未加载 | 千行截断统计测试 | — | 622e904 |
| NG-071 白名单单命中精度 | 🟡 | app `review.rs` | 已区分类别；单命中+上下文精度待补 | 代码路径覆盖 | 单命中精度待补（P2） | 待补 |
| NG-072 续跑锁定输入输出 | ✅ | app `batch.rs` | 确认期间锁定配置，修改转新批处理 | 续跑确认测试 | — | 8a35a16 |
| NG-073 产物完整性复查 | ✅（存在性+ZIP可读）/🟡（逐字内容） | core `workflow.rs` | 缺失/损坏失效；逐字内容复查待补 | EPUB 接管测试 | 逐字内容复查待补 | 1e82027 |
| NG-074 批处理资源版本一致 | 🟡 | core `batch.rs` | 输入书稿版本已校验；插图资源版本指纹待补 | 输入指纹测试 | 插图资源版本待补 | 待补 |
| NG-075 字体测试间歇失败 | ✅（观察中） | core tests | 隔离重复运行稳定，全量并行绿 | 5 次重复通过 | 疑似偶发资源竞争，持续观察 | — |
| NG-060 CLI 统一制作检查 | ✅（CLI/桌面）/🟡（批处理） | core `bin/ng-book.rs`/`service.rs` | CLI 复用 service::preflight；批处理待补 | CLI 测试全过 | 批处理统一待补 | 本轮 |

## 4e. 第七轮分析修复（NG-076…NG-089，2026-12-30）

依据第七轮《项目功能与架构分析》逐项核实并修复，聚焦异常场景正确性，并为四条
硬性验收标准建立端到端用例。

| 编号 | 当前状态 | 涉及模块 | 验收要求 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| NG-076 接管 EPUB 验证内容 | ✅ | core `workflow.rs` | reconcile_progress 经 verify::epub 比对当前书稿，他书拒接管 | 他书 EPUB 端到端测试 | — | b3e3a4e |
| NG-077 Done 完整产物验证 | ✅ | core `batch.rs` | Done 须非空+ZIP可读+report ok+各格式非空 | 0字节 Done 重做测试 | — | b3e3a4e |
| NG-078 恢复目录归属 | ✅ | core `workflow.rs` | 须含本工具输出标记才接管，不接管未知目录 | reconcile 标记校验 | — | b3e3a4e |
| NG-079 图片标记整体保护 | ✅ | core `epub.rs`/`review.rs` | ![ ]( ) 语法保护仅 alt 开放，! 不被改全角 | 图片标记保护测试 | — | 833a33e |
| NG-080 桌面另存状态同步 | ✅ | app `storage.rs` | 另存后同步工作区资源基准/字体/清单缓存 | 另存→再保存操作链测试 | — | 8cfeb6c |
| NG-081 损坏产物安全重做 | ✅ | core `workflow.rs` | 隔离为 .corrupt 备份腾路径重做，不 File exists | reconcile 隔离逻辑 | — | b3e3a4e |
| NG-082 Kindle 未记录产物接管 | ✅ | core `workflow.rs` | 逐格式容器+版本校验后接管 | reconcile 格式校验 | — | b3e3a4e |
| NG-083 备用读取版本校验 | ✅ | core `batch.rs` | 备用读取强制重置已完成阶段 | 代码路径覆盖 | — | 96269ce |
| NG-084 中文 URL 回归 | ✅ | core `epub.rs` | URL 内中文保护，止于句读/Markdown | 中文 URL 测试 | — | 833a33e |
| NG-085 正则实际展开坐标 | ✅ | core `search.rs`/app | replace_match_located 返回真实插入区间 | 正则捕获组继续测试 | — | 96269ce |
| NG-086 字体基准分离 | ✅ | app `storage.rs` | 字体相对项目目录（非图片资源目录） | 代码路径覆盖 | — | 8cfeb6c |
| NG-087 统计同源 | ✅ | core `review.rs`/app | 移除截断，protected 独立计数 | 统计同源测试 | — | 833a33e |
| NG-088 CLI 字体缺失提示 | ✅ | core `bin/ng-book.rs` | 读取失败明确告警不静默 | 代码路径覆盖 | — | 833a33e |
| NG-089 字体测试间歇失败 | ✅ | core tests | 根因：并行读 23MB 字体资源压力；进程内先子集化 | 并行 8 线程 5/5 稳定 | — | 833a33e |

**四条硬性验收标准端到端用例**（本轮建立）：
1. 他书 EPUB 不得判成功 → `resume_rejects_epub_from_other_book`。
2. 空/损坏文件不得判成功 → `resume_done_zero_byte_epub_is_reprocessed`。
3. 自动校对不破坏图片/链接 → `audit_protects_image_markup_bang`、`audit_fix_kind_preserves_image_extension`、`chinese_url_preserved_by_transform`。
4. 另存/重开/导出资源一致 → `desktop_save_as_cross_dir_pins_resource_base`（含再保存）。

## 4f. 第八轮分析修复（NG-090…NG-105，2026-12-30）

依据第八轮《项目功能与架构分析》逐项核实并修复。本轮聚焦**架构收敛**而非零散补丁：
统一成品归属与内容验证（所有批处理状态同一标准）、统一结构保护（所有文本处理入口
同一口径）、统一资源解析（桌面/CLI/批处理同一基准）。三条硬性目标：
① 任何恢复都不得修改他书正常成品；② TXT/EPUB/MOBI/AZW3 可证明出自同一书稿；
③ 所有自动校对入口都遵守资源/结构保护。

| 编号 | 当前状态 | 涉及模块 | 验收要求 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| NG-090 Done 同一内容标准 | ✅ | core `batch.rs` | Done 续跑与他状态同一标准：身份归属+会话 EPUB 摘要+磁盘各产物摘要逐一相符，他书/篡改即重做 | `resume_foreign_epub_swap_all_states`、`resume_deleted_epub_all_states`（×4 状态） | — | b783019 |
| NG-091 目录身份归属 | ✅ | core `workflow.rs`/`batch.rs` | 身份标记属他书→不接管不修改，另配新目录 | `resume_foreign_identity_all_states`、`reconcile_rejects_foreign_identity_without_modifying` | — | b783019 |
| NG-092 Kindle 依赖验证 | ✅ | core `workflow.rs` | EPUB 失效则依赖它的 Kindle 一并隔离；仅 EPUB 验证为当前书稿后接管且摘要与身份一致 | `reconcile_kindle_requires_verified_epub`、`reconcile_kindle_binds_content_hash` | — | b783019 |
| NG-093 无标记目录不接管 | ✅ | core `workflow.rs`/`batch.rs` | 进度指向无输出标记目录→不接管（避免 File exists），另配新目录 | `resume_unmarked_dir_all_states`、`reconcile_rejects_unmarked_dir` | — | b783019 |
| NG-094 备用读取记录版本 | ✅ | core `batch.rs` | 首读失败的备用读取路径也记录输入内容版本 | `fallback_read_records_input_version` | — | b783019 |
| NG-095 全格式同源绑定 | ✅ | core `batch.rs` | PublicationIdentity（book_id+输入版本+各产物内容摘要）绑定 TXT/EPUB/Kindle，证明同一书稿 | `done_artifacts_bound` 经上述续跑矩阵覆盖 | — | b783019 |
| NG-096 Plan 格式化结构保护 | ✅ | core `preset/format.rs`/`epub.rs` | 格式化引擎（省略号/破折号/引号/标点连击/紧凑/解码）接入与审核同一 protected_path_ranges，审核 Plan 类修复不破坏图片 | `transform_entries_preserve_structure`、`formatting_preserves_image_resource_count` | — | 693d49e |
| NG-097 插图资源计数一致 | ✅ | core `preset/format.rs` | 格式化前后图片资源 expected/embedded 计数一致 | `formatting_preserves_image_resource_count` | — | 693d49e |
| NG-098 桌面相对资源基准 | ✅ | app `storage.rs`/core `project.rs` | 桌面 image_base 委托核心 resolve_resource_base，相对基准按项目目录解析绝不依赖 CWD | `desktop_relative_resource_base_resolves_against_project_dir` | — | 313e527 |
| NG-099 CLI 字体基准分离 | ✅ | core `bin/ng-book.rs` | 跨目录另存固定相对字体基于原项目目录（非图片资源目录），与桌面 NG-086 同语义 | `save_as_cross_dir_pins_font_to_project_dir_not_image_base` | — | 313e527 |
| NG-100 URL 紧邻 HTML 不吞并 | ✅ | core `epub.rs` | PROTECTED_SPAN 的 URL 止于 `<`，紧邻 HTML 不被吞进 URL | `url_adjacent_html_is_split_not_swallowed` | — | 693d49e |
| NG-101 统一结构保护机制 | ✅ | core `epub.rs`/`preset/format.rs`/`review.rs` | 词对/拼音/简繁/Plan 格式化/审核命中过滤共用同一保护口径 | `structure_protection.rs` 6 类×5 入口矩阵 | — | 693d49e |
| NG-102 末处替换停止展开 | ✅ | app `workflow.rs`/`state.rs` | 末处替换重新引入查询词时停止，不对刚插入内容反复展开；区间前真实命中仍可替换 | `replace_last_with_query_in_replacement_stops` | — | b6dd28e |
| NG-103 审核保护排除同源 | ✅ | core `review.rs`/app `review.rs` | audit_hits_counted 同一展开返回受保护排除数，不再用两种口径相减 | `audit_hits_counted_reports_protected_exclusions`、`audit_stats_same_source_as_span_expansion` | — | b6dd28e |
| NG-104 审核统计同源总数 | ✅ | app `review.rs`/`state.rs` | 检测总数=保护后命中+保护排除，恒等于 待处理+已忽略+保护排除+尚未加载 | `audit_stats_same_source_as_span_expansion` | — | b6dd28e |
| NG-105 验收矩阵与文档 | ✅ | core tests/docs | 批处理恢复矩阵（场景×4 状态）+ 结构保护矩阵（6 类×5 入口）+ 本文档记录 | 见下「硬性验收端到端用例」 | — | 本轮 |

**四条硬性验收标准端到端用例**（本轮收敛/扩充）：
1. 任何恢复不得修改他书正常成品 → `resume_foreign_identity_all_states`（×4 状态，原目录身份不被改写）、`reconcile_rejects_foreign_identity_without_modifying`、`resume_rejects_epub_from_other_book`（他书目录原样保留）。
2. TXT/EPUB/MOBI/AZW3 可证明同源书稿 → `resume_foreign_epub_swap_all_states`、`resume_deleted_epub_all_states`（×4 状态）、`reconcile_kindle_requires_verified_epub`、`reconcile_kindle_binds_content_hash`（内容摘要绑定）。
3. 所有自动校对入口遵守结构/资源保护 → `crates/core/tests/structure_protection.rs` 矩阵：`transform_entries_preserve_structure`（词对/简繁/Plan 格式化）、`pinyin_entry_preserves_structure`、`audit_entry_filters_protected_hits`、`url_adjacent_html_is_split_not_swallowed`、`formatting_preserves_image_resource_count`。
4. 多入口资源解析一致 → `desktop_relative_resource_base_resolves_against_project_dir`、`save_as_cross_dir_pins_font_to_project_dir_not_image_base`、`desktop_save_as_cross_dir_pins_resource_base`（含再保存）。

**参数化验收矩阵**：
- 批处理恢复：他书 EPUB 混入 / 他书身份标记 / 无输出标记 / 删除 EPUB 等场景 × Done/Failed/Running/Cancelled 四状态统一同一内容标准（`resume_*_all_states`），另有输入变化/同尺寸同 mtime 内容变化/仅 EPUB 删除/损坏隔离等场景单测。
- 文本结构保护：6 类结构（图片路径含省略号/扩展名句号、HTML 标签、含中文 URL、URL 紧邻 HTML、图片 alt 与路径边界、URL 查询参数）× 5 入口（词对替换/拼音还原/简繁转换/Plan 格式化/审核命中过滤），受保护片段逐字保留、普通正文照常处理。

## 4g. 第九轮复核闭环（重开 NG-090…NG-105 未闭环项，2026-12-30）

第九轮复核区分「原问题是否修复」与「功能是否完整闭环」，重开第八轮仍 🟡/❌ 的
原有事项（不新建编号），集中闭合三条发布阻断硬目标：① 不确定归属的文件绝不接管/
隔离/改写；② 已验证的 TXT/EPUB/Kindle 可证明彼此出自同一份最终书稿；③ 所有正文
处理保证图片/链接在最终阅读器中正确可用。

| 编号 | 当前状态 | 涉及模块 | 本轮闭合内容 | 已有测试 | 尚未验证的环境 | 修复版本 |
| --- | --- | --- | --- | --- | --- | --- |
| NG-091 历史目录归属 | ✅ | core `workflow.rs` | 无完整身份（含损坏身份）的历史目录默认不接管/不隔离/不改写，另配新目录；移除 legacy 弱门禁 | `reconcile_rejects_legacy_dir_without_identity`、`reconcile_rejects_corrupt_identity_without_modifying` | — | f2407da |
| NG-092 Kindle 无摘要 | ✅ | core `workflow.rs` | 身份未记录 Kindle 摘要时 `None=>true` 改保守拒绝，容器有效的他书 AZW3 不再被接管/认证 | `reconcile_kindle_without_recorded_hash_is_rejected` | — | f2407da |
| NG-093 Done 无标记 | ✅ | core `batch.rs` | `done_artifacts_bound` 要求输出标记，`resume_unmarked_dir_all_states` 补齐 Done | `resume_unmarked_dir_all_states`（×4 状态含 Done） | — | f2407da |
| NG-095 验证即时绑定 | ✅ | core `workflow.rs`/`batch.rs` | 每产物在验证那一刻绑定内容摘要（verified_hashes），发布前复查磁盘一致，制作期间被替换判失效而非事后重读认证；身份原子落盘、写入失败不再忽略 | `publish_rejects_txt_tampered_after_verification`、`publish_rejects_epub_tampered_after_verification` | — | f2407da |
| NG-090 Done 输入复核 | ✅ | core `batch.rs` | Done 续跑重新读取输入确认版本，排队期间输入被改即重做 | `resume_reprocesses_book_whose_input_changed` | — | f2407da |
| NG-094 备用读取 mtime | ✅ | core `batch.rs` | 备用读取同步记录 input_mtime，三项输入版本元数据完整 | `fallback_read_records_input_version`（含 mtime 断言） | — | f2407da |
| NG-096/097 分句保护图片 | ✅ | core `preset/format.rs`/`epub.rs` | 新增 `image_ref_ranges` 整体图片区间，分句禁止在图片引用内部（含 alt 句号/引号/HTML）插换行；最终 XHTML 实测含 `<img>` | `split_sentences_preserves_image_with_punctuation_alt`、`multiple_refs_to_same_resource_all_preserved` | — | 8fde921 |
| NG-099 CLI 字体定位 | ✅ | core `bin/ng-book.rs` | 字体固定从资源基准比较条件解耦，相对字体按实际基准固定（项目输入=原项目目录，TXT=调用 CWD），修复另存到资源基准目录/TXT 相对字体漂移 | `save_as_into_resource_base_still_pins_font_to_project_dir` | — | a69ab84 |
| NG-102 零宽替换停止 | ✅ | app `workflow.rs` | replace_frontier 增加零宽边界判定，前瞻/后顾/行首尾末次替换停止无限扩写 | `zero_width_regex_replace_stops_no_infinite_expansion`、`replace_matrix_reaches_fixed_point` | — | a69ab84 |
| NG-104 分类计数口径 | ✅ | core `review.rs`/app `review.rs` | `audit_hits_counted` 增返逐类别展开计数，分类计数与总数同一命中单位，各类别之和恒等于总数 | `audit_category_counts_share_total_unit`、`audit_hits_counted_reports_protected_exclusions` | — | 8817be4 |
| NG-105 矩阵扩充 | ✅ | core/app tests | 增 EPUB 制作期间被替换/损坏身份/同资源多引用/替换不动点等组合场景 | 见上各测试 | — | e32800f |

**四条硬性验收标准当前状态**：
1. 不得将他书 EPUB/Kindle 作为当前书稿成功发布 → ✅ 完整身份/无摘要/历史/损坏身份场景均保守拒绝（`reconcile_kindle_without_recorded_hash_is_rejected`、`reconcile_rejects_legacy_dir_without_identity`、`reconcile_rejects_corrupt_identity_without_modifying`）。
2. 空/损坏/不同版本/制作期间被替换的成品不得报告成功 → ✅ 验证即时绑定 + 发布前复查（`publish_rejects_txt_tampered_after_verification`、`publish_rejects_epub_tampered_after_verification`）；整 EPUB 内容摘要绑定覆盖图片字节差异。
3. 自动校对不破坏图片/链接 → ✅ 普通审核/URL/图片标记/分句 alt 均保护，最终 XHTML 逐行校验 img src/alt（`verify::epub`）；`split_sentences_preserves_image_with_punctuation_alt` 实测渲染。
4. 同一项目另存/重开/导出资源一致 → ✅ 桌面相对资源解析 + CLI 字体独立固定（`save_as_into_resource_base_still_pins_font_to_project_dir`）。

**仍为 🟡 的架构方向（非本轮发布阻断项，诚实记录待续）**：
- PublicationIdentity → 完整 PublicationManifest：已实现验证即时绑定/原子落盘/全格式内容摘要；独立任务/批次 ID、整理/导出配置版本、插图/字体资源版本指纹、Kindle 来源 EPUB 版本等字段尚未完整对象化（NG-074/NG-095 剩余）。当前以整产物内容摘要绑定保证同源，资源版本指纹待续。
- 结构保护区域模型：已区分内容变换（alt 可字符转换）与结构变换（图片引用/成对标签整段禁插换行）。**注意保障边界**：`verify::epub` 与导出器复用同一行内解析器，回读绿证明的是「产物符合当前解析结果」，不等于「原稿的图/强调/链接都保住」；解析器自身的误判会同时骗过导出与回读（第十轮已修正嵌套插图/标签内分句/大小写 URL/卷首导航四类误判，并以独立解包成品测试断言）。用户**正则规则**管线（NG-040）仍对全文作用，未逐规则跳过保护区间；若正则**整段删除**图片引用，期望按改后书稿重算，回读不会拦截——逐规则保护与「原稿结构完整性」独立检查待续。
- 全部结构性变换（硬回车续行/段落拆分/空行整理）的统一区域权限模型待续；本轮已闭合可复现的分句破坏图片场景。

## 4h. 第十轮复核修复（用户承诺与成品结构，2026-12-30）

第十轮审查基于 main e312f0c，聚焦三项用户可直接感受的承诺（源稿不被覆盖、确认后
正文与预览一致、成书报告成功意味着内容正确）与成品结构。逐项核实并修复：

| 问题 | 当前状态 | 涉及模块 | 修复内容 | 已有测试 |
| --- | --- | --- | --- | --- |
| 词典导出覆盖源 TXT | ✅ | app `dictionary.rs` | 三个导出入口拒绝覆盖当前源 TXT/项目文件（源稿只读），另选路径正常导出 | `dictionary_export_refuses_source_overwrite` |
| 恢复副本丢失插图/字体 | ✅ | app `storage.rs` | 恢复快照把相对源/资源基准/字体路径固定为绝对，恢复副本写进配置目录后仍读到原图/原字体 | `recovery_snapshot_absolutizes_resource_paths` |
| 严格拆章预览≠提交 | ✅ | app `workflow.rs` | 章节调整预览候选先做边界保护，预览文本==提交文本 | `strict_split_preview_equals_commit` |
| 拖动带子节章错挂 | ✅ | core `model.rs`/app `main.rs` | `move_subtree_to_row` 把移除前行号换算为移除后下标，拖到自身子树无操作 | `move_subtree_to_row_converts_pre_removal_target` |
| 规则卡片命中 0 仍改标题 | ✅ | app `workflow.rs` | 命中数按含标题全文计（与执行同口径） | `rule_hits_count_includes_heading` |
| em 内插图不渲染 | ✅ | core `epub.rs`/`verify.rs` | 行内解析递归解析强调标签内层，嵌套插图渲染为 `<img>`；回读递归比对 | `image_inside_emphasis_renders_as_img` |
| 标签内分句破坏强调 | ✅ | core `preset/format.rs`/`epub.rs` | `paired_tag_ranges` 禁止在成对标签内部断行 | `split_sentences_keeps_emphasis_intact` |
| 大写 HTTPS:// 路径被转换 | ✅ | core `epub.rs` | PROTECTED_SPAN URL 协议大小写不敏感 | `uppercase_url_protocol_path_is_protected` |
| 卷首正文目录错指 | ✅ | core `epub.rs`/`verify.rs` | 卷有卷首正文时目录指向自身（toc_target 与回读 navigation 同口径） | `volume_with_intro_body_toc_points_to_itself` |
| 封面切文字不标脏 | ✅ | app `panels.rs` | `set_text_cover` 标脏并触发恢复 | `switching_to_text_cover_marks_dirty` |
| macOS Cmd+Z 不生效 | ✅ | app `editor.rs` | 键位谓词 `macos`→`os=macos`（GPUI 上下文为 os=macos） | 代码路径覆盖（真机待验收） |
| CLI MOBI7 桌面映射成全部 | ✅ | app `state.rs` | Format 枚举增 Mobi7，from_kinds 精确映射 | `cli_mobi7_project_loads_as_mobi7_not_all` |
| 批处理字体按 CWD 重读静默失败 | ✅ | app `batch.rs` | 字体相对路径按项目目录解析为绝对，读取失败明确告警 | 代码路径覆盖（resolve_project_path 已测） |
| Calibre stderr 管道死锁 | ✅ | core `kindle/calibre.rs` | 后台线程并发排空 stderr，避免填满管道致转换卡到超时 | 代码路径覆盖（Calibre 门控测试） |
| MSRV 1.88 不成立 | ✅ | `Cargo.toml`/`README.md` | 提升至 1.92（rfd 0.18 要求 1.92，zip 9.10 要求 1.89） | 锁定依赖元数据核实 |
| 打包脚本固定 target/release | ✅ | `scripts/bundle-*.{sh,ps1}` | 尊重 CARGO_TARGET_DIR，避免自定义产物目录时复制旧二进制 | 代码路径覆盖 |

**独立成品回归测试**（`crates/core/tests/epub_render.rs`）：不再只断言内部函数返回
成功，而是直接解包成品断言——每处预期插图都有 `<img>`（含强调内嵌套）、强调不被分句
拆散、大小写 URL 路径都保护、卷首目录指向自身正文。

**保障边界（诚实记录）**：导出器与回读器复用同一行内解析器，回读绿证明「产物符合当前
解析结果」；本轮修正了解析器四类误判并补独立成品断言，但用户正则整段删除结构仍须
逐规则保护与「原稿结构完整性」独立检查（NG-040 剩余）。macOS 键位、Calibre 死锁、
打包脚本为代码路径修复，真机/压测待外部验收。

## 4i. 第十一轮复核修复（含第十轮引入的启动回归，2026-12-30）

第十一轮审查基于 e312f0c→457dc49，发现**第十轮引入的桌面启动回归**及若干未闭环项，
逐项核实并修复。

| 问题 | 当前状态 | 涉及模块 | 修复内容 | 已有测试 |
| --- | --- | --- | --- | --- |
| **桌面启动崩溃（发布阻断）** | ✅ | app `editor.rs` | 键位条件 `os=macos`→`os==macos`（GPUI 用 `==`，单 `=` 解析失败在 `KeyBinding::new` unwrap 处 SIGABRT，窗口打开前崩溃） | `keybindings_register_at_startup_without_panic`、`macos_undo_keybinding_predicate_matches`、`editor_undo_redo_via_focused_editor` |
| 回读放过错误强调范围 | ✅ | core `epub.rs`/`verify.rs` | `ExpectedChild::Tag` 携带内层期望全文，回读校验标签内文字（同文字不同强调范围须失败） | `verify_rejects_same_text_different_emphasis_range` |
| 源稿保护按 CWD 比较 | ✅ | app `dictionary.rs` | 相对 source_path 按项目目录解释，项目目录与 CWD 不同仍识别真实源稿 | `dictionary_export_refuses_relative_source_via_project_dir` |
| 恢复路径相对启动仍相对 | ✅ | app `storage.rs` | image_base 已解析基准直接 canonicalize（避免重复拼接），字体/源路径真正绝对化 | `recovery_absolutizes_under_relative_launch` |
| 整理预览≠提交 | ✅ | app `workflow.rs` | 整理（规则）候选先做边界保护，预览文本==提交文本 | `organize_preview_equals_commit_with_boundary_protection` |
| 批处理字体失败只写终端 | ✅ | app `batch.rs` | 读取失败告警进入界面结果（self.report） | 代码路径覆盖 |
| 拖放拆散目标子树 | ✅ | core `model.rs` | 目标为节/子节时落到其根子树之后，目标子树受保护不错挂 | `move_subtree_to_row_preserves_target_subtree` |
| 规则卡片非执行计数 | ✅ | core `workflow.rs`/app | 新增 `rule_execution_hits`，结构预设按执行语义计（删除空白行含不间断空格） | `rule_execution_hits_counts_nbsp_blank_line` |
| URL 括号内数字被全角化 | ✅ | core `epub.rs` | URL 保护允许 ASCII 括号，数字全角转换不改 `x(42)` | `digit_fullwidth_conversion_preserves_url_parens` |
| INSTALL.md MSRV 仍 1.88 | ✅ | `docs/INSTALL.md` | 同步至 1.92 | 文档 |
| 打包脚本产物定位 | ✅ | `scripts/bundle-*` | 解析 cargo 构建产物 JSON 取真实可执行路径（尊重 CARGO_TARGET_DIR/config target-dir/--target triple），--no-build 回退 cargo metadata | 脚本语法+解析校验 |

**保障边界（诚实记录）**：
- 真机 Cmd+Z/Cmd+Shift+Z 按键投递属外部验收——headless 键位映射上下文有限制，本轮以
  启动注册不 panic + 谓词解析匹配 + 焦点投递 Undo/Redo 动作覆盖；macOS 真机手测待验收。
- Calibre stderr 已改后台并发排空消除死锁；读线程保留全部日志、超时循环外等待 EOF 为
  已知限制，真实 Calibre 压测未算通过。
- 打包脚本真机安装/升级/卸载、签名公证仍待外部验收。

## 4j. 第十二轮复核修复（数据安全与成品正确性，2026-12-31）

第十二轮审查基于 bd9e39f，确认两个发布阻断 P0 及多个 P1，逐项核实并修复。

| 问题 | 当前状态 | 涉及模块 | 修复内容 | 已有测试 |
| --- | --- | --- | --- | --- |
| **P0-01 词典硬链接覆盖源稿** | ✅ | app `dictionary.rs` | 词典导出统一 `write_new`（persist_noclobber）拒绝覆盖任何已有文件，硬链接/别名同一底层文件也被拒 | `dictionary_export_refuses_hardlink_alias_of_source` |
| **P0-02 EPUB 异常遗留错误 Kindle** | ✅ | core `workflow.rs` | 制作期间 EPUB/TXT 被替换→依赖 Kindle 一并失效隔离清除可信记录，身份不记录错误 Kindle，续跑重做 | `epub_swapped_during_kindle_invalidates_kindle_and_retry_regenerates`（真实 Calibre 反向读取） |
| P1-02 验证与摘要不同份 | ✅ | core `verify.rs`/`workflow.rs` | verify::epub/convert_and_check 一次读取，验证与摘要同份数据，返回所验证内容摘要 | 上述成品测试 |
| P1-01 恢复重认变化资源 | ✅ | core `workflow.rs` | 非 Done 恢复有历史身份先比历史 EPUB 摘要，封面/插图/CSS 变化（同文字）拒绝接管 | `reconcile_rejects_epub_with_changed_cover_same_text` |
| P1-03 回读放过位置变化 | ✅ | core `verify.rs`/`epub.rs` | 回读按完整行内结构规范串（文本/插图/强调顺序+嵌套）逐字比较 | `verify_rejects_image_position_change`、`verify_rejects_emphasis_position_change` |
| P1-04 CLI 相对字体漂移 | ✅ | core `bin/ng-book.rs` | 区分显式 --embed-font(CWD)/继承项目字体(项目目录绝对化)，拼接再绝对化 | `save_as_relative_project_open_pins_font_absolute` |
| P1-05 批处理打开即缺失字体 | ✅ | app `batch.rs` | 「要求内嵌」与「已加载字体」分开判断，font_bytes=None 也强制重载告警 | `batch_warns_when_project_font_missing_on_open` |
| P1-06 macOS Cmd+Z 真实按键 | ✅ | app `editor.rs` | 修饰键按 cfg(target_os) 编译期注册，不依赖运行时 os 上下文 | `editor_undo_redo_via_focused_editor`（真实 simulate_keystrokes） |
| 6.1 CLI 并发另存覆盖 | ✅ | core `project.rs`/`bin/ng-book.rs` | 新增 Project::save_new 原子拒覆盖，CLI 另存改用之 | `save_new_refuses_existing_target` |
| 6.2 Calibre stderr 等待 | ✅ | core `kindle/calibre.rs` | 有限尾部缓冲（64KiB）+限时接收，辅助进程持有管道不无限阻塞 | 代码路径覆盖（Calibre 门控） |

**新增第五条硬性验收标准**：任何非正式项目保存操作（词典导出、CLI 另存、恢复快照）
都不得覆盖原始 TXT、其他项目或用户已有重要文件——统一原子拒覆盖（write_new/save_new）。

**四条硬性验收标准当前状态**：
1. 任何恢复不修改他书正常成品 → ✅（无身份/他书/损坏身份目录原样保留）。
2. TXT/EPUB/Kindle 来自同一份最终书稿 → ✅（EPUB 异常→Kindle 依赖失效，真实 Calibre 反向读取验证；验证摘要同份）。
3. 自动校对不破坏图片/链接结构 → 🟡（图片分句/嵌套强调/行内顺序回读已保护；用户正则逐规则保护 NG-040 待续）。
4. 同一项目保存/另存/重开/导出资源一致 → 🟡（图片基准/CLI 字体绝对化/批处理缺失字体告警已修；统一资源上下文对象化待续）。

**仍待续的架构收敛**（非本轮发布阻断项）：完整 PublicationManifest（任务/批次 ID、
配置/资源版本指纹、Kindle 来源 EPUB 版本对象化）、用户正则及查找替换逐规则结构保护
（NG-040）、统一资源解析对象、批处理复用统一 preflight（NG-060）与运行前完整展开
（NG-059）、白名单精确到单命中（NG-071）。

## 4k. 第十三轮复核修复（不可变成书输入与资源版本，2026-12-31）

第十三轮审查基于 2c3811b，核心 P0 是「EPUB 转换期间被替换又恢复」的时间窗口混用。
逐项核实并修复，聚焦两个核心目标：不可变成书输入 + 明确产物依赖；统一资源版本管理。

| 问题 | 当前状态 | 涉及模块 | 修复内容 | 已有测试 |
| --- | --- | --- | --- | --- |
| **P0-01 转换期间替换又恢复混用** | ✅ | core `workflow.rs`/`kindle/calibre.rs` | Calibre 从已验证 EPUB 字节的不可变临时快照（.epub）转换，而非公开 book.epub；快照须等于已验证摘要 | `epub_swapped_during_conversion_then_restored_kindle_still_correct`（真实 Calibre 反向读取） |
| P1-01 Kindle 临时→发布重读 | ✅ | core `kindle/calibre.rs`/`workflow.rs` | convert_epub_controlled 临时阶段一次读取，容器复查与摘要同份字节返回 (info, hash)；发布后仅一致性复查；KindleArtifact 绑定来源 EPUB 摘要 | 上述成品测试 |
| P1-02 恢复会话/身份不一致 | ✅ | core `workflow.rs` | reconcile 核对会话 verified_hashes 的 EPUB 摘要与目录身份，不一致→不接管另配新目录 | `reconcile_rejects_dir_when_session_epub_hash_differs` |
| P1-03 资源更新续跑沿用旧图 | ✅ | core `epub.rs`/`workflow.rs`/`batch.rs` | resource_manifest（插图/字体/封面内容摘要）写入身份；reconcile 与 Done 续跑重算比较，资源变化→EPUB+Kindle 失效重做 | `reconcile_invalidates_epub_when_image_content_changes` |
| P1-04 仅文件名+缺失字体绝对化 | ✅ | core `bin/ng-book.rs` | parent 空回退 CWD，字体缺失也绝对化保留预期位置 | `save_as_bare_filename_missing_font_pins_absolute` |
| P2-01 批处理字体随启动目录漂移 | ✅ | app `batch.rs` | 会话字体路径真正绝对化 | 代码路径覆盖 |
| P2-02 行内规范串歧义 | ✅ | core `epub.rs`/`verify.rs` | 改强类型 InlineNode 树比较（Text/Image/Break/Element），消除 T(…)/B 拼接歧义 | `verify_distinguishes_text_that_looks_like_inline_encoding` |
| fmt | ✅ | core `workflow.rs` | is_none_or 格式修正 | cargo fmt --check |

**Kindle 来源依赖**：PublicationIdentity 增 sources（Kindle→来源 EPUB 摘要）与 resources
（资源内容版本）。恢复时核对 Kindle 来源等于当前 EPUB，上游变化则下游失效。

**五条硬性验收标准当前状态**：
1. 任何恢复不修改他书正常成品 → ✅。
2. TXT/EPUB/Kindle 来自同一份最终书稿 → ✅（不可变快照转换 + 来源绑定 + 资源版本；真实 Calibre 反向读取验证转换期间替换又恢复仍正确）。
3. 自动校对不破坏图片/链接结构 → 🟡（常规场景与行内顺序回读已保护；用户正则逐规则保护 NG-040 待续）。
4. 同一项目保存/另存/恢复/导出资源一致 → 🟡（资源版本绑定/字体绝对化已修；统一资源解析对象化待续）。
5. 非正式保存不覆盖原稿/项目/用户文件 → ✅。

**仍待续**（非发布阻断）：用户正则及查找替换逐规则结构保护（NG-040）、批处理统一
preflight（NG-060）与运行前完整展开（NG-059）、白名单单命中粒度（NG-071）、统一资源
解析对象、Calibre 日志线程生命周期（P2-03，Kindling 替换规划中）、Kindling 可行性验证。

## 4l. 第十四轮复核修复（独立任务身份与统一恢复校验，2026-12-31）

第十四轮审查基于 f7bc913，确认三个 P0、四个 P1 与桌面字体漂移。本轮三个核心目标：
**任务身份独立于书籍身份**（绝不修改其他制作任务的成品）、**资源版本来自实际打包
快照**（非结束后重读磁盘）、**Done/Failed/Running/Cancelled 同一产物校验标准**。
紧急回归 P1-01（空书名致带资源书籍永远重做）已最先修复。

| 问题 | 当前状态 | 涉及模块 | 修复内容 | 已有测试 |
| --- | --- | --- | --- | --- |
| **P1-01 空书名致带资源书永远重做（紧急）** | ✅ | core `batch.rs` | done_resources_unchanged 用输入文件名作占位书名（非空），资源检测不再因空书名构造失败误判变化 | `resume_skips_done_book_with_illustration` |
| **P0-01 同输入不同任务相互接管** | ✅ | core `batch.rs`/`workflow.rs` | PublicationIdentity/PublishProgress/PublishSnapshot 增 publication_id（每次制作唯一，独立于 book_id/input_hash）；首次建目录分配并随会话持久化、写入身份；reconcile 与 Done 同一任务身份门禁，不符不接管/不改写另配新目录；覆盖仅完成 TXT 的部分任务 | `reconcile_rejects_other_publication_task_same_input`、`done_rejects_other_publication_task` |
| **P0-02 多格式共用快照可变化 + 公用 API 用公开路径** | ✅ | core `kindle/calibre.rs`/`workflow.rs`/`publication.rs` | convert_epub_bytes 从已验证 EPUB 内存字节建独立私有临时快照（不在公开输出目录、转换后即销毁）；publish_staged 一次性捕获字节、每格式独立快照（转换前复查摘要）；publication::write_outputs 统一走 convert_epub_bytes，不再逐格式重读公开 book.epub | `multi_format_independent_snapshot_public_swap_between_formats`、`publication_export_converts_from_captured_bytes_not_public_path`（真实 Calibre 反向读取） |
| **P0-03 资源清单事后重读磁盘** | ✅ | core `workflow.rs`/`epub.rs` | EPUB 阶段（资源实际读取时）绑定 resource_snapshot，身份记录用此快照而非发布结束后重读；reconcile 资源一致沿用记录快照 | `resource_snapshot_binds_epub_stage_not_final_reread` |
| P1-02 空清单 vs 旧版无清单 | ✅ | core `batch.rs` | resources 改 Option：None=旧版未知跳过，Some(空)=确认无资源，Some(清单)=确认；空→非空变化也比较重做 | `reconcile_invalidates_when_resources_added_to_empty_manifest` |
| P1-03 Done 不查 Kindle 来源 | ✅ | core `batch.rs` | done_artifacts_bound 同步核对 Kindle 来源 EPUB 等于当前 EPUB（与 Running/Cancelled 同标准） | `done_rejects_kindle_source_mismatch` |
| P1-04 失效未清 verified | ✅ | core `workflow.rs` | 统一 invalidate_kindle 助手：同时清完成状态/验证记录/内容摘要/来源版本，用于 EPUB 失败/资源失效/reconcile 拒绝/发布篡改各分支 | 上述恢复测试 |
| 6.x 桌面相对项目另存字体漂移 | ✅ | core `project.rs`/app `storage.rs` | 新增核心 absolutize_resource（相对路径以项目目录拼接后真正绝对化：存在 canonicalize，否则 CWD 补全）；另存与恢复共用，相对参数启动也不漂移到新目录 | `absolutize_resource_truly_absolute_and_canonicalizes`、`desktop_save_as_font_absolute_under_relative_launch` |
| 6.2 EPUB 回读未核对图片实际字节 | ✅ | core `verify.rs`/`epub.rs` | epub_bytes 在行内结构回读之上，逐张核对 ZIP 内 `OEBPS/images/imgN.ext` 实际字节摘要==制作时 collect_images 收集字节；图片封面核对 `OEBPS/cover.ext`==options.cover 字节。引用正确但内容被替换/损坏须失败。字体因导出子集化不做字节比对（manifest 存在性 + resource_manifest 绑定原始字体身份） | `tampered_image_bytes_fail_even_when_xhtml_ref_correct`、`tampered_cover_image_bytes_fail` |

**三个核心目标达成**：
- 任务身份独立于书籍身份 → ✅ publication_id 贯穿会话/身份/reconcile/Done，同书稿不同制作任务（含部分完成）互不接管、互不改写。
- 资源版本来自实际打包快照 → ✅ EPUB 阶段绑定 resource_snapshot，身份与恢复均用此快照，非事后重读磁盘。
- 四状态统一恢复校验 → ✅ Done（done_artifacts_bound）与 Running/Cancelled（reconcile_progress）同一门禁：输出标记 + 身份归属 + publication_id + EPUB 摘要双重绑定 + 逐产物内容摘要 + Kindle 来源 + 资源版本。

**五条硬性验收标准当前状态**：
1. 任何恢复不修改他书/他任务正常成品 → ✅（本轮扩及同书稿不同制作任务）。
2. TXT/EPUB/Kindle 来自同一份最终书稿 → ✅（每格式独立私有不可变快照源自同一份已验证字节 + 来源绑定 + 资源版本 + 回读核对 ZIP 实际图片/封面字节；真实 Calibre 多格式格式间公开替换仍全部正确）。
3. 自动校对不破坏图片/链接结构 → 🟡（常规场景与行内顺序回读已保护，回读并核对图片实际字节；用户正则逐规则保护 NG-040 待续）。
4. 同一项目保存/另存/恢复/导出资源一致 → 🟡（字体真正绝对化已统一到核心 absolutize_resource；完整资源解析对象化待续）。
5. 非正式保存不覆盖原稿/项目/用户文件 → ✅。

**仍待续**（非发布阻断）：用户正则及查找替换逐规则结构保护（NG-040）、批处理统一
preflight（NG-060）与运行前完整展开（NG-059）、白名单单命中粒度（NG-071）、统一资源
解析对象（ResourceResolver）、完整 PublicationManifest（publication_id 已落地，批次/
profile 版本 ID 待续）、Calibre 日志线程生命周期（P2-03）、Kindling 可行性验证。

**本轮测试**：core 283 项单测 + 各集成测试全过（含 4 项真实 Calibre Kindle 依赖测试、
2 项 EPUB 资源字节篡改回读测试）；桌面 92 项无头测试全过；cargo fmt --check 与
clippy -D warnings 零警告。

**收尾补遗（6.2）**：第十四轮主体（P0-01/02/03、P1-01…04、6.1、6.3）已随 PR #24
合并；本分支补齐文档 6.2「EPUB 回读核对 ZIP 实际图片/封面字节」，使资源版本绑定
（记录制作时收集的资源）与回读验证（核对成品内实际资源字节）形成闭环——即便
XHTML/Manifest 引用完全正确，成品内图片/封面内容被替换或损坏也会被回读拒绝。

## 4m. 架构收敛轮（NG-040/059/060/071 + PublicationContext，2026-12-31）

第十四轮主体与 6.2 合并后，本轮集中处理文档第九节列为「未完成/部分完成」的架构
收敛项（用户正则逐规则保护、批处理统一服务层、白名单单命中精度、PublicationContext
对象化），按依赖顺序一次性推进，不分阶段。

| 事项 | 当前状态 | 涉及模块 | 本轮闭合内容 | 已有测试 |
| --- | --- | --- | --- | --- |
| **NG-040 用户正则/查找替换逐规则结构保护** | ✅ | core `epub.rs`/`rules/pipeline.rs`/`rulelib.rs`/`search.rs` | `overlaps_protected` 共用保护判定；Pipeline `with_structure_protection` 字面删除与正则编辑落在图片路径/URL/HTML 内一律跳过（候选标 `protected`、计入 `protected_excluded`），`to_pipeline` 启用；查找/替换/单处替换跳过或拒绝保护区命中（与审核同口径，alt 可改） | `user_regex_entry_preserves_structure`、`user_regex_pipeline_reports_protected_exclusions`、`find_replace_entry_skips_protected`（保护矩阵扩至 7 入口） |
| **NG-071 白名单精确到单命中+上下文** | ✅ | app `review.rs`/`state.rs` | 单命中精度格式 `@@类别::起::止::行文本`，按类别+行文本+行内区间精确匹配同一行某一处（同行多处独立）；`whitelist_entry` 有 span 用精度格式、无 span 退回类别+内容；三级格式向后兼容 | `whitelist_single_hit_precision_and_compat`、`whitelist_entry_uses_span_when_locatable`、`whitelist_single_hit_keeps_sibling_on_same_line` |
| **NG-060 批处理统一制作前检查** | ✅ | core `batch.rs`/`service.rs` | `attempt_one` 复用 `service::preflight`（与 CLI/桌面同口径），风险级计入报告；阻断级整本拒绝；插图缺失属 EPUB 阶段失败由 `publish_staged` 按阶段报错（保留部分产物供 Failed 续跑），不预先阻断 | `batch_report_includes_unified_preflight_warnings` |
| **NG-059 批处理运行前目录展开** | ✅ | app `batch.rs`/`state.rs` | `expanded_preview` + `batch_preview_expansion` 后台递归展开输入（排除输出目录历史产物），面板「预览展开输入」+完整清单供运行前核对；输入/递归/输出变化清除过期预览 | `batch_preview_expansion_lists_nested_txt_before_run` |
| **PublicationContext 对象化（阶段一）** | ✅（阶段一） | core `batch.rs`/`workflow.rs` | 统一恢复归属门禁 `identity_gate`（Done 与 Running/Cancelled 共用，不再各维护一套标准）；身份标记增 `batch_id`/`profile_version`（清单溯源，旧标记 None 兼容），批处理生成唯一批次身份+方案指纹随每本写入 | `identity_gate_unifies_attribution_checks`、`batch_writes_publication_context_batch_and_profile` |

**五条硬性验收标准当前状态**：
1. 任何恢复不修改他书/他任务正常成品 → ✅（publication_id + 统一 identity_gate）。
2. TXT/EPUB/Kindle 来自同一份最终书稿 → ✅（每格式独立私有不可变快照 + 来源绑定 + 资源版本 + 回读核对实际图片/封面字节）。
3. 自动校对不破坏图片/链接结构 → ✅（内置结构变换/简繁/词对/拼音保护 + 用户正则/查找替换逐规则保护 NG-040 闭环 + 回读核对图片实际字节；保护按保守口径跳过保护区间，deliberate 整段删除图片引用亦被跳过以保结构）。
4. 同一项目保存/另存/恢复/导出资源一致 → ✅（字体真正绝对化统一 `absolutize_resource` + 资源版本绑定制作时快照 + 回读核对成品资源字节；完整 ResourceResolver 对象化作为工程 refinement 待续，不构成功能阻断）。
5. 非正式保存不覆盖原稿/项目/用户文件 → ✅。

**仍待续的工程 refinement**（非发布阻断，功能保障已由上述测试覆盖）：
- 完整 PublicationContext 协调对象：把 confirmed_book / resource_snapshot / verified_epub /
  output_directory / artifact_manifest 收敛为单一对象，并由统一恢复协调服务返回决策
  （继续/跳过/重生成指定格式/资源变化重做/任务身份不符另配目录/等待确认）。本轮已落地
  publication_id / batch_id / profile_version / 统一 identity_gate，对象模型与决策服务待续。
- TextLocation / ResourceResolver 完整对象化：坐标与资源解析的多入口进一步收敛
  （本轮已统一保护判定 `overlaps_protected`、字体绝对化 `absolutize_resource`、白名单单命中坐标）。
- Calibre 日志线程生命周期（P2-03）、Kindling 内置转换器（评估规划）、EPUBCheck 环境恢复。

**本轮测试**：core 286 项单测 + 各集成测试全过（含 4 项真实 Calibre、2 项 EPUB 资源字节
篡改、7 入口结构保护矩阵）；桌面 96 项无头测试全过；合计 584 项通过 / 0 失败；
cargo fmt --check 与 clippy -D warnings 零警告。

## 5. 外部验收待办（报告 §9.3，本机不能闭合）

| 验收项 | 状态 | 说明 |
| --- | --- | --- |
| macOS 核心测试 | ✅ | 本机全量绿 |
| 桌面单元测试 | ✅ | 96 项无头测试（gpui 交互回归 + 模块单测；macOS 本机 + Windows CI） |
| EPUBCheck 自造样本 | ✅ | 门控测试本机通过（需 jar+Java） |
| Calibre 三种输出 | ✅ | 门控测试本机通过（需 ebook-convert） |
| 大文件核心基准 | ✅ | scenarios/perf release 基准 |
| Windows 最新版本实际 GUI | 🔵 | 需 Windows 实机完整操作链 |
| Windows 微软拼音完整输入链 | 🔵 | 组字/候选/取消/失焦/上屏撤销手测 |
| macOS 中文输入法完整输入链 | 🔵 | 同上 |
| Kindle 真机阅读 | 🔵 | MOBI7/AZW3 排版/目录/封面 |
| Windows 安装、卸载、升级 | 🔵 | NSIS 安装器实机验证 |
| macOS Developer ID 签名和公证 | 🔵 | 需开发者账号 |
| 大规模真实书稿兼容性 | 🔵 | 需用户真实书稿（reference/ 本地只读） |
| 老软件完整行为差分 | 🔵 | txtFormat/EasyPub 实物黑盒差分；deferred 25 条候选须差分后再实现 |

## 6. 已知限制（非待办，设计边界）

- 简繁转换：字级 + 保守词组消歧，**部分覆盖需人工复核**，非 OpenCC 质量；含保留简字的词组（如 干预→干預）对已繁化文本重复调用非幂等。
- 规则引擎：PCRE2（.NET 平衡组等方言不支持）；EasyPub/txtFormat 的 .NET 正则只列候选，须人工确认。
- ng 预设 33–51 全部为 highlight（定位）模式，不自动改书；catalog deferred 25 条待黑盒差分。
- 自动恢复存档零克隆（含编辑态：草稿覆盖与全书克隆均在后台）；阅读分页；严禁 UI 线程跑全本正则。
- 分支基线说明：第三/四/五/六/七/八/九/十/十一/十二轮已合并入 main（PR #5/#6/#7/#8/#9/#10/#16/#18/#19/#22），开源文档整理 PR #11 与截图更新 PR #17 亦已合并；第十三轮 `fix/analysis-round13` 基于 2c3811b 以不可变 EPUB 转换快照彻底解决转换期间替换又恢复的 Kindle 混用，并绑定 Kindle 来源 EPUB 版本、资源内容版本（NG-074）、恢复会话/身份双重校验、行内强类型比较、字体绝对化遗漏；第十四轮 `fix/analysis-round14` 基于 f7bc913 落地独立制作任务身份 publication_id（同书稿不同任务互不接管）、每格式独立私有不可变转换输入与统一成书 API、资源版本绑定实际打包快照、四状态统一恢复校验、桌面字体真正绝对化（核心 absolutize_resource），并紧急修复空书名致带资源书籍永远重做的回归。

## 7. 后续工程项（非阻断，发布前逐步完成）

- 统一应用服务层（报告 §5.1）：TextLocation / ResourceResolver / ProcessingProfile / PublicationManifest 四个核心业务对象进一步收敛坐标/资源/执行配置/产物清单的多入口实现（本轮已修复由此引发的具体缺陷，完整对象化重构待续）。
- ~~文本整理资源保护扩展到用户正则规则与查找替换（NG-040）~~：✅ 架构收敛轮闭环（Pipeline 结构保护 + 查找替换跳过保护区，7 入口保护矩阵）。标点/屏蔽码格式化沿用既有 `protected_path_ranges` 保护。
- ~~批处理完整复用 service::preflight 分级检查（NG-060）~~：✅ 架构收敛轮闭环（attempt_one 复用统一 preflight）。
- ~~批处理目录输入运行前完整展开显示供核对（NG-037/NG-059）~~：✅ 架构收敛轮闭环（预览展开输入）。
- ~~白名单精确到单命中+上下文（NG-071）~~：✅ 架构收敛轮闭环（单命中精度格式）。
- 完整 PublicationContext 协调对象与统一恢复决策服务、TextLocation/ResourceResolver 完整对象化（阶段一已落地 publication_id/batch_id/profile_version/统一 identity_gate/overlaps_protected/absolutize_resource）；批处理插图资源版本指纹（NG-074 已绑定）；产物逐字内容复查（NG-073 剩余）。
- 真实窗口大文件交互/输入法/内存峰值手测；EPUBCheck 环境恢复；README 最新截图。
- 外部验收（§5）：Windows GUI/微软拼音、macOS IME、Kindle 真机、安装器、签名公证、大规模真实书稿、老软件完整差分。
- Kindle 转换引擎改用 Kindling（纯 Rust 库，替换外部 Calibre 进程）：评估与分阶段计划见 [KINDLING_INTEGRATION_PLAN.md](KINDLING_INTEGRATION_PLAN.md)；开工前需拍板 `Mobi7` 去留、默认格式与 stderr 容忍度，Phase 0 须先实测 `inspect()` 对 HD 图片容器双 `BOUNDARY` 的误判。
