//! 全文替换、规则及章节操作都先生成独立快照，确认时只提交一次。
use super::panels::{button, clickable, note, pager, row};
use super::*;
use novel_genius_core::rules::Rule;

fn search_rule(query: &str, replacement: Option<&str>, regex: bool) -> core::Result<Rule> {
    if query.is_empty() {
        return Err(core::Error::Edit("查找内容不能为空".into()));
    }
    let pattern = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    Ok(match replacement {
        None => Rule::highlight("查找", pattern),
        Some("") => Rule::delete("删除", pattern),
        Some(r) => Rule::replace(
            "替换",
            pattern,
            if regex {
                r.to_owned()
            } else {
                r.replace('\\', "\\\\").replace('$', "$$")
            },
        ),
    })
}

/// 向导步进（0..=5，共 6 步）；到达末步后不再前进。
pub(crate) const WIZARD_LAST_STEP: usize = 5;
pub(crate) fn workflow_step_next(step: usize) -> usize {
    (step + 1).min(WIZARD_LAST_STEP)
}

/// 按 (逻辑行, 行内字节偏移) 端点提取章节正文选区（报告 §6.1 字符级拖选）。
/// 反向区间、越界或非字符边界返回 None，不 panic。
pub(crate) fn copy_range(body: &str, s: (usize, usize), e: (usize, usize)) -> Option<&str> {
    let line_start = |n: usize| -> usize { body.split_inclusive('\n').take(n).map(str::len).sum() };
    let a = line_start(s.0) + s.1;
    let b = line_start(e.0) + e.1;
    if a < b && b <= body.len() && body.is_char_boundary(a) && body.is_char_boundary(b) {
        Some(&body[a..b])
    } else {
        None
    }
}

pub(crate) enum Action {
    Preview,
    PlanOnly,
    RulesOnly,
    PairsOnly,
    PinyinOnly,
    Apply,
    Export(PathBuf),
}

/// 制作前检查结果。级别：0=通过，1=风险需用户确认，2=阻断错误。
pub(crate) struct ExportCheck {
    pub dir: PathBuf,
    pub lines: Vec<(u8, String)>,
}

impl ExportCheck {
    pub(crate) fn blocked(&self) -> bool {
        self.lines.iter().any(|(lv, _)| *lv == 2)
    }
}

/// 整理结果面板数据：绑定提交时的文档修订与是否真正提交。
/// 过期结果（文档已有新修改）不再提供「撤销整理」，避免撤掉无关的手工编辑。
pub(crate) struct OrganizeResult {
    pub lines: Vec<String>,
    pub output: Option<PathBuf>,
    pub revision: u64,
    pub committed: bool,
}

/// 「撤销整理」仅在结果对应当前修订、确有提交且可撤销时可用。
pub(crate) fn result_undo_available(result: &OrganizeResult, doc: &Document, idle: bool) -> bool {
    idle && result.committed && result.revision == doc.revision() && doc.can_undo()
}

/// 一次成功提交整理的配置快照。书稿仍处于该修订且配置完全相同时，
/// 再次执行整理类操作先征求确认——用户自定义规则不一定幂等（甲→甲乙）。
/// P1-08：只比较**实际执行**的配置指纹（已启用规则/已授权词对），
/// 改动未启用的规则定义不会使防护失效；指纹随项目存档跨重启保留。
pub(crate) struct OrganizeRecord {
    pub revision: u64,
    pub fingerprint: String,
    /// 整理完成时间（Unix 秒），随项目 extras 持久化。
    pub at: u64,
    /// 整理摘要（章数/规则命中概况），随项目 extras 持久化。
    pub detail: String,
}

impl OrganizeRecord {
    pub(crate) fn matches(
        &self,
        doc: &Document,
        plan: &Plan,
        rules: &RuleLibrary,
        pairs: &[(String, String)],
        pinyin: &[(String, String)],
    ) -> bool {
        self.revision == doc.revision()
            && self.fingerprint == core::service::organize_fingerprint(plan, rules, pairs, pinyin)
    }
}

/// NG-029：整理并导出的待发布候选。先整理出候选书稿，对**候选**做制作前检查，
/// 用户确认后发布同一份候选并提交，避免「检查原稿、发布整理稿」的口径错位。
pub(crate) struct ExportCandidate {
    pub outcome: core::workflow::Outcome,
    pub dir: PathBuf,
    pub formats: Vec<core::kindle::KindleFormat>,
    pub options: core::epub::ExportOptions,
    pub converter: Option<PathBuf>,
    pub record: OrganizeRecord,
    pub revision: u64,
    pub summary: String,
}

