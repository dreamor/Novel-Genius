# 更新日志

本项目的重要变更记录在此文件。

格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)。当前尚未发布正式版本（无 tag），所有变更先记入 `[Unreleased]`。

## [Unreleased]

### Added

- 开源文档架构重整：根级 `SECURITY.md`、`CHANGELOG.md`、`.github/` 模板与社区文件；`docs/` 拆分出 `DESIGN.md`、`INSTALL.md`、`TROUBLESHOOTING.md`、`STATUS.md`、`history/` 与 `reference/`。
- `report.json` 新增 `fonts` 字段：内嵌状态与源字体/子集字节数，与既有 `images` 字段同口径（`crates/core/tests/cli_flags.rs` 端到端断言）。
- CLI 旗标解析与执行链集成测试 `cli_flags.rs`：`--split-mode` 合法/非法值矩阵、`--encoding utf16le/utf16be`、`--reset-volume` 组合校验、`--rules` JSON 启用语义与错误路径、`--audit` 报告与 `--check-only` 组合、`--embed-font` 端到端（真字体子集 + 垃圾字体失败）、输出目录冲突变体、管道 SIGPIPE 语义回归。
- CLI 新增 `--rule-profile 名称`：加载桌面「保存当前为方案」保存的规则方案（config 目录 `rule-profiles/`），方案内启用状态视为已授权执行；与 `--rules` 互斥（`rule_profile_flag_loads_named_profile` 等回归）。
- 核心层新增 `search::replace_in_selection`：基于整章全文结构保护的选区内替换，桌面「替换选区」与全部替换/单处替换同一保护口径（`replace_in_selection_skips_protected_inside_selection`）。
- `report.json` 新增 `resources` 字段：验证时绑定的资源内容版本清单（插图/字体/封面 → FNV-1a 摘要，缺失图片以 0 标记），与成书身份标记同一份快照。
- 规则管线新增结构完整性事后校验：`structure_fingerprint` 比对替换前后的受保护结构（图片引用路径/URL/HTML 标签），不一致计入 `PipelineStats.structure_violations` 并在摘要与 report.json 提示（fail-safe 不阻断）。

### Changed

- `README.md` 重写为面向开源用户的入口：功能、安装、CLI、快捷键、测试、文档索引与已知边界；文档索引并入 README 文档表，移除独立的 `docs/README.md`。
- 历史工程记录、完成度差距分析与转换器评估归档到 `docs/history/`；老工具规格移到 `docs/reference/`。
- `CONTRIBUTING.md` 增加命令表、环境变量表与 PR 检查清单；`docs/RUNBOOK.md` 瘦身为构建、测试、CI 与回退。
- `--audit` 帮助与 `docs/CLI.md` 说明改为「附加审计、成书流程照常执行，仅要报告配合 `--check-only`」，澄清只读指不改正文而非不写文件。
- `report.json` 的 `images.embedded` 口径改为「EPUB 验证那一刻绑定的资源快照」，续跑沿用既有成品时磁盘资源事后变化不再污染报告。
- 严格字数分章（`--split-mode strict`）切点避让图片引用与成对强调标签：宁超字数不切断结构（行为变化，结构完整性优先）。

### Fixed

- `ng-book` 管道输出接 `head`/`less` 提前关闭时 panic（退出码 101）：main 起始恢复 SIGPIPE 默认处置，按 Unix 惯例以信号 13 终止（`crates/core/tests/cli_flags.rs::piped_stdout_closed_early_never_panics` 回归）。
- `--reset-volume` 未配合 `--renumber` 时静默忽略：现与其他组合旗标一致给出明确错误。
- `tests/epubcheck.rs` 相对路径 jar 解析：cargo test 的 CWD 是包目录，相对路径先按 CWD、再按工作区根（`CARGO_MANIFEST_DIR/../..`）解析，`scripts/epubcheck.sh` 文档中的 `target/tools/...` 形式直接可用。
- `tests/book_export.rs` 实书用例缺 `NOVEL_GENIUS_REFERENCE_TXT` 时 unwrap 崩溃：改为与其他 ignored 用例一致的打印说明后跳过。
- 修正 `THIRD_PARTY_NOTICES.md` 中已移除的 `ropey` 依赖条目，补充当前 workspace 依赖与许可证。
- 同步文档与实现：`PROJECT_VERSION = 2`、插图缺失在制作前检查阶段阻断、阶段执行顺序（去重先于排版方案，重排为方案内首步）。
- EPUB 回读验证提示含乱码字符：修正为「元数据、目录、章节与段落回读」。
- 批处理续跑（二轮实测复现）：**无制作身份的失败会话**（`publication_id=None`）接管他任务已拥有的输出目录并覆盖成品——门禁旧语义「双方都有 ID 才比较」恰好跳过；现会话无身份而目录已有归属即拒绝，任务 B 成品字节逐项不变（`resume_without_publication_id_never_takes_over_owned_dir`）。
- 编辑正文后 Cmd+S 触发 GPUI 字符边界断言崩溃（阅读选区坐标过期仍进入高亮构建）：选区版本键增文档会话（换书失效）、渲染守卫 + 行内字节钳制、提交清理（`commit_draft_clears_read_selection_and_render_guards_stale_coords`）。
- 打开另一本书后保留上一本书的阅读选区（两书修订号相同）：会话计数入版本键（`opening_another_book_clears_read_selection`）。
- Field 输入框局部撤销历史跨文档污染（同值绑定不清栈，B 书字段 Cmd+Z 写入 A 书旧值）：`set_value` 先清撤销栈再判断同值（`field_set_value_same_string_still_resets_undo_history`）。
- 用户通过命中列表重选命中后点「替换当前」却修改了另一处正文（上一轮零宽续查的回归）：区分程序自动续查与用户定位，用户定位只提示跳过（`replace_current_respects_user_selected_match`）。
- 图片描述被替换引入换行后静默丢图（结构识别允许跨行而渲染逐行）：描述限制单行、结构指纹捕获丢失；未闭合图片前缀不再吞并下一行合法引用（`newline_in_image_alt_is_detected_and_blocks_publish` 等）。
- 结构校验发现损坏后仍继续制作成品：`publish_staged` 在 `structure_violations > 0` 时以非零退出拒绝成书。
- IPv6 字面量 URL（`https://[2001:db8::1]/…`）不受结构保护被替换改写：PROTECTED_SPAN 增加 IPv6 分支（`ipv6_url_is_protected_from_replacement`）。
- CLI 项目另存到资源目录内，重开副本误用副本目录同名插图（绿图变红图）：CLI 打开项目时相对资源基准按项目目录绝对化（与桌面同一语义，`project_saved_into_resource_dir_keeps_original_resource`）。
- 制作资源快照在打包后重读磁盘（「打包读 A、清单读 B」窗口）：`write_epub_with_images` 返回实际写入的插图集合，快照与打包字节同源（`resource_snapshot_matches_embedded_bytes`）。
- 项目输入 + `--rule-profile` 另存丢失规则库：`--rule-profile` 与 `--rules` 同为显式整套替换（`project_with_rule_profile_save_keeps_profile_library`）。
- `--reorder` 执行后另存项目方案仍为 `reorder=false`：局部开关闭盖写入另存方案（`reorder_flag_is_persisted_into_saved_project_plan`）。
- `--encoding auto` 绕过项目/批处理的编码参数校验：按显式传入判断而非解析结果（`encoding_auto_is_rejected_for_project_and_batch`）。
- 注册正式键位后查找框 Enter 不执行查找（Action 分派消费按键停止传播）：删除 Field 的 `enter→Confirm` 绑定，快捷键类测试一律注册 `bind_keys` 后验证（`enter_in_search_field_triggers_find`）。
- `docs/STATUS.md`：4n 增加「二轮复核修订」引注（§4o）；4o/4p 记录对应轮次的
  复核口径与验收状态修订。