impl AppView {
    pub(super) fn disable_all_processing(&mut self, plan: Plan, cx: &mut Context<Self>) {
        self.plan = plan;
        self.disable_processing_inputs();
        self.settings_changed(cx);
    }
    pub(super) fn disable_processing_inputs(&mut self) {
        self.rules.disable_all();
        self.processing.disable_inputs();
    }
    pub(super) fn restore_audit_plan(&mut self, cx: &mut Context<Self>) {
        if let Some(plan) = self.audit_plan_before.take() {
            self.plan = plan;
            self.settings_changed(cx);
        }
    }
    pub(super) fn begin_edit(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(c) = self
            .loaded
            .as_ref()
            .and_then(|l| l.doc.book().chapters.get(self.selected))
        else {
            return;
        };
        self.draft = c.body.clone();
        self.discard_draft_confirm = false;
        self.editor
            .update(cx, |e, cx| e.set_value(self.draft.clone(), cx));
        self.edit_mode = true;
        self.report("正在编辑当前章 · 切章会自动保存草稿，组字中除外", cx);
    }
    pub(super) fn finish_edit(&mut self, cx: &mut Context<Self>) {
        if !self.edit_mode {
            return;
        }
        let editor = self.editor.read(cx);
        if editor.composing() {
            self.report("请先确认输入法组字", cx);
            return;
        }
        let body = text::normalize_to_lf(editor.value());
        let Some(l) = &mut self.loaded else {
            return;
        };
        match l.doc.replace_body(self.selected, &body) {
            Ok(_) => {
                self.edit_mode = false;
                self.discard_draft_confirm = false;
                self.draft.clear();
                self.committed("本章已保存到工作区", cx);
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    pub(super) fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        // 草稿与已确认正文不同时，首次点击只提示，再次点击才真正放弃。
        let dirty = self.loaded.as_ref().is_some_and(|l| {
            l.doc
                .book()
                .chapters
                .get(self.selected)
                .is_some_and(|c| text::normalize_to_lf(self.editor.read(cx).value()) != c.body)
        });
        if dirty && !self.discard_draft_confirm {
            self.discard_draft_confirm = true;
            self.report("草稿尚未保存，再次点击「确认放弃」才会丢弃", cx);
            return;
        }
        self.discard_draft_confirm = false;
        self.edit_mode = false;
        self.draft.clear();
        self.save_recovery(cx);
        self.report("已放弃本章草稿", cx);
    }
    pub(super) fn committed(&mut self, msg: &str, cx: &mut Context<Self>) {
        self.project.dirty = true;
        self.refresh(cx);
        self.save_recovery(cx);
        self.report(msg, cx);
    }
    /// 记录一次处理（报告 §2.5 ProcessingHistory），新→旧，最多 50 条。
    pub(super) fn record_processing(&mut self, action: &str, detail: &str) {
        project::push_history(&mut self.project.history, action, detail);
    }
    /// 一键制作向导（报告 §10）：分步引导，复用既有操作。
    pub(super) fn start_wizard(&mut self, cx: &mut Context<Self>) {
        self.wizard_active = true;
        self.wizard_step = 0;
        self.wizard_plan_chosen = false;
        self.wizard_skip = false;
        self.wizard_confirmed = false;
        cx.notify();
    }
    /// 向导第 4 步完成条件（报告 §6.3）：明确「不整理」，或存在与当前书稿
    /// 修订和实际执行配置一致的整理提交，且没有悬而未决的预览。
    /// 旧确认（改方案/改正文/放弃预览后）不得用于制作。
    pub(super) fn wizard_organize_ok(&self) -> bool {
        if self.preview.is_some() {
            return false;
        }
        if self.wizard_skip {
            return true;
        }
        let Some(l) = &self.loaded else {
            return false;
        };
        self.last_organize.as_ref().is_some_and(|r| {
            r.matches(
                &l.doc,
                &self.plan,
                &self.rules,
                &self.authorized_pairs(),
                &self.authorized_pinyin(),
            )
        })
    }
    /// 向导「下一步」前置条件（Phase 2 / 报告 §6.3）：缺配置时禁止跳步。
    pub(super) fn wizard_can_next(&self) -> bool {
        match self.wizard_step {
            0 => self.loaded.is_some(),
            1 => self.wizard_plan_chosen || self.wizard_skip,
            2 => self
                .loaded
                .as_ref()
                .is_some_and(|l| !l.doc.book().title.trim().is_empty()),
            3 => self.output_dir().is_some(),
            4 => self.wizard_organize_ok(),
            _ => true,
        }
    }
    pub(super) fn wizard_next(&mut self, cx: &mut Context<Self>) {
        if self.wizard_step >= 5 {
            return;
        }
        if !self.wizard_can_next() {
            self.report(
                match self.wizard_step {
                    0 => "请先打开小说",
                    1 => "请选择整理方案，或勾选「不整理，直接制作」",
                    2 => "请先填写书名",
                    3 => "请先选择输出位置",
                    4 => {
                        if self.preview.is_some() {
                            "有未确认的整理预览：请先确认或放弃"
                        } else {
                            "请先生成并确认整理预览，或选择「不整理，直接制作」"
                        }
                    }
                    _ => "",
                },
                cx,
            );
            return;
        }
        self.wizard_step = workflow_step_next(self.wizard_step);
        cx.notify();
    }
    /// 返回上一步：后续相关确认自动失效（报告 §6.3）。
    /// 回到方案步或更早：方案选择与整理预览作废；任何回退都撤销最终确认。
    pub(super) fn wizard_prev(&mut self, cx: &mut Context<Self>) {
        let prev = self.wizard_step.saturating_sub(1);
        self.wizard_step = prev;
        self.wizard_confirmed = false;
        if prev <= 1 {
            self.wizard_plan_chosen = false;
            if self.preview.is_some() {
                self.discard(cx);
            }
        }
        cx.notify();
    }
    pub(super) fn close_wizard(&mut self, cx: &mut Context<Self>) {
        self.wizard_active = false;
        cx.notify();
    }
    /// 复制阅读区选取的行范围（报告 §4.3 跨行/跨段选取复制）。
    pub(super) fn copy_read_selection(&mut self, cx: &mut Context<Self>) {
        let Some((s, e)) = self.read_sel else {
            return;
        };
        if s == e {
            return;
        }
        // NG-115：选区须属于当前视图版本——正文修改后旧坐标失效，提示重选
        // 而不是静默复制错位内容。
        if !self.read_selection_current() {
            self.read_anchor = None;
            self.read_sel = None;
            self.report("正文已修改，选区已失效，请重新选择", cx);
            return;
        }
        let Some(c) = self.active().and_then(|bk| bk.chapters.get(self.selected)) else {
            return;
        };
        // (逻辑行, 行内字节偏移) → 全章字节偏移，字符级精确复制。
        if let Some(text) = copy_range(&c.body, s, e) {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
            self.report(format!("已复制选区（{} 字符）", text.chars().count()), cx);
        }
    }
    pub(super) fn undo_edit(&mut self, cx: &mut Context<Self>) {
        if self.idle() && self.loaded.as_mut().is_some_and(|l| l.doc.undo()) {
            self.committed("已撤销", cx);
        }
    }
    pub(super) fn redo_edit(&mut self, cx: &mut Context<Self>) {
        if self.idle() && self.loaded.as_mut().is_some_and(|l| l.doc.redo()) {
            self.committed("已重做", cx);
        }
    }
    pub(super) fn chapter_op(
        &mut self,
        op: impl FnOnce(&mut OwnedBook) -> core::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.idle() {
            return;
        }
        let Some(l) = &self.loaded else {
            return;
        };
        // O(1) 快照；全书克隆与操作执行都在后台，UI 主线程不承担大书复制。
        let snapshot = l.doc.snapshot();
        let revision = l.doc.revision();
        self.work(
            "正在生成章节调整预览…",
            cx,
            move || {
                let mut next = (*snapshot).clone();
                op(&mut next)?;
                // 预览与提交同一份最终书稿：提交（Document::commit）会统一补非末章
                // 边界换行，预览候选先做同样的边界保护，避免「预览甲乙/丙丁、提交
                // 甲乙\n丙丁」的不一致（严格字数拆章等场景）。protect_boundaries 幂等。
                next.protect_boundaries();
                next.validate_structure()?;
                Ok(next)
            },
            move |v, next, cx| {
                if v.loaded
                    .as_ref()
                    .is_none_or(|l| l.doc.revision() != revision)
                {
                    v.report("文档已变化，已取消旧预览", cx);
                    return;
                }
                v.start_preview(
                    next,
                    "请核对调整前后的章节和正文，删除或重新切分不得自动确认。".into(),
                    vec![],
                    true,
                    cx,
                );
            },
        );
    }
    pub(super) fn split_chapter(&mut self, cx: &mut Context<Self>) {
        let i = self.selected;
        let Ok(n) = self.split_line.read(cx).value().trim().parse::<usize>() else {
            self.report("请输入正文行号", cx);
            return;
        };
        self.chapter_op(
            move |b| {
                let body = &b.chapters[i].body;
                let offset = body
                    .split_inclusive('\n')
                    .take(n.saturating_sub(1))
                    .map(str::len)
                    .sum();
                b.split_at(i, offset)
            },
            cx,
        );
    }
    pub(super) fn rename_chapter(&mut self, cx: &mut Context<Self>) {
        let name = self.rename_field.read(cx).value().to_owned();
        let i = self.selected;
        self.chapter_op(move |b| b.rename(i, &name), cx);
    }
    /// 树编辑：设置选中章层级（0 卷/1 章/2 节），结构预览确认。
    pub(super) fn set_chapter_level(&mut self, level: u8, cx: &mut Context<Self>) {
        let i = self.selected;
        self.chapter_op(move |b| b.set_level(i, level), cx);
    }
    /// 树编辑：在选中章前插入空卷节点（标题取「新章标题」框），结构预览确认。
    pub(super) fn insert_volume(&mut self, cx: &mut Context<Self>) {
        let name = self.rename_field.read(cx).value().to_owned();
        let i = self.selected;
        self.chapter_op(move |b| b.insert_volume(i, &name), cx);
    }
    /// 行内多标题辅助拆分：把本章拼接的明确标题断为独立行后按标题重分本章，
    /// 仅插入换行（无字符损失），生成结构预览供确认；未检测到则提示。
    pub(super) fn split_inline_titles(&mut self, cx: &mut Context<Self>) {
        let i = self.selected;
        self.chapter_op(
            move |b| {
                let c = b
                    .chapters
                    .get(i)
                    .ok_or_else(|| core::Error::Book("章节索引越界".into()))?;
                let mut text = String::new();
                if let Some(h) = &c.heading {
                    text.push_str(h);
                }
                text.push_str(&c.body);
                let broken = heading::break_inline_titles(&text);
                if broken == text {
                    return Err(core::Error::Book("本章未检测到行内多标题".into()));
                }
                let split = OwnedBook::from_text(&broken, &b.title, b.author.as_deref(), None)?;
                b.chapters.splice(i..=i, split.chapters);
                Ok(())
            },
            cx,
        );
    }
    pub(super) fn renumber(&mut self, cx: &mut Context<Self>) {
        let Ok(start) = self.renumber_start.read(cx).value().trim().parse() else {
            self.report("请输入非负整数", cx);
            return;
        };
        let reset = self.reset_volume;
        self.chapter_op(move |b| heading::renumber(b, start, reset), cx);
    }
    pub(super) fn reorder_chapters(&mut self, cx: &mut Context<Self>) {
        // 只按已解析章号稳定重排卷内章/回；卷、序/番外与手工边界不动，正文一个字不改。
        self.chapter_op(
            |b| {
                heading::reorder(b)?;
                Ok(())
            },
            cx,
        );
    }
    /// 删除完全重复章（标题+正文逐字相同）：每组保留首个，其余删除，预览确认。
    pub(super) fn remove_duplicate_chapters(&mut self, cx: &mut Context<Self>) {
        self.chapter_op(
            |b| {
                let groups = heading::duplicate_exact(b);
                let mut remove: Vec<usize> =
                    groups.iter().flat_map(|g| g[1..].iter().copied()).collect();
                if remove.is_empty() {
                    return Err(core::Error::Book("没有完全重复的章节".into()));
                }
                remove.sort_unstable();
                for i in remove.into_iter().rev() {
                    b.chapters.remove(i);
                }
                Ok(())
            },
            cx,
        );
    }
    /// 删除多选章节：逆序移除选中下标，预览确认；拒绝空选与全选（不得删空全书）。
    pub(super) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let remove: Vec<usize> = self.selected_set.iter().copied().collect();
        let count = self.active().map_or(0, |b| b.chapters.len());
        if remove.is_empty() {
            self.report(
                format!("请先在目录中多选章节（{}）", multi_select_hint()),
                cx,
            );
            return;
        }
        if remove.len() >= count {
            self.report("不能删除全部章节", cx);
            return;
        }
        self.chapter_op(
            move |b| {
                for i in remove.into_iter().rev() {
                    b.chapters.remove(i);
                }
                Ok(())
            },
            cx,
        );
    }
    pub(super) fn resplit_pattern(&mut self, cx: &mut Context<Self>) {
        let p = self.chapter_pattern.read(cx).value().trim().to_owned();
        let a = self.chapter_additional.read(cx).value().trim().to_owned();
        self.chapter_op(
            move |b| {
                let text = b.to_text();
                let split = core::chapter::split_with_additional(
                    &text,
                    &b.title,
                    b.author.as_deref(),
                    (!p.is_empty()).then_some(p.as_str()),
                    (!a.is_empty()).then_some(a.as_str()),
                )?;
                *b = OwnedBook::from_book(&split);
                Ok(())
            },
            cx,
        );
    }
    /// 错字/敏感词替换对：仅替换正文，生成预览供逐章确认，不自动提交。
    pub(super) fn apply_review_pairs(&mut self, cx: &mut Context<Self>) {
        self.organize(Action::PairsOnly, cx);
    }
    /// 拼音还原：仅用用户确认词表替换正文中带声调拼音，生成预览逐章确认。
    pub(super) fn apply_pinyin(&mut self, cx: &mut Context<Self>) {
        self.organize(Action::PinyinOnly, cx);
    }
    pub(super) fn resplit_length(&mut self, cx: &mut Context<Self>) {
        let Ok(n) = self.split_size.read(cx).value().trim().parse::<usize>() else {
            self.report("请输入每章字数（正整数）", cx);
            return;
        };
        if n == 0 {
            self.report("每章字数必须大于 0", cx);
            return;
        }
        let mode = match self.split_size_mode {
            1 => core::model::LengthSplitMode::Paragraphs,
            2 => core::model::LengthSplitMode::Sentences,
            3 => core::model::LengthSplitMode::Strict,
            _ => core::model::LengthSplitMode::Lines,
        };
        self.chapter_op(
            move |b| {
                *b = OwnedBook::split_by_length_with_mode(
                    &b.to_text(),
                    &b.title,
                    b.author.as_deref(),
                    n,
                    mode,
                )?;
                Ok(())
            },
            cx,
        );
    }
    /// 在编辑器光标处拆章：先保存草稿，再按光标字节偏移拆分（结构预览确认）。
    pub(super) fn split_at_caret(&mut self, cx: &mut Context<Self>) {
        if !self.edit_mode {
            return;
        }
        if self.editor.read(cx).composing() {
            self.report("请先确认输入法组字", cx);
            return;
        }
        let caret = self.editor.read(cx).caret();
        self.finish_edit(cx);
        if self.edit_mode {
            return; // 保存失败（如组字未完成）
        }
        let i = self.selected;
        self.chapter_op(move |b| b.split_at_cursor(i, caret), cx);
    }
    pub(super) fn sandbox_run(&mut self, cx: &mut Context<Self>) {
        let query = self.search_field.read(cx).value();
        let repl = self.replace_field.read(cx).value();
        let sample = self.sandbox_sample.read(cx).value();
        self.sandbox_out = search_rule(query, Some(repl), self.use_regex)
            .and_then(|rule| rule.compile()?.apply(sample))
            .unwrap_or_else(|e| e.to_string());
        cx.notify();
    }
    /// 打开规则编辑器：id=None 新建；Some(id) 编辑该 ID 的规则（NG-107 稳定
    /// 身份——列表重排/增删不影响目标定位）。
    pub(super) fn open_rule_editor(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        self.rule_editor.edit_id = id;
        self.rule_editor.open = true;
        let (name, pattern, repl, mode, group) =
            match id.and_then(|id| self.rules.rules.iter().find(|r| r.id == id)) {
                Some(r) => (
                    r.name.clone(),
                    r.pattern.clone(),
                    r.replacement.clone().unwrap_or_default(),
                    match &r.replacement {
                        None => 0,
                        Some(s) if s.is_empty() => 2,
                        Some(_) => 1,
                    },
                    r.group.clone(),
                ),
                None => (
                    String::new(),
                    String::new(),
                    String::new(),
                    1,
                    self.rule_editor.group_filter.clone(),
                ),
            };
        self.rule_editor.edit_mode = mode;
        self.rule_editor
            .name
            .update(cx, |f, cx| f.set_value(name, cx));
        self.rule_editor
            .pattern
            .update(cx, |f, cx| f.set_value(pattern, cx));
        self.rule_editor
            .replacement
            .update(cx, |f, cx| f.set_value(repl, cx));
        self.rule_editor
            .group
            .update(cx, |f, cx| f.set_value(group, cx));
        cx.notify();
    }
    pub(super) fn close_rule_editor(&mut self, cx: &mut Context<Self>) {
        self.rule_editor.open = false;
        cx.notify();
    }
    /// 保存当前规则库为命名方案（报告 4.5 多套方案切换）。
    pub(super) fn save_rule_profile(&mut self, cx: &mut Context<Self>) {
        let name = self
            .rule_editor
            .profile_name
            .read(cx)
            .value()
            .trim()
            .to_owned();
        match core::rulelib::save_rule_profile(&name, &self.rules) {
            Ok(()) => {
                self.rule_editor.profiles = core::rulelib::list_rule_profiles();
                self.report(format!("已保存规则方案「{name}」"), cx);
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    /// 切换到已保存方案（保留该方案的启用状态）。
    pub(super) fn load_rule_profile(&mut self, name: String, cx: &mut Context<Self>) {
        match core::rulelib::load_rule_profile(&name) {
            Ok(lib) => {
                self.rules = lib;
                self.rule_page = 0;
                self.rule_editor.conflicts.clear();
                // NG-107：整库替换使旧编辑会话失效——旧目标 ID 已随旧库消失，
                // 保存须另存为新规则而不是覆盖新库的任意条目。
                self.rule_editor.open = false;
                self.rule_editor.edit_id = None;
                self.settings_changed(cx);
                self.report(format!("已切换到规则方案「{name}」"), cx);
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    pub(super) fn delete_rule_profile(&mut self, name: String, cx: &mut Context<Self>) {
        match core::rulelib::delete_rule_profile(&name) {
            Ok(()) => {
                self.rule_editor.profiles = core::rulelib::list_rule_profiles();
                self.report(format!("已删除规则方案「{name}」"), cx);
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    /// 保存规则：先编译校验，失败不入库。新建/修改默认不启用（启用即授权）。
    pub(super) fn save_rule_editor(&mut self, cx: &mut Context<Self>) {
        let name = self.rule_editor.name.read(cx).value().trim().to_owned();
        let pattern = self.rule_editor.pattern.read(cx).value().trim().to_owned();
        let repl = self.rule_editor.replacement.read(cx).value().to_owned();
        if name.is_empty() || pattern.is_empty() {
            self.report("规则名称与匹配表达式不能为空", cx);
            return;
        }
        let replacement = match self.rule_editor.edit_mode {
            0 => None,
            2 => Some(String::new()),
            _ => Some(repl.clone()),
        };
        let rule = match &replacement {
            None => Rule::highlight(&name, &pattern),
            Some(s) if s.is_empty() => Rule::delete(&name, &pattern),
            Some(s) => Rule::replace(&name, &pattern, s),
        };
        if let Err(e) = rule.compile() {
            self.report(e.to_string(), cx);
            return;
        }
        let mut entry = core::rulelib::RuleEntry {
            id: 0,
            name,
            pattern,
            replacement,
            enabled: false,
            legacy: false,
            group: self.rule_editor.group.read(cx).value().trim().to_owned(),
        };
        let mut revoked = false;
        // NG-107：按稳定 ID 定位编辑目标。目标已被删除或规则库被整库替换时
        // 拒绝原位覆盖，另存为新规则并提示——绝不写到下标碰巧指向的其他规则上。
        let lost_target = self.rule_editor.edit_id.is_some()
            && !self
                .rules
                .rules
                .iter()
                .any(|r| r.id == self.rule_editor.edit_id.unwrap_or(0));
        match self
            .rule_editor
            .edit_id
            .and_then(|id| self.rules.rules.iter().position(|r| r.id == id))
        {
            Some(i) => {
                let old = &self.rules.rules[i];
                // P0-04：仅改名/分组保留原授权；表达式或替换内容变化即收回，
                // 防止编辑后的规则继承旧的执行授权。
                let unchanged =
                    old.pattern == entry.pattern && old.replacement == entry.replacement;
                revoked = old.enabled && !unchanged;
                entry.enabled = old.enabled && unchanged;
                entry.legacy = old.legacy;
                entry.id = old.id;
                self.rules.rules[i] = entry;
            }
            _ => {
                entry.id = core::rulelib::fresh_rule_id();
                self.rules.rules.push(entry);
                self.rule_page = (self.rules.rules.len() - 1) / 8;
            }
        }
        self.rule_editor.open = false;
        self.settings_changed(cx);
        self.report(
            if revoked {
                "规则内容已修改，原启用授权已收回，请复核后重新启用"
            } else if lost_target {
                "原规则已不存在（规则库已被替换），已另存为新规则"
            } else {
                "规则已保存；启用后才会参与整理"
            },
            cx,
        );
    }
    pub(super) fn delete_rule(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.rules.rules.len() {
            return;
        }
        let name = self.rules.rules.remove(i).name;
        self.rule_page = self
            .rule_page
            .min(self.rules.rules.len().saturating_sub(1) / 8);
        self.settings_changed(cx);
        self.report(format!("已删除规则「{name}」（未修改正文）"), cx);
    }
    pub(super) fn duplicate_rule(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(mut copy) = self.rules.rules.get(i).cloned() else {
            return;
        };
        copy.name = format!("{} 副本", copy.name);
        copy.enabled = false;
        // NG-107：副本换新 ID——与原规则身份不同，编辑会话不会互相错认。
        copy.id = core::rulelib::fresh_rule_id();
        self.rules.rules.insert(i + 1, copy);
        self.settings_changed(cx);
        self.report("已复制规则（副本默认关闭）", cx);
    }
    /// 调整执行顺序：匹配冲突时排在前面的规则优先。
    pub(super) fn move_rule(&mut self, i: usize, up: bool, cx: &mut Context<Self>) {
        let len = self.rules.rules.len();
        let j = if up {
            i.checked_sub(1)
        } else if i + 1 < len {
            Some(i + 1)
        } else {
            None
        };
        let Some(j) = j else { return };
        self.rules.rules.swap(i, j);
        self.settings_changed(cx);
        cx.notify();
    }
    /// 冲突检查：用当前启用规则对本书做只读流水线预览，
    /// 报告每条规则与哪些规则发生匹配冲突（排在前面的规则优先）。
    pub(super) fn check_rule_conflicts(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let snapshot = l.doc.snapshot();
        let rules = self.rules.clone();
        self.work(
            "检查规则冲突…",
            cx,
            move || {
                // 流水线只含启用规则：建立流水线序号 -> 规则库下标映射。
                let enabled: Vec<usize> = rules
                    .rules
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.enabled)
                    .map(|(i, _)| i)
                    .collect();
                let (pipe, errors) = rules.to_pipeline();
                if !errors.is_empty() {
                    return Err(core::Error::Book(format!(
                        "规则编译失败：{}",
                        errors.join("；")
                    )));
                }
                let text = snapshot.to_text();
                let preview = pipe.preview(&text)?;
                let candidates = preview.candidates();
                let lib_index = |c: &core::rules::pipeline::Candidate<'_>| match c.source {
                    core::rules::pipeline::CandidateSource::Regex { index, .. } => {
                        enabled.get(index).copied()
                    }
                    _ => None,
                };
                let mut map: std::collections::BTreeMap<usize, Vec<usize>> =
                    std::collections::BTreeMap::new();
                for c in candidates {
                    if let Some(winner) = c.conflict_with {
                        if let (Some(loser), Some(win)) =
                            (lib_index(c), candidates.get(winner).and_then(lib_index))
                        {
                            let entry = map.entry(loser).or_default();
                            if !entry.contains(&win) {
                                entry.push(win);
                            }
                        }
                    }
                }
                Ok(map)
            },
            |v, map, cx| {
                let n = map.len();
                v.rule_editor.conflicts = map;
                v.report(
                    format!("冲突检查完成：{n} 条规则存在匹配冲突（详见规则卡片）"),
                    cx,
                );
            },
        );
    }
    /// 单条规则试跑沙盒样本。
    pub(super) fn sandbox_run_rule(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.rules.rules.get(i) else {
            return;
        };
        let sample = self.sandbox_sample.read(cx).value();
        self.sandbox_out = entry
            .to_rule()
            .compile()
            .and_then(|r| r.apply(sample))
            .unwrap_or_else(|e| e.to_string());
        cx.notify();
    }
    /// 单条规则在当前书稿上的命中数与首处示例（只读，不改正文）。
    pub(super) fn rule_hits_on_book(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.rules.rules.get(i).cloned() else {
            return;
        };
        let name = entry.name.clone();
        let Some(l) = &self.loaded else {
            return;
        };
        let book = l.doc.snapshot();
        self.work(
            "统计规则命中…",
            cx,
            move || {
                // 与正式执行同一口径：普通规则按含标题全文正则匹配计；内置结构预设
                // （删除空白行/空行整理）按实际执行语义计，避免卡片 0 命中却被执行。
                let n = core::workflow::rule_execution_hits(&book, &entry)?;
                let text = book.to_text();
                let first = entry
                    .to_rule()
                    .compile()?
                    .find_ranges(&text)?
                    .first()
                    .map(|r| {
                        let ls = text[..r.start].rfind('\n').map(|p| p + 1).unwrap_or(0);
                        let le = text[r.end..]
                            .find('\n')
                            .map(|p| r.end + p)
                            .unwrap_or(text.len());
                        text[ls..le].trim().to_owned()
                    });
                Ok((n, first))
            },
            move |v, (n, first), cx| {
                v.sandbox_out = format!(
                    "「{name}」命中 {n} 处{}",
                    first.map(|s| format!("；首处：{s}")).unwrap_or_default()
                );
                cx.notify();
            },
        );
    }
    /// 查询/正则开关变化即作废旧命中，避免显示过期命中数。
    pub(super) fn invalidate_search(&mut self) {
        self.search.invalidate();
    }
    pub(super) fn find(&mut self, cx: &mut Context<Self>) {
        self.find_inner(None, cx);
    }
    /// NG-049/069：`resume_after` 指定重查后停靠的位置锚点（章下标, 实际插入区间），
    /// 选取插入结束位置之后的第一处命中。替换当前后以「替换结束位置」为锚点，
    /// 即使替换文本仍含查找词也继续向后，不反复替换同一处。插入区间记入
    /// `replace_frontier`：末处替换重新引入查询词时停止替换（NG-102）。
    fn find_inner(
        &mut self,
        resume_after: Option<(usize, std::ops::Range<usize>)>,
        cx: &mut Context<Self>,
    ) {
        // 查找前先落当前章草稿，保证命中基于最新正文（P0-02）；组字中拒绝。
        if self.edit_mode {
            self.select(self.selected, cx);
            if self.edit_mode {
                return;
            }
        }
        self.invalidate_search();
        let r = search_rule(self.search_field.read(cx).value(), None, self.use_regex);
        let Some(l) = &self.loaded else {
            return;
        };
        let book = l.doc.snapshot();
        let revision = l.doc.revision();
        // P0-01：范围在核心查找层生效，不再全书搜索后过滤。
        let scope = if self.search.current_only {
            core::search::SearchScope::Chapter(self.selected)
        } else {
            core::search::SearchScope::All
        };
        self.work(
            "查找中…",
            cx,
            move || {
                let rule = r?.compile()?;
                core::search::find_scoped(&book, &rule, &scope)
            },
            move |v, matches, cx| {
                // P0-02：命中绑定查找时的文档修订，修订变化即视为过期。
                v.search.revision = Some(revision);
                // NG-102：记录本次替换实际插入区间，供替换当前判断是否停在末处。
                v.search.replace_frontier =
                    resume_after.as_ref().map(|(ch, r)| (*ch, r.start, r.end));
                v.search.match_count = Some(matches.len());
                v.search.matches = matches;
                if v.search.matches.is_empty() {
                    v.report("未找到匹配", cx);
                    return;
                }
                let index = match resume_after {
                    Some((ch, range)) => {
                        // NG-135（三轮）：定位即排除刚替换插入区间内的命中（含
                        // 零宽幻影命中）——界面显示的就是下一次替换的目标，
                        // 「替换当前」不再在点击内临时改道。
                        let at_inserted = |m: &core::search::SearchMatch| {
                            m.chapter == ch
                                && m.range.start >= range.start
                                && m.range.start <= range.end
                                && (m.range.start < range.end || m.range.is_empty())
                        };
                        match v.search.matches.iter().position(|m| {
                            (m.chapter, m.range.start) >= (ch, range.end) && !at_inserted(m)
                        }) {
                            Some(i) => i,
                            None => {
                                // NG-085：锚点之后无命中，停在最后一处并提示，不回绕首处。
                                // NG-148（四轮）：置穷尽态——末次下标可能指向锚点
                                // 之前的旧命中（「已到最后一处」提示会被 jump 的
                                // 定位状态覆盖），穷尽态下「替换当前」拒绝执行，
                                // 防止回绕历史位置重复插入（混合零宽实测）。
                                v.report("已到最后一处匹配，替换完成", cx);
                                v.search.exhausted = true;
                                v.search.matches.len().saturating_sub(1)
                            }
                        }
                    }
                    None => 0,
                };
                v.jump_to_match(index, cx);
                // NG-123（二轮）：本次定位来自查找/替换后的自动续查（程序定位），
                // jump_to_match 置位的用户焦点在此复位（单一复位点）——用户手动
                // 定位的命中「替换当前」只提示跳过（NG-123），自动定位的即显示
                // 即目标（NG-135）。
                v.search.user_focus = false;
            },
        );
    }
    /// 跳到第 i 处命中：选中所在章、滚动到命中行附近并更新状态栏。
    /// P0-02：坐标必须仍在当前文档修订内有效，否则作废并提示重新查找。
    fn jump_to_match(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(m) = self.search.matches.get(i) else {
            return;
        };
        let valid = self.loaded.as_ref().is_some_and(|l| {
            self.search.revision == Some(l.doc.revision())
                && l.doc.book().chapters.get(m.chapter).is_some_and(|c| {
                    m.range.start <= m.range.end
                        && m.range.end <= c.body.len()
                        && c.body.is_char_boundary(m.range.start)
                        && c.body.is_char_boundary(m.range.end)
                })
        });
        if !valid {
            self.invalidate_search();
            self.report("正文已修改，查找结果已过期，请重新查找", cx);
            return;
        }
        let (chapter, start) = (m.chapter, m.range.start);
        let total = self.search.matches.len();
        self.search.index = i;
        self.search.page = i / 8;
        // NG-123（二轮）：用户手动定位命中——后续「替换当前」只针对此命中。
        self.search.user_focus = true;
        self.select(chapter, cx);
        // 按命中前行数定位；近似落地后由布局精确校正（§6.1）。
        if let Some(book) = self.active() {
            if let Some(c) = book.chapters.get(chapter) {
                if start <= c.body.len() && c.body.is_char_boundary(start) {
                    let line = c.body[..start].matches('\n').count();
                    self.scroll_reading_to_line(line);
                }
            }
        }
        self.report(
            format!("第 {}/{total} 处 · 第 {} 章", i + 1, chapter + 1),
            cx,
        );
    }
    pub(super) fn next_match(&mut self, cx: &mut Context<Self>) {
        if self.search.matches.is_empty() {
            return;
        }
        // NG-148（四轮）：用户导航重建定位（脱离穷尽态）。
        self.search.exhausted = false;
        let n = (self.search.index + 1) % self.search.matches.len();
        self.jump_to_match(n, cx);
    }
    pub(super) fn prev_match(&mut self, cx: &mut Context<Self>) {
        if self.search.matches.is_empty() {
            return;
        }
        // NG-148（四轮）：用户导航重建定位（脱离穷尽态）。
        self.search.exhausted = false;
        let n = (self.search.index + self.search.matches.len() - 1) % self.search.matches.len();
        self.jump_to_match(n, cx);
    }
    pub(super) fn jump_to_match_index(&mut self, i: usize, cx: &mut Context<Self>) {
        // NG-148（四轮）：用户导航重建定位（脱离穷尽态）。
        self.search.exhausted = false;
        self.jump_to_match(i, cx);
    }
    /// 选区内替换（报告 4.1）：仅对编辑器当前选中文本应用查找→替换。
    /// NG-109/D02：与全部替换/单处替换同一结构保护口径——保护区按整章草稿
    /// 全文坐标计算（只扫选区子串无法判断 `a.png` 是否在图片引用内），命中
    /// 必须完全落在选区内且不与图片路径/URL/HTML 重叠。仍走编辑器草稿一次
    /// 性替换（单步撤销，不提交 Document）。
    pub(super) fn replace_selection(&mut self, cx: &mut Context<Self>) {
        if !self.edit_mode {
            self.report("请先进入章内编辑并选中要替换的文本", cx);
            return;
        }
        let sel = self.editor.read(cx).selection_text();
        if sel.is_empty() {
            self.report("请先在正文中选中要替换的文本", cx);
            return;
        }
        let r = search_rule(
            self.search_field.read(cx).value(),
            Some(self.replace_field.read(cx).value()),
            self.use_regex,
        );
        let result = {
            let e = self.editor.read(cx);
            r.and_then(|rule| rule.compile()).and_then(|rule| {
                core::search::replace_in_selection(e.value(), &rule, e.selection_range())
            })
        };
        match result {
            Ok(rep) if rep.count > 0 => {
                let text = rep.text;
                self.editor
                    .update(cx, |e, cx| e.replace_selection_with(&text, cx));
                self.report(
                    format!("已替换选区 {} 处（可撤销；受保护结构已跳过）", rep.count),
                    cx,
                );
            }
            Ok(_) => self.report("选区内无可替换命中（受保护结构内的命中已跳过）", cx),
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    /// 替换当前命中（与全部替换同一模板语义），提交后刷新命中并停在下一处。
    /// NG-135（三轮）：**修改目标必须与当前界面展示的目标一致**——自动续查
    /// 的定位已在 find_inner 排除刚替换插入区间内的幻影命中（显示即目标），
    /// 本函数绝不在点击内临时改道修改另一处。
    pub(super) fn replace_current(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        // NG-148（四轮）：穷尽态拒绝替换——查找会话已到末尾，防止回绕锚点
        // 之前的旧命中重复插入；用户导航/重新查找后重建定位方可继续。
        if self.search.exhausted {
            self.report("替换已完成；如需继续请按 F3/上下处导航或重新查找", cx);
            return;
        }
        let Some(m) = self.search.matches.get(self.search.index).cloned() else {
            return;
        };
        // NG-102：当前命中落在最近一次替换实际插入的区间内（末处替换重新引入查询词）
        // 时跳过，避免对刚插入的内容反复展开；区间之前的真实命中仍可正常替换。
        // 零宽命中（前瞻/后顾/行首尾）停在插入结束边界时同样跳过——再替换会在同一
        // 逻辑位置不断插入文本无限扩写；区间之后真正的 consuming 命中仍可继续。
        if let Some((ch, start, end)) = self.search.replace_frontier {
            let at_frontier = |m: &core::search::SearchMatch| {
                m.chapter == ch
                    && m.range.start >= start
                    && m.range.start <= end
                    && (m.range.start < end || m.range.is_empty())
            };
            if at_frontier(&m) {
                // NG-123（二轮）：用户手动定位的命中不得被自动改道——提示跳过，
                // 绝不无提示修改另一处正文（审查实测：选中第 1 章命中却改了第 2 章）。
                if self.search.user_focus {
                    self.report(
                        "当前命中位于刚替换插入的内容内，为避免反复展开已跳过；如需继续请重新查找或选择后续命中",
                        cx,
                    );
                    return;
                }
                // NG-135（三轮）：程序自动路径同样**不在点击内改道**——只定位
                // 显示下一处非幻影命中（由用户确认后再次点击替换），无后续才
                // 报完成。find_inner 的自动定位已排除插入区间命中，此为防御层。
                let next = self
                    .search
                    .matches
                    .iter()
                    .enumerate()
                    .skip(self.search.index + 1)
                    .find(|(_, mm)| !at_frontier(mm))
                    .map(|(i, _)| i);
                match next {
                    Some(i) => {
                        self.jump_to_match(i, cx);
                        self.report("已跳过刚替换的位置，定位到下一处", cx);
                    }
                    None => {
                        self.report("已到最后一处匹配，替换完成", cx);
                    }
                }
                // 幻影命中不替换：本轮只定位/报完成，绝不在点击内改道修改。
                return;
            }
        }
        let r = search_rule(
            self.search_field.read(cx).value(),
            Some(self.replace_field.read(cx).value()),
            self.use_regex,
        );
        let Some(l) = &self.loaded else {
            return;
        };
        let snapshot = l.doc.snapshot();
        let revision = l.doc.revision();
        let chapter = m.chapter;
        self.work(
            "替换中…",
            cx,
            move || {
                let rule = r?.compile()?;
                // NG-085：返回实际插入文本区间（模板展开后真实长度）。
                core::search::replace_match_located(&snapshot, &rule, m.chapter, m.range.clone())
            },
            move |v, (next, inserted), cx| {
                let Some(l) = &mut v.loaded else { return };
                if l.doc.revision() != revision {
                    v.report("文档已变化，未提交旧快照", cx);
                    return;
                }
                match l.doc.commit(revision, next) {
                    Ok(true) => {
                        v.committed("已替换当前命中", cx);
                        // NG-069/085：以实际插入区间为锚点继续向后查找（NG-102 末处停止）。
                        v.find_inner(Some((chapter, inserted)), cx);
                    }
                    Ok(false) => v.report("替换结果与原文相同", cx),
                    Err(e) => v.report(e.to_string(), cx),
                }
            },
        );
    }
    /// 查找结果区：当前命中摘录 + 导航/替换 + 分页命中清单（点击跳转）。
    pub(super) fn search_results(&self, cx: &Context<Self>) -> gpui::Div {
        let total = self.search.matches.len();
        let mut col = div().flex().flex_col().gap_2().w_full();
        if let Some(m) = self.search.matches.get(self.search.index) {
            col = col
                .child(note(format!(
                    "第 {}/{total} 处 · 第 {} 章",
                    self.search.index + 1,
                    m.chapter + 1
                )))
                .child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(rgb(0xfaf2de))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .whitespace_normal()
                        .child(m.excerpt.clone()),
                );
        }
        col = col.child(
            row()
                .child(button(cx, "上一处", total > 0, Self::prev_match))
                .child(button(cx, "下一处", total > 0, Self::next_match))
                .child(button(
                    cx,
                    "替换当前",
                    total > 0 && self.idle(),
                    Self::replace_current,
                )),
        );
        let (bar, range) = pager(cx, "search", total, self.search.page, |v, n| {
            v.search.page = n
        });
        col = col.child(bar).children(range.map(|i| {
            let m = &self.search.matches[i];
            let title = self
                .active()
                .and_then(|b| b.chapters.get(m.chapter))
                .map(|c| c.title.clone())
                .unwrap_or_default();
            let item = note(format!("{} · {}", title, m.excerpt))
                .p_2()
                .rounded_md()
                .w_full()
                .bg(rgb(if i == self.search.index {
                    0xe1f0ea
                } else {
                    0xf4f6f5
                }));
            clickable(cx, ("match", i), item, true, move |v, cx| {
                v.jump_to_match_index(i, cx)
            })
        }));
        col
    }
    pub(super) fn replace_all(&mut self, cx: &mut Context<Self>) {
        let r = search_rule(
            self.search_field.read(cx).value(),
            Some(self.replace_field.read(cx).value()),
            self.use_regex,
        );
        // P0-01：替换范围与查找一致（全书正文 / 仅当前章），只改正文不碰标题；
        // 预览逐章列出影响章与替换处数。
        let current_only = self.search.current_only;
        let current = self.selected;
        self.preview_job(
            move |b| {
                let rule = r?.compile()?;
                let scope = if current_only {
                    core::search::SearchScope::Chapter(current)
                } else {
                    core::search::SearchScope::All
                };
                let (next, stats) = core::search::replace_scoped(&b, &rule, &scope)?;
                let total: usize = stats.iter().map(|s| s.count).sum();
                let scope_label = if current_only {
                    format!("仅第 {} 章", current + 1)
                } else {
                    "全书正文".into()
                };
                let summary = format!(
                    "{scope_label}替换 {total} 处 · 影响 {} 章（标题不参与）",
                    stats.len()
                );
                let examples = stats
                    .iter()
                    .take(16)
                    .map(|s| format!("第 {} 章「{}」· {} 处", s.chapter + 1, s.title, s.count))
                    .collect();
                Ok((next, summary, examples))
            },
            cx,
        );
    }
    pub(super) fn review_scan(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let book = l.doc.snapshot();
        let terms = self.processing.review_terms.clone();
        self.work(
            "词典扫描中…",
            cx,
            move || core::review::term_hits(&book, &terms),
            |v, hits, cx| {
                let n = hits.len();
                v.processing.review_count = Some(n);
                v.processing.term_hits = hits;
                v.processing.term_hit_page = 0;
                v.report(format!("审阅命中 {n} 处，可逐条跳转（未改正文）"), cx);
            },
        );
    }
    pub(super) fn proof_preview(&mut self, cx: &mut Context<Self>) {
        self.organize(Action::PlanOnly, cx);
    }
    /// 应用命名方案预设：完整制作方案（报告 5.1）——同时设置排版方案、
    /// 电子书样式与输出格式，并触发自动保存。Kindle成书额外检查 Calibre。
    pub(super) fn apply_preset(&mut self, name: &'static str, cx: &mut Context<Self>) {
        if let Some(plan) = core::automation::preset_plan(name) {
            self.plan = plan;
            // 向导中视为已完成「选择整理方案」（报告 §6.3）。
            if self.wizard_active {
                self.wizard_plan_chosen = true;
            }
            if let Some(theme) = core::automation::preset_theme(name) {
                self.export.theme = theme;
            }
            self.export.format = if core::automation::preset_kindle(name) {
                Format::Mobi
            } else {
                Format::Epub
            };
            if name == "Kindle成书" {
                let status = self.converter_status(cx);
                self.settings_changed(cx);
                self.report(
                    format!("已切换到「Kindle成书」：智能整理 + EPUB/MOBI 输出。{status}"),
                    cx,
                );
                return;
            }
            self.settings_changed(cx);
            self.report(format!("已切换到「{name}」方案（含样式与输出格式）"), cx);
        }
    }
    pub(super) fn auto_preview(&mut self, cx: &mut Context<Self>) {
        self.organize(Action::Preview, cx);
    }
    pub(super) fn auto_organize(&mut self, cx: &mut Context<Self>) {
        self.organize(Action::Apply, cx);
    }
    pub(super) fn auto_export(&mut self, cx: &mut Context<Self>) {
        if let Some(dir) = self.output_dir() {
            self.organize(Action::Export(dir), cx);
        } else {
            self.report("请在导出页选择输出目录", cx);
        }
    }
    pub(super) fn authorized_pairs(&self) -> Vec<(String, String)> {
        if self.processing.pairs_enabled {
            self.processing.review_pairs.clone()
        } else {
            Vec::new()
        }
    }
    pub(super) fn authorized_pinyin(&self) -> Vec<(String, String)> {
        if self.processing.pinyin_enabled {
            self.processing.pinyin_pairs.clone()
        } else {
            Vec::new()
        }
    }
    fn organize(&mut self, action: Action, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        // 刚以相同方案整理过的书稿再次整理/导出：用户自定义规则不一定幂等
        // （甲→甲乙 会变成 甲乙乙），先征求确认，不默默重复执行。
        if matches!(action, Action::Apply | Action::Export(_)) && self.matches_last_organize() {
            self.rerun_prompt = Some(action);
            self.report("书稿刚执行过相同整理方案，请选择是否重新整理", cx);
            return;
        }
        // NG-029：「整理并导出」先整理出候选书稿，再对**候选**做制作前检查，
        // 确认后发布同一份候选（避免检查原稿却发布整理稿）。
        self.organize_inner(action, cx);
    }
    /// 当前文档修订与配置是否与最近一次成功提交的整理完全一致。
    pub(super) fn matches_last_organize(&self) -> bool {
        let Some(l) = &self.loaded else {
            return false;
        };
        self.last_organize.as_ref().is_some_and(|r| {
            r.matches(
                &l.doc,
                &self.plan,
                &self.rules,
                &self.authorized_pairs(),
                &self.authorized_pinyin(),
            )
        })
    }
    /// 确认重新整理：绕过重复执行防护，按当前方案再执行一次。
    pub(super) fn confirm_rerun(&mut self, cx: &mut Context<Self>) {
        if let Some(action) = self.rerun_prompt.take() {
            self.organize_inner(action, cx);
        }
    }
    /// 不再整理，只把当前已确认书稿制作成电子书（导出页同一语义）。
    pub(super) fn export_without_reorganize(&mut self, cx: &mut Context<Self>) {
        if let Some(Action::Export(dir)) = self.rerun_prompt.take() {
            self.pending_organize_export = None;
            self.export_candidate = None;
            self.preflight_export(dir, cx);
        }
    }
    /// 按需扫描插图资源清单（后台 IO），供书籍面板展示与导出前核对。
    pub(super) fn scan_image_list(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let snapshot = l.doc.snapshot();
        let base = self.image_base();
        self.work(
            "扫描插图资源…",
            cx,
            move || {
                Ok(core::epub::image_inventory(
                    &snapshot.as_book(),
                    base.as_deref(),
                ))
            },
            |v, list, cx| {
                let missing = list.iter().filter(|(_, ok)| !ok).count();
                v.image_list = list;
                v.report(
                    format!(
                        "插图清单：{} 个引用，{missing} 个无法嵌入",
                        v.image_list.len()
                    ),
                    cx,
                );
            },
        );
    }
    /// 制作前统一检查：阻断错误拒绝继续，风险项需用户确认，普通提醒直接放行。
    /// NG-029：存在整理候选时对**候选书稿**检查（整理可能新增空章/重号/插图变化），
    /// 否则对当前已确认书稿检查。
    pub(super) fn preflight_export(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let risky_rules = self
            .rules
            .rules
            .iter()
            .filter(|r| r.enabled && r.replacement.as_deref() == Some(""))
            .count()
            + usize::from(self.rules.literals_enabled && !self.rules.literals.is_empty());
        let font_missing = self.export.embed_font && self.export.font_bytes.is_none();
        let (snapshot, formats, converter, epub_version, check_dir) =
            if let Some(c) = &self.export_candidate {
                (
                    std::sync::Arc::new(c.outcome.book.clone()),
                    c.formats.clone(),
                    c.converter.clone(),
                    c.options.version,
                    c.dir.clone(),
                )
            } else {
                let Some(l) = &self.loaded else {
                    return;
                };
                (
                    l.doc.snapshot(),
                    self.export.format.kinds().to_vec(),
                    self.converter_path(cx),
                    self.export.epub_version,
                    dir.clone(),
                )
            };
        let base = self.image_base();
        self.work(
            "制作前检查…",
            cx,
            move || {
                let book = (*snapshot).clone();
                // 空章/重号/插图缺失等由核心从快照实时计算，
                // 不依赖可能过期的界面统计（P1-07，与 CLI/批处理同一实现）。
                Ok(core::service::preflight(core::service::PreflightInput {
                    book: &book,
                    image_base: base.as_deref(),
                    dir: &check_dir,
                    formats: &formats,
                    converter: converter.as_deref(),
                    epub_version,
                    font_missing,
                    risky_rules,
                }))
            },
            move |v, lines, cx| {
                let check = ExportCheck { dir, lines };
                if check.blocked() {
                    v.export.check = Some(check);
                    v.report("制作前检查发现阻断问题，请先修复", cx);
                } else if check.lines.iter().any(|(lv, _)| *lv == 1) {
                    v.export.check = Some(check);
                    v.report("制作前检查有风险项，请确认后继续", cx);
                } else {
                    v.finish_preflight(check.dir, cx);
                }
            },
        );
    }
    /// 制作前检查放行后：有整理候选则发布同一份候选，否则直接出版当前书稿。
    fn finish_preflight(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.export_candidate.is_some() {
            self.finalize_export(cx);
        } else {
            self.export_to(dir, cx);
        }
    }
    /// NG-029：发布已检查的整理候选并提交（与整理提交同一事务语义）。
    fn finalize_export(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.export_candidate.take() else {
            return;
        };
        self.work(
            "制作电子书…",
            cx,
            move || {
                c.outcome
                    .publish(&c.dir, &c.formats, c.converter.as_deref(), &c.options)?;
                Ok(c)
            },
            move |v, c, cx| {
                let summary = format!("已导出：{}\n{}", c.dir.display(), c.summary);
                let output = Some(c.dir.clone());
                v.commit_organized(
                    c.outcome,
                    c.record,
                    summary,
                    output,
                    c.revision,
                    "整理并导出",
                    cx,
                );
            },
        );
    }
    /// 整理结果提交（自动整理 / 整理并导出共用）：绑定修订、记录历史与最近整理戳。
    #[allow(clippy::too_many_arguments)]
    fn commit_organized(
        &mut self,
        result: core::workflow::Outcome,
        record: OrganizeRecord,
        summary: String,
        output: Option<PathBuf>,
        revision: u64,
        action_label: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(l) = &mut self.loaded else {
            return;
        };
        if l.doc.revision() != revision {
            self.report("文档已变化，未提交旧快照", cx);
            return;
        }
        // NG-133（三轮）：结构损坏的整理结果不得提交进权威 Document——旧实现
        // 提示异常后仍直接污染书稿，用户随后「仅导出当前书稿」会用默认空方案
        // 绕过 publish 门禁产出无图成品。修正规则/词对后重试。
        if result.report.structure_violations > 0 {
            self.report(
                format!(
                    "结构校验未通过：图片/链接结构变化 {} 处，已拒绝提交；请修正规则/词对后重试",
                    result.report.structure_violations
                ),
                cx,
            );
            return;
        }
        let lines = result.report.detail_lines();
        if let Some(dir) = &output {
            self.export.last_epub = Some(dir.join("book.epub"));
        }
        self.panel = Panel::Proof;
        match l.doc.commit(revision, result.book) {
            Ok(true) => {
                let mut rec = record;
                rec.revision = l.doc.revision();
                rec.detail = summary.clone();
                self.last_organize = Some(rec);
                self.last_result = Some(OrganizeResult {
                    lines,
                    output,
                    revision: l.doc.revision(),
                    committed: true,
                });
                self.record_processing(action_label, &summary);
                self.committed(&summary, cx);
            }
            Ok(false) => {
                // 正文无需修改也展示本次结果；文档与配置均未变，同样记入
                // last_organize，重复执行仍受防护（NG-009）。
                let mut rec = record;
                rec.detail = summary.clone();
                self.last_organize = Some(rec);
                self.last_result = Some(OrganizeResult {
                    lines,
                    output,
                    revision: l.doc.revision(),
                    committed: false,
                });
                self.report(summary, cx);
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    pub(super) fn confirm_export_check(&mut self, cx: &mut Context<Self>) {
        if let Some(check) = self.export.check.take() {
            if !check.blocked() {
                self.finish_preflight(check.dir, cx);
            }
        }
    }
    pub(super) fn cancel_export_check(&mut self, cx: &mut Context<Self>) {
        self.pending_organize_export = None;
        self.export_candidate = None;
        if self.export.check.take().is_some() {
            self.report("已返回，可修改后重新制作", cx);
        }
    }
    pub(super) fn export_check_panel(
        &self,
        check: &ExportCheck,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut col = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("制作前检查"),
            )
            .child(note(format!("输出目录：{}", check.dir.display())));
        for (lv, text) in &check.lines {
            let (mark, color) = match lv {
                0 => ("✓", MUTED),
                1 => ("⚠", 0x975412),
                _ => ("✗", 0xa33822),
            };
            col = col.child(note(format!("{mark} {text}")).text_color(rgb(color)));
        }
        col.child(action(
            cx,
            "继续制作",
            !check.blocked(),
            Self::confirm_export_check,
        ))
        .child(secondary_action(
            cx,
            "返回修改",
            true,
            Self::cancel_export_check,
        ))
    }
    pub(super) fn cancel_rerun(&mut self, cx: &mut Context<Self>) {
        if self.rerun_prompt.take().is_some() {
            self.report("已取消，书稿未修改", cx);
        }
    }
    pub(super) fn rerun_panel(&self, cx: &mut Context<Self>) -> gpui::Div {
        let export = matches!(self.rerun_prompt, Some(Action::Export(_)));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("重新整理确认"),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(rgb(MUTED))
                    .child(if export {
                        "书稿刚执行过相同的整理方案。自定义规则不一定幂等（如 甲→甲乙 再次执行会变成 甲乙乙）。重新整理并导出会再执行一遍全部规则；也可以只导出当前已确认的书稿。"
                    } else {
                        "书稿刚执行过相同的整理方案。自定义规则不一定幂等（如 甲→甲乙 再次执行会变成 甲乙乙）。确定要再执行一遍吗？"
                    }),
            )
            .child(action(cx, "重新整理", true, Self::confirm_rerun))
            .when(export, |d| {
                d.child(secondary_action(
                    cx,
                    "仅导出当前书稿",
                    true,
                    Self::export_without_reorganize,
                ))
            })
            .child(secondary_action(cx, "取消", true, Self::cancel_rerun))
    }
    fn organize_inner(&mut self, action: Action, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(l) = &self.loaded else { return };
        let snapshot = l.doc.snapshot();
        let revision = l.doc.revision();
        let preview = !matches!(action, Action::Apply | Action::Export(_));
        let action_label = match &action {
            Action::Apply => "自动整理",
            Action::Export(_) => "整理并导出",
            Action::Preview => "整理预览",
            Action::PlanOnly => "排版预览",
            Action::RulesOnly => "规则预览",
            Action::PairsOnly => "词对预览",
            Action::PinyinOnly => "拼音预览",
        };
        let (plan, rules, pairs) = match action {
            Action::PlanOnly => (self.plan.clone(), RuleLibrary::default(), Vec::new()),
            Action::RulesOnly => (Plan::default(), self.rules.clone(), Vec::new()),
            Action::PairsOnly => (
                Plan::default(),
                RuleLibrary::default(),
                self.processing.review_pairs.clone(),
            ),
            Action::PinyinOnly => (Plan::default(), RuleLibrary::default(), Vec::new()),
            _ => (
                self.plan.clone(),
                self.rules.clone(),
                self.authorized_pairs(),
            ),
        };
        let pinyin = match action {
            Action::PinyinOnly => self.processing.pinyin_pairs.clone(),
            Action::Preview | Action::Apply | Action::Export(_) => self.authorized_pinyin(),
            _ => Vec::new(),
        };
        let export = match action {
            Action::Export(path) => {
                Some((path, self.export.format.kinds(), self.export_options(cx)))
            }
            _ => None,
        };
        // 本次实际执行的配置：成功提交后记入 last_organize，供重复执行防护。
        let record = OrganizeRecord {
            revision,
            fingerprint: core::service::organize_fingerprint(&plan, &rules, &pairs, &pinyin),
            at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            detail: String::new(),
        };
        let converter = self.converter_path(cx);
        self.work(
            "按当前方案整理中…",
            cx,
            move || {
                let book = (*snapshot).clone();
                let result = core::service::process(
                    &core::service::ProcessingRequest::new(plan, rules, pairs, pinyin),
                    book,
                )?;
                let mut summary = result.report.summary();
                if !result.report.rules.is_empty() {
                    summary.push_str(&format!("；{}", result.report.rules));
                }
                // NG-029：整理并导出先只算候选，不立即发布；待对候选检查后再发布。
                let export_params = export.map(|(path, formats, options)| {
                    (path, formats.to_vec(), options, converter.clone())
                });
                Ok((result, summary, export_params))
            },
            move |v, (result, summary, export_params), cx| {
                let Some(l) = &v.loaded else { return };
                if l.doc.revision() != revision {
                    v.report("文档已变化，未提交旧快照", cx);
                    return;
                }
                // 预览/导出/提交同一份最终书稿：提交（Document::commit）会补非末章
                // 边界换行，候选先做同样保护，避免无变换候选预览≠提交（changed=true）。
                let mut result = result;
                result.book.protect_boundaries();
                if preview {
                    let structural = result.report.formatting.moved != 0;
                    v.start_preview(result.book, summary, result.examples, structural, cx);
                    if let Some(p) = &mut v.preview {
                        p.organize = Some(record);
                    }
                    return;
                }
                if let Some((dir, formats, options, converter)) = export_params {
                    // 持有候选，对候选做制作前检查；确认后发布同一份（NG-029）。
                    v.export_candidate = Some(ExportCandidate {
                        outcome: result,
                        dir: dir.clone(),
                        formats,
                        options,
                        converter,
                        record,
                        revision,
                        summary,
                    });
                    v.preflight_export(dir, cx);
                    return;
                }
                v.commit_organized(result, record, summary, None, revision, action_label, cx);
            },
        );
    }
    pub(super) fn rule_preview(&mut self, cx: &mut Context<Self>) {
        self.organize(Action::RulesOnly, cx);
    }
}

/// 全书统计快照（纯函数）。供 refresh 后台计算，避免阻塞 UI；可无头单测。
pub(crate) struct BookStats {
    pub issues: Vec<heading::Issue>,
    pub chapter_chars: Vec<usize>,
    pub flagged: std::collections::BTreeSet<usize>,
    pub stats: String,
}

/// 复现 refresh 的全书重负载：告警分析、逐章非空白字数、字符/汉字/行计数、标记集合。
/// 只读克隆快照，不触碰正式文档，故无修订冲突。
pub(crate) fn compute_stats(book: &OwnedBook) -> BookStats {
    let count = book.chapters.len();
    let issues = heading::analyze(book);
    let mut chapter_chars = Vec::with_capacity(book.chapters.len());
    let (mut chars, mut han, mut lines) = (0usize, 0usize, 0usize);
    for c in &book.chapters {
        chapter_chars.push(c.body.chars().filter(|ch| !ch.is_whitespace()).count());
        for s in [c.heading.as_deref().unwrap_or_default(), &c.body] {
            lines += s.lines().count();
            for ch in s.chars() {
                chars += 1;
                han += usize::from(matches!(ch, '\u{4e00}'..='\u{9fff}'));
            }
        }
    }
    use heading::IssueKind::*;
    let mut flagged: std::collections::BTreeSet<usize> = issues
        .iter()
        .filter(|i| {
            matches!(
                i.kind,
                DuplicateNumber
                    | DuplicateTitle
                    | OutOfOrder
                    | MissingNumber
                    | Empty
                    | TooShort
                    | TooLong
                    | NonStandard
            )
        })
        .map(|i| i.index)
        .collect();
    for group in heading::duplicate_exact(book) {
        flagged.extend(group);
    }
    BookStats {
        issues,
        chapter_chars,
        flagged,
        stats: format!("{count} 章 · {lines} 行 · {chars} 字符 · {han} 汉字"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn book() -> OwnedBook {
        OwnedBook::from_text("第1章 起\n甲\n第2章 承\n乙\n", "书", None, None).unwrap()
    }
    #[test]
    fn organize_result_undo_is_bound_to_revision_and_commit() {
        let mut doc = Document::new(book());
        // 未提交正文的结果不提供撤销。
        let result = OrganizeResult {
            lines: vec![],
            output: None,
            revision: doc.revision(),
            committed: false,
        };
        assert!(!result_undo_available(&result, &doc, true));
        let mut next = book();
        next.chapters[0].body = "改\n".into();
        assert!(doc.commit(doc.revision(), next).unwrap());
        let result = OrganizeResult {
            lines: vec![],
            output: None,
            revision: doc.revision(),
            committed: true,
        };
        assert!(result_undo_available(&result, &doc, true));
        assert!(!result_undo_available(&result, &doc, false));
        // 整理之后的任何手工修改都使「撤销整理」过期，避免撤掉无关编辑。
        doc.replace_body(1, "手工修改\n").unwrap();
        assert!(!result_undo_available(&result, &doc, true));
        assert!(doc.undo());
        assert_eq!(doc.book().chapters[1].body, "乙\n");
    }

    #[test]
    fn organize_record_matches_only_same_revision_and_config() {
        let mut doc = Document::new(book());
        let plan = Plan::default();
        let rules = RuleLibrary::default();
        let mut next = book();
        next.chapters[0].body = "甲乙\n".into();
        doc.commit(doc.revision(), next).unwrap();
        let rec = OrganizeRecord {
            revision: doc.revision(),
            fingerprint: core::service::organize_fingerprint(&plan, &rules, &[], &[]),
            at: 0,
            detail: String::new(),
        };
        assert!(rec.matches(&doc, &plan, &rules, &[], &[]));
        // 配置变化视为新方案，允许直接执行。
        let other = Plan {
            trim_trailing: true,
            ..Plan::default()
        };
        assert!(!rec.matches(&doc, &other, &rules, &[], &[]));
        assert!(!rec.matches(&doc, &plan, &rules, &[("甲".into(), "甲乙".into())], &[]));
        assert!(!rec.matches(&doc, &plan, &rules, &[], &[("dēng".into(), "灯".into())]));
        // 未启用规则的内容变化不影响指纹：仍视为「刚执行过相同方案」（NG-009）。
        let mut tweaked = rules.clone();
        tweaked.rules.push(core::rulelib::RuleEntry {
            id: core::rulelib::fresh_rule_id(),
            name: "停用规则".into(),
            pattern: "甲".into(),
            replacement: Some("乙".into()),
            enabled: false,
            legacy: false,
            group: String::new(),
        });
        assert!(rec.matches(&doc, &plan, &tweaked, &[], &[]));
        // 文档新修订（含手动编辑/撤销）不再视为「刚执行过相同方案」。
        doc.replace_body(0, "再改\n").unwrap();
        assert!(!rec.matches(&doc, &plan, &rules, &[], &[]));
    }

    #[test]
    fn compute_stats_counts_chapters_chars_and_flags() {
        let s = compute_stats(&book());
        assert_eq!(s.chapter_chars, vec![1, 1]);
        assert!(s.stats.starts_with("2 章"));
        // 倒序 + 重号触发标记。
        let mut b =
            OwnedBook::from_text("第3章 丙\nX\n第1章 甲\nY\n第1章 甲\nY\n", "书", None, None)
                .unwrap();
        let s2 = compute_stats(&b);
        assert!(!s2.flagged.is_empty());
        assert_eq!(s2.chapter_chars.len(), b.chapters.len());
        b.chapters[0].body = "  \n".into();
        let s3 = compute_stats(&b);
        assert_eq!(s3.chapter_chars[0], 0); // 空白不计字数
    }
    #[test]
    fn captures_match_sandbox_and_invalid_references_are_rejected() {
        for (pattern, repl, regex, expected) in [
            ("甲", r"$1\1", false, r"$1\1"),
            ("(甲)", "[$1]", true, "[甲]"),
        ] {
            assert_eq!(
                search_rule(pattern, Some(repl), regex)
                    .unwrap()
                    .compile()
                    .unwrap()
                    .apply("甲")
                    .unwrap(),
                expected
            );
        }
        assert!(search_rule("(甲)", Some("$2"), true)
            .unwrap()
            .compile()
            .is_err());
    }
    #[test]
    fn copy_range_extracts_char_precise_selection_and_clamps() {
        let body = "甲乙\n丙丁\n戊\n";
        // 跨行字符级选区：第 0 行第 3 字节（乙前）→ 第 1 行第 3 字节（丙前）。
        assert_eq!(copy_range(body, (0, 3), (1, 3)), Some("乙\n丙"));
        // 行内选区。
        assert_eq!(copy_range(body, (0, 0), (0, 6)), Some("甲乙"));
        // 末行无换行也完整取出；越界/反向/非字符边界返回 None，不 panic。
        assert_eq!(copy_range("甲\n乙", (1, 0), (1, 3)), Some("乙"));
        assert_eq!(copy_range(body, (1, 0), (0, 0)), None);
        assert_eq!(copy_range(body, (9, 0), (10, 0)), None);
        assert_eq!(copy_range(body, (0, 1), (0, 4)), None);
    }
    #[test]
    fn wizard_next_stops_at_last_step() {
        assert_eq!(workflow_step_next(0), 1);
        assert_eq!(workflow_step_next(WIZARD_LAST_STEP), WIZARD_LAST_STEP);
        assert_eq!(workflow_step_next(WIZARD_LAST_STEP + 3), WIZARD_LAST_STEP);
    }
}