- 长章光标不跟随滚动（滚动公式把全文高度当视口、正方向偏移与 GPUI 负向语义相反）：基于 `ScrollHandle.bounds()/max_offset()` 重写（`caret_at_end_of_long_content_scrolls`）。
- 批处理续跑（三轮实测复现）：**旧版兼容身份格式**（无 publication_id/batch_id）的成品目录被无摘要的失败会话接管改写——`identity_gate` 增「双方都无制作身份须会话持有与目录一致的已验证 EPUB 摘要」（`resume_without_pid_and_hashes_cannot_take_over_legacy_output`，含 .corrupt-* 隔离文件断言）。
- `--review` 词对替换破坏图片描述静默丢图（报告 embedded=0、实际 img=0、退出码 0）：词对/拼音阶段前后结构指纹比对计入 `structure_violations`，成书门禁阻断（`review_pair_breaking_image_alt_blocks_publish`）。
- 桌面「替换选区」的替换文本破坏图片描述结构（`![[甲]](x.svg)`）仍可提交：`replace_in_selection` 替换后整章指纹校验，破坏即拒绝（`selection_replace_rejects_structure_breaking_replacement`）。
- 桌面自动整理检测到结构损坏仍提交进权威 Document（用户「仅导出当前书稿」重建空方案绕过成书门禁）：`commit_organized` 拒绝提交损坏结果（`auto_organize_rejects_committing_broken_structure`）。
- 旧项目相对 `source_path` 另存后按调用时 CWD 归一，副本重开误用同名源稿插图（黄图变粉图）：CLI 打开项目时按项目目录绝对化（`legacy_relative_source_path_survives_save_as`）。
- 零宽替换自动续查在点击内临时改道（界面显示第 1 章命中，实际替换第 2 章）：`find_inner` 自动定位即排除插入区间命中，`replace_current` 不再改道（`zero_width_auto_advance_displays_next_target`）。
- 删除当前活动会话的恢复副本后关闭窗口直接放行（未保存修改随副本消失）：dirty 文档的活动副本拒绝删除（`deleting_active_recovery_of_dirty_document_is_rejected`）。
- 编辑正文后 Cmd/S 统计不刷新（字数沿用旧值）：`refresh_stats` 收敛 refresh 与 commit_draft（`commit_draft_refreshes_chapter_stats`）。
- 查找框聚焦时 Escape 被输入框 `escape→Cancel` 绑定拦截（与 Enter 同型）：改原生 `on_key_down`（组字取消/选区收起才消费，否则传播），根节点 Escape 分支加组字守卫（`escape_in_focused_search_field_clears_results`）。
- 阅读区多种高亮（选区/审核/查找）未排序未消解重叠（GPUI 文本 run 构造依赖有序不重叠）：统一排序 + 确定优先级裁剪。
- 批处理续跑（四轮实测复现）：**有制作 ID 的部分失败任务**（真实失败于 EPUB 阶段、仅 TXT 摘要）接管**无 ID 旧版目录**——`identity_gate` 重写为 `(session_pid, dir_pid)` 穷尽匹配，放行仅（同 ID,同 ID）与（None,None)+EPUB 摘要证据两种（`session_with_pid_cannot_take_over_legacy_dir`）。
- 桌面「替换当前」「全部替换」「规则预览确认」三入口的替换文本破坏图片描述（`![[甲]](x.svg)`）仍可提交并成书出无图 EPUB：`replace_match_located`/`replace_scoped` 增替换后章节指纹校验（与选区替换同一约束），预览确认对最终候选书稿校验（`replace_current_rejects…`、`replace_all_rejects…`、`preview_accept_rejects_broken_candidate`）。
- 批量清理恢复存档可删除当前未正式保存书稿的唯一活动副本（单项删除已有保护、批量入口缺失）：统一 `protected_recovery_paths` 策略（dirty 活动副本 + 未另存恢复来源），候选排除 + 删除前复查 + 跳过数提示（`batch_cleanup_keeps_active_recovery_of_dirty_document`）。
- 混合零宽正则（`(?=甲)|乙`）连续替换完成后回绕历史命中重复插入（X甲X→XX甲X）：`SearchState.exhausted` 穷尽态——锚点后无合法命中即拒绝替换，用户导航重建定位（`mixed_zero_width_replace_does_not_wrap_around`）。
- 聚焦查找框有选区时 Escape 直接清除查找结果（输入框选区未收起，优先级违背「组字 > 选区收起 > 工作区」）：根节点 Escape 分支增 `has_selection()` 守卫，分两次 Esc 各自处理（`escape_collapses_field_selection_before_clearing_results`）。
- 阅读高亮按起点贪心裁剪：选区落在查找范围内时被整段丢弃（与声明优先级不符）：端点分段消解，每段取覆盖的最高优先级样式（`highlight_segmentation_keeps_selection_inside_search_range`）。
- 预览内部「拒绝此处/跳过本章」后选区坐标与统计沿用旧值：`preview_rev` 计入选区版本键 + `toggle_reject` 后 `refresh_stats`；草稿提交后 `review_count` 一并失效（与完整 refresh 同口径）。
- 批处理续跑（五轮实测复现）：**两个独立任务生成字节级相同 EPUB**（同书稿同配置的正常现象），旧版兼容目录下「内容一致」被当作归属证据授权可写恢复——A 续跑隔离改写 B 成品。`ResumeGate` 枚举区分 `Owned`（可写恢复）与 `LegacyVerified`（只读复用）（`identical_epub_content_does_not_grant_write_access_to_legacy_dir`）。
- 用户明确删除含图片/URL 的章节被结构校验误拒（四轮全书对称差校验的回归）：`StructureIntent` 按意图校验——文本校对逐章比对，章节集合编辑允许结构随整章增删（`deleting_chapter_containing_image_is_allowed`）。
- 跨章节同路径图片抵消（第一章图消失、第二章新增同路径图，全书对称差 0 漏报）：逐章指纹比对捕获（`cross_chapter_image_cancellation_is_rejected`）。
- 预览确认被结构校验拒绝后整理记录丢失（破坏重复整理防护）：先校验后 take()（`rejected_preview_keeps_organize_record`）。
- 其他工作区/进程删除活动恢复副本后关闭窗口直接放行（正文修改随副本消失）：prepare_to_close 实存检查 + 强制同步重写（`deleting_recovery_from_other_workspace_is_backstopped_at_close`）。
- 相对路径打开恢复存档时来源保护失效（相对/绝对 PathBuf 直接比较不相等）：打开时词法绝对化 + 比较时 canonicalize→词法归一回退（`relative_recovery_source_is_protected`）。
- 消耗型正则（\n→X）连续替换非末章结构性换行无限扩写（protect_boundaries 补回的换行衔接插入区间被续查当作命中）：结构性换行从查找/单处替换排除（`structural_newline_replace_does_not_expand_infinitely`）。
- 阅读高亮消解 O(n²)（单行 8,000 命中 88 ms 超帧预算）：事件扫描线 O(n log n) + 同源相邻段延长。
- 符号链接源路径被 canonicalize 解析为物理路径（bundle/a.txt → original/a.txt），另存副本重开后资源基准从 bundle/（绿）漂移到 original/（红）：`lexical_absolutize` 词法归一与 `absolutize_resource`（物理归一）语义分离，源路径保留符号链接语义（`symlinked_source_path_keeps_logical_resource_base`）。
- 删除另一工作区仍在使用的恢复副本无任何提示：一分钟内仍在更新的存档在删除确认两阶段提示「可能属于另一个打开的窗口」（软保护；其数据安全由关闭前实存兜底保证）。
- 批处理预检异步回调无请求序号（旧请求迟到解锁确认按钮）：`resume_audit_sequence` 作废过期回调。
- 批处理续跑拒绝接管他任务目录时静默换新目录不留任何提示：预检审计（`audit_resume_dirs`）在确认面板报告拒收原因，运行时拒绝写明原因，原目录字节不变（`resume_audit_rejects_foreign_task_dir_and_reports_reason`）。
- 规则编辑会话期间上移/删除/复制规则或导入规则库/切换方案后保存，会覆盖下标碰巧指向的其他规则：`RuleEntry` 持稳定 ID、编辑会话按 ID 定位、目标失效另存新规则并提示（`rule_editor_save_after_library_import_writes_new_rule_not_stale_index`、`move_and_delete_rule_keeps_edit_target`）。
- 旧版 `recovery.ngproj` 打开后按 Cmd/Ctrl+S 被当作正式项目直接覆盖：打开来源 `DocumentOrigin` 决定保存行为，恢复存档一律走另存为（`cmd_s_on_recovery_snapshot_does_not_overwrite_it`）。
- 「替换选区」绕过图片路径/URL/HTML 结构保护（如把 `a.png` 改成 `a。png`）：走核心 `replace_in_selection`，保护区间按整章全文坐标计算（`replace_selection_preserves_image_ref_and_single_undo`）。
- 按字数分章（句子/严格模式）可能切断图片引用或成对强调标签：切点避让结构锁（`split_by_length_never_cuts_image_ref`）；光标切分点落在结构内部时明确拒绝。
- 恢复存档/迁移过的项目打开后相对资源基准与源路径解析到错误目录：按存档所在目录绝对化（`recovery_open_anchors_relative_paths_to_archive_dir`）；另存后内存源路径与落盘存档同步（`save_to_syncs_loaded_source_and_resource_state`）。
- 零宽正则（如 `(?=甲)`）替换停在插入边界的幻影命中时提前报「替换完成」，遗漏后续命中：一次点击跳过幻影继续替换（`zero_width_replace_continues_past_inserted_boundary`），防无限扩写语义保持。
- 规则分组筛选按钮把「选中态」误传给「可用态」，未选中分组无法点击切换：chip 恒可点击，选中态以配色呈现（`group_filter_chips_render_clickable_when_selected`）。
- 长章编辑器每次键入克隆全文重新排版（paint/光标定位/鼠标事件多次重复）：键控 shaped 缓存摊销为 O(1)；光标跟随改在 prepaint 按重算后的行高执行，不再被旧内容高度钳回（`shape_cache_hits_within_revision_and_invalidates_on_change`）。
- 阅读选区被无操作刷新（统计/分页/预览切换）吞掉；正文修改后旧选区静默复制错位内容：选区绑定（文档修订+视图）版本，过期提示重新选择（`selection_survives_no_op_refresh_and_invalidates_after_edit`）。

### Removed

- 移除根目录的 `Novel-Genius 项目功能与架构分析.txt`（需求分析草稿，非仓库文档）与 `docs/README.md`（索引已并入 README）。
