//! 全文替换、规则及章节操作都先生成独立快照，确认时只提交一次。
use super::panels::{button, clickable, note, pager, row};
use super::*;
use novel_genius_core::rules::Rule;

pub(super) struct Preview {
    version: u64,
    pub next: OwnedBook,
    pub changed: Vec<usize>,
    label: String,
    examples: Vec<String>,
    structural: bool,
    /// 章节序列本身发生变化（增删/重排，按稳定 ID 序列比较，P1-01）。
    /// 纯删除/重排时 `changed` 可为空，但仍须允许确认应用。
    structure_changed: bool,
    skipped: std::collections::BTreeMap<usize, core::model::OwnedChapter>,
    metadata_changed: bool,
    selected_before: usize,
    /// 整理类预览确认提交后记入 last_organize，供重复执行防护。
    organize: Option<OrganizeRecord>,
    /// 非结构预览的逐章行级差异段（懒计算缓存），供逐处接受/拒绝。
    diffs: std::collections::BTreeMap<usize, Vec<DiffSeg>>,
    /// 已拒绝的差异段（章 -> 段下标）；确认时这些段恢复原文。
    rejected: std::collections::BTreeMap<usize, std::collections::BTreeSet<usize>>,
    /// 当前章差异段导航光标（在 Change 段列表中的位置，报告 §4.2 逐处导航）。
    hunk_cursor: usize,
}

/// 行级差异段：Equal 为两侧共享文本；Change 为一次连续修改（旧/新文本）。
#[derive(Debug, Clone)]
pub(super) enum DiffSeg {
    Equal(String),
    Change { old: String, new: String },
}

/// 把行级 diff 归并为共享段与修改段，逐字覆盖两侧文本。
fn compute_diff(old: &str, new: &str) -> Vec<DiffSeg> {
    let changes = core::diff::diff_lines(old, new);
    let mut segs = Vec::new();
    let mut k = 0;
    while k < changes.len() {
        if changes[k].tag == core::diff::ChangeTag::Equal {
            let start = k;
            while k < changes.len() && changes[k].tag == core::diff::ChangeTag::Equal {
                k += 1;
            }
            segs.push(DiffSeg::Equal(
                changes[start..k].iter().map(|c| c.value.clone()).collect(),
            ));
        } else {
            let mut old_s = String::new();
            let mut new_s = String::new();
            while k < changes.len() && changes[k].tag != core::diff::ChangeTag::Equal {
                match changes[k].tag {
                    core::diff::ChangeTag::Delete => old_s.push_str(&changes[k].value),
                    core::diff::ChangeTag::Insert => new_s.push_str(&changes[k].value),
                    core::diff::ChangeTag::Equal => {}
                }
                k += 1;
            }
            segs.push(DiffSeg::Change {
                old: old_s,
                new: new_s,
            });
        }
    }
    segs
}

impl Preview {
    fn new(
        current: &Document,
        next: OwnedBook,
        label: String,
        examples: Vec<String>,
        structural: bool,
        selected_before: usize,
    ) -> Self {
        let old = &current.book().chapters;
        // 按稳定章节 ID 比较（报告 4.2 问题四）：删除/移动中间章节后，
        // 仅位置平移而内容未变的章节不再被误标为「有变化」。
        let old_by_id: std::collections::HashMap<u64, &core::model::OwnedChapter> =
            old.iter().map(|c| (c.id, c)).collect();
        let changed = next
            .chapters
            .iter()
            .enumerate()
            .filter(|(_, c)| match old_by_id.get(&c.id) {
                Some(o) => o != c,
                None => true,
            })
            .map(|(i, _)| i)
            .collect();
        let old_ids: Vec<u64> = old.iter().map(|c| c.id).collect();
        let new_ids: Vec<u64> = next.chapters.iter().map(|c| c.id).collect();
        Self {
            version: current.revision(),
            metadata_changed: current.book().title != next.title
                || current.book().author != next.author,
            structural: structural || old.len() != next.chapters.len(),
            structure_changed: old_ids != new_ids,
            next,
            changed,
            label,
            examples,
            selected_before,
            skipped: Default::default(),
            organize: None,
            diffs: Default::default(),
            rejected: Default::default(),
            hunk_cursor: 0,
        }
    }
    pub(super) fn changed_at(&self, i: usize) -> bool {
        self.changed.binary_search(&i).is_ok() && !self.skipped.contains_key(&i)
    }
    fn next_change(&self, current: usize) -> Option<usize> {
        let split = self.changed.partition_point(|&i| i <= current);
        self.changed[split..]
            .iter()
            .chain(&self.changed[..split])
            .copied()
            .find(|i| !self.skipped.contains_key(i))
    }
    fn toggle_skip(&mut self, i: usize, doc: &Document) {
        if self.structural
            || self.version != doc.revision()
            || self.changed.binary_search(&i).is_err()
        {
            return;
        }
        if let Some(edited) = self.skipped.remove(&i) {
            self.next.chapters[i] = edited;
        } else {
            let edited =
                std::mem::replace(&mut self.next.chapters[i], doc.book().chapters[i].clone());
            self.skipped.insert(i, edited);
        }
    }
    fn apply(self, doc: &mut Document) -> core::Result<bool> {
        doc.commit(self.version, self.next)
    }
    /// 懒计算第 i 章的行级差异段（仅非结构预览）。
    fn ensure_diff(&mut self, i: usize, doc: &Document) {
        if self.structural || self.diffs.contains_key(&i) {
            return;
        }
        let Some(old) = doc.book().chapters.get(i) else {
            return;
        };
        let Some(new) = self.next.chapters.get(i) else {
            return;
        };
        self.diffs.insert(i, compute_diff(&old.body, &new.body));
    }
    /// 拒绝/恢复第 i 章的第 seg 处修改：拒绝段恢复原文，其余保持新文。
    /// 结构变更、过期预览、已整章跳过的章不支持逐处操作。
    fn toggle_reject(&mut self, i: usize, seg: usize, doc: &Document) {
        if self.structural || self.version != doc.revision() || self.skipped.contains_key(&i) {
            return;
        }
        self.ensure_diff(i, doc);
        let Some(segs) = self.diffs.get(&i) else {
            return;
        };
        if seg >= segs.len() || matches!(segs[seg], DiffSeg::Equal(_)) {
            return;
        }
        let set = self.rejected.entry(i).or_default();
        if !set.remove(&seg) {
            set.insert(seg);
        }
        // 用差异段重建该章正文：拒绝段取原文，其余取新文。
        let mut body = String::new();
        for (k, s) in segs.iter().enumerate() {
            match s {
                DiffSeg::Equal(t) => body.push_str(t),
                DiffSeg::Change { old, new } => {
                    body.push_str(if set.contains(&k) { old } else { new });
                }
            }
        }
        if let Some(c) = self.next.chapters.get_mut(i) {
            c.body = body;
        }
    }
    fn seg_rejected(&self, i: usize, seg: usize) -> bool {
        self.rejected.get(&i).is_some_and(|s| s.contains(&seg))
    }
}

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

impl AppView {
    fn start_preview(
        &mut self,
        next: OwnedBook,
        label: String,
        examples: Vec<String>,
        structural: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.idle() {
            return;
        }
        let Some(loaded) = &self.loaded else {
            return;
        };
        if next.chapters.is_empty() {
            self.report("不能删除唯一章节", cx);
            return;
        }
        let preview = Preview::new(
            &loaded.doc,
            next,
            label,
            examples,
            structural,
            self.selected,
        );
        let index = preview.changed.first().copied().unwrap_or(self.selected);
        self.preview = Some(preview);
        self.show_original = false;
        self.selected = index;
        self.refresh(cx);
        self.report("预览中 · 确认前不会修改正文", cx);
    }
    fn accept(&mut self, cx: &mut Context<Self>) {
        let Some(mut preview) = self.preview.take() else {
            return;
        };
        // 先恢复审核临时方案（结束 self 的可变借用），再取文档提交预览。
        self.restore_audit_plan(cx);
        let record = preview.organize.take();
        let Some(l) = self.loaded.as_mut() else {
            return;
        };
        self.show_original = false;
        let label = preview.label.clone();
        match preview.apply(&mut l.doc) {
            Ok(true) => {
                if let Some(mut rec) = record {
                    rec.revision = l.doc.revision();
                    rec.detail = label;
                    self.last_organize = Some(rec);
                }
                self.committed("已应用，可撤销", cx)
            }
            Ok(false) => {
                // 无正文变化也记录本次整理：配置与文档均未变，重复执行仍受防护。
                if let Some(mut rec) = record {
                    rec.detail = label;
                    self.last_organize = Some(rec);
                }
                self.report("未修改正文", cx)
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.preview.take() {
            self.restore_audit_plan(cx);
            self.show_original = false;
            self.selected = p.selected_before;
            self.refresh(cx);
            self.report("预览已放弃", cx);
        }
    }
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
    pub(super) fn preview_panel(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let i = self.selected;
        // 懒计算当前章的差异段（仅非结构预览），供逐处接受/拒绝。
        if let (Some(p), Some(l)) = (&mut self.preview, &self.loaded) {
            p.ensure_diff(i, &l.doc);
        }
        let p = self.preview.as_ref().expect("preview");
        let old = self.loaded.as_ref().unwrap().doc.book();
        let skip = p.skipped.contains_key(&i);
        let title_diff = match (old.chapters.get(i), p.next.chapters.get(i)) {
            (Some(a), Some(b)) if a.heading != b.heading || a.title != b.title => {
                Some(format!("标题：{} → {}", a.title, b.title))
            }
            _ => None,
        };
        let mut col = div()
            .flex()
            .flex_col()
            .gap_3()
            .flex_shrink_0()
            .child(format!(
                "{} → {} 章 · {} 项变化",
                old.chapters.len(),
                p.next.chapters.len(),
                p.changed.len() - p.skipped.len()
            ))
            .when(p.metadata_changed, |d| {
                d.child(format!(
                    "书名：{} → {}；作者：{} → {}",
                    old.title,
                    p.next.title,
                    old.author.as_deref().unwrap_or("未填写"),
                    p.next.author.as_deref().unwrap_or("未填写")
                ))
            })
            .when(p.skipped.is_empty(), |d| d.child(p.label.clone()))
            .child(secondary_action(
                cx,
                if self.show_original {
                    "查看结果"
                } else {
                    "查看原书"
                },
                true,
                |v, cx| {
                    v.show_original = !v.show_original;
                    v.refresh(cx);
                },
            ))
            .child(secondary_action(
                cx,
                "下一处变化",
                p.changed.len() > p.skipped.len(),
                |v, cx| {
                    let Some(p) = &v.preview else { return };
                    let Some(n) = p.next_change(v.selected) else {
                        return;
                    };
                    let original = n >= p.next.chapters.len();
                    if original == v.show_original {
                        v.select(n, cx);
                    } else {
                        v.show_original = original;
                        v.selected = n;
                        v.refresh(cx);
                    }
                },
            ))
            .when(!p.structural, |d| {
                d.child(secondary_action(
                    cx,
                    if skip {
                        "恢复本章改动"
                    } else {
                        "跳过本章"
                    },
                    p.changed.binary_search(&i).is_ok(),
                    move |v, cx| {
                        if let (Some(p), Some(l)) = (&mut v.preview, &v.loaded) {
                            p.toggle_skip(i, &l.doc);
                            v.show_original = false;
                            v.refresh(cx);
                        }
                    },
                ))
            })
            .when(p.structure_changed && p.changed.is_empty(), |d| {
                d.child(note(
                    "章节结构已调整（增删/重排），正文内容未变，确认后生效。",
                ))
            })
            .child(format!("跳过 {} 章 · 结构变更须整体确认", p.skipped.len()))
            .child(action(
                cx,
                "确认应用",
                p.metadata_changed || p.structure_changed || p.changed.len() > p.skipped.len(),
                Self::accept,
            ))
            .child(secondary_action(cx, "放弃 / 返回", true, Self::discard));
        if let Some(t) = &title_diff {
            col = col.child(
                div()
                    .p_2()
                    .bg(rgb(0xfaf2de))
                    .text_size(px(12.))
                    .child(t.clone()),
            );
        }
        // 逐处差异：每段显示原文/新文，可单独拒绝或恢复（结构变更须整章确认）。
        if let Some(segs) = p.diffs.get(&i) {
            let changes: Vec<usize> = segs
                .iter()
                .enumerate()
                .filter(|(_, s)| matches!(s, DiffSeg::Change { .. }))
                .map(|(k, _)| k)
                .collect();
            if !changes.is_empty() {
                let total = changes.len();
                let cursor = p.hunk_cursor.min(total - 1);
                let page = cursor / 8;
                col = col.child(note(format!(
                    "本章 {total} 处修改 · 当前第 {} 处 · 来源：{}{}",
                    cursor + 1,
                    p.label,
                    if skip {
                        "（本章已整体跳过）"
                    } else {
                        ""
                    }
                )));
                // 逐处导航：在同一章的差异段间移动（报告 §4.2，不只按章跳）。
                col = col.child(
                    row()
                        .child(button(cx, "上一处差异", total > 1, move |v, cx| {
                            if let Some(p) = &mut v.preview {
                                let c = p.hunk_cursor.min(total - 1);
                                p.hunk_cursor = (c + total - 1) % total;
                                cx.notify();
                            }
                        }))
                        .child(button(cx, "下一处差异", total > 1, move |v, cx| {
                            if let Some(p) = &mut v.preview {
                                let c = p.hunk_cursor.min(total - 1);
                                p.hunk_cursor = (c + 1) % total;
                                cx.notify();
                            }
                        })),
                );
                let start = page * 8;
                let end = (start + 8).min(total);
                for (offset, &k) in changes[start..end].iter().enumerate() {
                    let pos = start + offset;
                    if let Some(DiffSeg::Change { old: o, new: n }) = segs.get(k) {
                        let rejected = p.seg_rejected(i, k);
                        let is_current = pos == cursor;
                        let clip = |t: &str| -> String {
                            t.trim_end_matches('\n')
                                .chars()
                                .take(60)
                                .collect::<String>()
                                .replace('\t', "⇥")
                        };
                        let text = format!("− {}\n+ {}", clip(o), clip(n));
                        let kk = k;
                        col = col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .p_2()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(if is_current { 0x62ac9a } else { 0xe8edea }))
                                .bg(rgb(if rejected {
                                    0xf0f0ee
                                } else if is_current {
                                    0xfaf2de
                                } else {
                                    0xfbf8f0
                                }))
                                .child(note(format!("#{} · 来源：{}", pos + 1, p.label)))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .line_height(px(17.))
                                        .whitespace_normal()
                                        .child(text),
                                )
                                .child(row().child(button(
                                    cx,
                                    if rejected {
                                        "恢复此处"
                                    } else {
                                        "拒绝此处"
                                    },
                                    !p.structural && !skip,
                                    move |v, cx| {
                                        if let (Some(p), Some(l)) = (&mut v.preview, &v.loaded) {
                                            p.toggle_reject(i, kk, &l.doc);
                                            cx.notify();
                                        }
                                    },
                                ))),
                        );
                    }
                }
                if total > 8 {
                    col = col.child(note(format!(
                        "第 {}/{} 页（每页 8 处，用上方按钮逐处移动）",
                        page + 1,
                        total.div_ceil(8)
                    )));
                }
            }
        }
        if p.skipped.is_empty() {
            for s in &p.examples {
                col = col.child(div().p_2().bg(rgb(0xeaf2ee)).child(s.clone()));
            }
        }
        div().flex_1().min_h_0().child(
            div()
                .id("preview")
                .size_full()
                .overflow_y_scroll()
                .child(col),
        )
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
    fn committed(&mut self, msg: &str, cx: &mut Context<Self>) {
        self.project.dirty = true;
        self.refresh(cx);
        self.save_recovery(cx);
        self.report(msg, cx);
    }
    /// 记录一次处理（报告 §2.5 ProcessingHistory），新→旧，最多 50 条。
    pub(super) fn record_processing(&mut self, action: &str, detail: &str) {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.project.history.insert(
            0,
            project::ProcessingRecord {
                at,
                action: action.to_owned(),
                detail: detail.to_owned(),
            },
        );
        self.project.history.truncate(50);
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
        self.wizard_step += 1;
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
        let Some(c) = self.active().and_then(|bk| bk.chapters.get(self.selected)) else {
            return;
        };
        // (逻辑行, 行内字节偏移) → 全章字节偏移。
        let line_start =
            |n: usize| -> usize { c.body.split_inclusive('\n').take(n).map(str::len).sum() };
        let a = line_start(s.0) + s.1;
        let b = line_start(e.0) + e.1;
        if a < b && b <= c.body.len() {
            let text = &c.body[a..b];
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
    /// 快速审核（18 项只读审计）：后台扫描当前书，报告命中与可定位问题清单，不改正文。
    pub(super) fn run_audit(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let book = l.doc.snapshot();
        self.work(
            "快速审核中…",
            cx,
            move || {
                let findings = core::review::quick_audit(&book.to_text());
                let hits = core::review::audit_hits(&book);
                Ok((findings, hits))
            },
            |v, (findings, hits), cx| {
                v.audit.fixes = core::review::audit_fixes(&findings);
                v.audit.findings = findings
                    .into_iter()
                    .map(|f| (f.label.to_owned(), f.count, f.samples))
                    .collect();
                v.audit.hits = hits
                    .into_iter()
                    .filter(|h| {
                        let t = h.text.trim();
                        !v.audit.whitelist.iter().any(|w| w == t)
                            && !v.audit.global_whitelist.iter().any(|w| w == t)
                    })
                    .collect();
                v.audit.hit_page = 0;
                v.audit_focus = None;
                let hits: usize = v.audit.findings.iter().map(|(_, n, _)| n).sum();
                v.report(format!("快速审核：{hits} 处命中（只读，未改正文）"), cx);
            },
        );
    }
    /// 把命中行内 span 换算为正文绝对字节范围（报告 §6.2 精确字符定位）。
    /// 扫描口径为「标题+正文」拼接后 trim：首行含标题，命中文本无法完整
    /// 落在正文首行内时返回 None（仍可行级跳转，只是不做字符高亮）。
    /// 坐标始终相对已确认书稿（loaded），与审核/审阅扫描快照同口径。
    fn locate_hit_range(
        &self,
        chapter: usize,
        line: usize,
        text: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<(usize, std::ops::Range<usize>)> {
        let snap = self.loaded.as_ref()?.doc.snapshot();
        let c = snap.chapters.get(chapter)?;
        let body_line = line.saturating_sub(1);
        let mut start = 0usize;
        let mut raw = "";
        for (n, r) in c.body.split_inclusive('\n').enumerate() {
            if n == body_line {
                raw = r;
                break;
            }
            start += r.len();
        }
        let line_text = raw.trim_end_matches('\n');
        // text 是该行 trim 后的全文，find 即行首空白长度（首行含标题时通常找不到）。
        let off = line_text.find(text)?;
        let a = start + off + span.start;
        let b = start + off + span.end;
        (a < b && b <= start + line_text.len()).then_some((chapter, a..b))
    }
    /// 跳到审核问题所在章：行级滚动 + 命中字符范围高亮（报告 §6.2）。
    pub(super) fn jump_to_audit_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(h) = self.audit.hits.get(i) else {
            return;
        };
        let (chapter, line, label) = (h.chapter, h.line, h.label);
        let focus = h
            .span
            .as_ref()
            .and_then(|s| self.locate_hit_range(chapter, line, &h.text, s));
        self.select(chapter, cx);
        self.audit_focus = focus;
        self.scroll_reading_to_line(line.saturating_sub(1));
        self.report(format!("{label} · 第 {} 章 第 {line} 行", chapter + 1), cx);
    }
    /// 跳到审阅词命中位置（报告 §6.2：词典扫描给出具体位置而不只是总数）。
    pub(super) fn jump_to_term_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(h) = self.processing.term_hits.get(i) else {
            return;
        };
        let (chapter, line, term) = (h.chapter, h.line, h.term.clone());
        let focus = self.locate_hit_range(chapter, line, &h.text, &h.span);
        self.select(chapter, cx);
        self.audit_focus = focus;
        self.scroll_reading_to_line(line.saturating_sub(1));
        self.report(
            format!("「{term}」· 第 {} 章 第 {line} 行", chapter + 1),
            cx,
        );
    }
    /// 修复此处：单条命中的最小替换，走普通预览确认（不套用排版方案，报告 §6.2）。
    pub(super) fn fix_audit_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.preview.is_some() {
            self.report("请先确认或取消当前预览，再修复此处", cx);
            return;
        }
        let Some(h) = self.audit.hits.get(i) else {
            return;
        };
        let Some((span, replacement)) = core::review::single_fix(h.label, &h.text) else {
            self.report("该项不支持单点修复，请用整类建议或人工处理", cx);
            return;
        };
        let Some((chapter, range)) = self.locate_hit_range(h.chapter, h.line, &h.text, &span)
        else {
            self.report("无法精确定位原文（首行含标题），请重新审核或人工处理", cx);
            return;
        };
        let label = h.label;
        let line = h.line;
        let before = h.text[span.clone()].to_owned();
        let after = replacement.clone();
        self.preview_job(
            move |mut book| {
                let body = &mut book.chapters[chapter].body;
                if body.get(range.clone()) != Some(before.as_str()) {
                    return Err(core::Error::Edit("命中位置与原文不符，请重新审核".into()));
                }
                body.replace_range(range, &replacement);
                Ok((
                    book,
                    format!("修复此处：{label}（第 {} 章 第 {line} 行）", chapter + 1),
                    vec![format!("「{before}」→「{after}」")],
                ))
            },
            cx,
        );
    }
    /// 预览全部同类修复：同一标签的所有命中逐条最小替换，一次预览确认，
    /// 不套用排版方案（报告 §6.2 单点修复不得携带整书格式化）。
    pub(super) fn fix_audit_kind(&mut self, label: &'static str, cx: &mut Context<Self>) {
        if self.preview.is_some() {
            self.report("请先确认或取消当前预览，再做同类修复", cx);
            return;
        }
        let mut edits: Vec<(usize, std::ops::Range<usize>, String)> = Vec::new();
        let mut skipped = 0usize;
        for h in self.audit.hits.iter().filter(|h| h.label == label) {
            let one = core::review::single_fix(h.label, &h.text).and_then(|(span, rep)| {
                self.locate_hit_range(h.chapter, h.line, &h.text, &span)
                    .map(|(ch, r)| (ch, r, rep))
            });
            match one {
                Some(e) => edits.push(e),
                None => skipped += 1,
            }
        }
        if edits.is_empty() {
            self.report(format!("{label}：没有可自动修复的命中"), cx);
            return;
        }
        // 从后往前替换避免字节位移；同章重叠区间只保留靠后的一条。
        edits.sort_by_key(|e| std::cmp::Reverse((e.0, e.1.start)));
        let mut kept: Vec<(usize, std::ops::Range<usize>, String)> = Vec::new();
        for (ch, r, rep) in edits {
            if let Some((lch, lr, _)) = kept.last() {
                if *lch == ch && r.end > lr.start {
                    skipped += 1;
                    continue;
                }
            }
            kept.push((ch, r, rep));
        }
        let n = kept.len();
        self.preview_job(
            move |mut book| {
                for (ch, r, rep) in kept {
                    book.chapters[ch].body.replace_range(r, &rep);
                }
                let summary = if skipped > 0 {
                    format!("同类修复：{label} · {n} 处（另有 {skipped} 处需人工）")
                } else {
                    format!("同类修复：{label} · {n} 处")
                };
                Ok((
                    book,
                    summary,
                    vec![format!("共替换 {n} 处，未套用排版方案")],
                ))
            },
            cx,
        );
    }
    /// 忽略本次审核问题（仅从当前清单移除，不改正文、不写白名单）。
    pub(super) fn ignore_audit_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.audit.hits.len() {
            self.audit.hits.remove(i);
            self.audit.hit_page = self
                .audit
                .hit_page
                .min(self.audit.hits.len().saturating_sub(1) / 8);
            cx.notify();
        }
    }
    /// 忽略本书：按命中行文本过滤本项目后续扫描，随项目存档持久化。
    pub(super) fn whitelist_audit_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(h) = self.audit.hits.get(i) {
            let text = h.text.trim().to_owned();
            if !text.is_empty() && !self.audit.whitelist.contains(&text) {
                self.audit.whitelist.push(text);
            }
            self.audit.hits.remove(i);
            self.audit.hit_page = self
                .audit
                .hit_page
                .min(self.audit.hits.len().saturating_sub(1) / 8);
            self.settings_changed(cx);
            self.report("已忽略本书该命中（本项目后续扫描自动过滤）", cx);
        }
    }
    /// 长期白名单：跨项目持久化到用户配置目录，所有项目后续扫描都过滤（报告 §6.2）。
    pub(super) fn global_whitelist_audit_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(h) = self.audit.hits.get(i) else {
            return;
        };
        let text = h.text.trim().to_owned();
        if !text.is_empty() && !self.audit.global_whitelist.contains(&text) {
            self.audit.global_whitelist.push(text);
        }
        if let Err(e) = storage::save_global_whitelist(&self.audit.global_whitelist) {
            self.report(format!("长期白名单保存失败：{e}"), cx);
            return;
        }
        self.audit.hits.remove(i);
        self.audit.hit_page = self
            .audit
            .hit_page
            .min(self.audit.hits.len().saturating_sub(1) / 8);
        self.report("已加入长期白名单（所有项目后续扫描自动过滤）", cx);
        cx.notify();
    }
    /// 拼音类命中加入拼音词表：取建议汉字，默认停用，仍须启用并预览确认。
    pub(super) fn add_pinyin_from_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(h) = self.audit.hits.get(i) else {
            return;
        };
        let pairs = core::review::pinyin_suggestion_pairs(&h.text);
        if pairs.is_empty() {
            self.report("该行没有可建议的拼音音节", cx);
            return;
        }
        let mut n = 0;
        for (syl, han) in pairs {
            if !self.processing.pinyin_pairs.iter().any(|(k, _)| *k == syl) {
                self.processing.pinyin_pairs.push((syl, han));
                n += 1;
            }
        }
        // P0-04：词表内容变化即收回整表授权，新词不得继承旧授权直接执行。
        if n > 0 {
            self.processing.pinyin_enabled = false;
        }
        self.settings_changed(cx);
        self.report(
            format!("已加入 {n} 对拼音词（授权已重置；启用后预览确认才执行）"),
            cx,
        );
    }
    /// 拼音类命中整批加入词表：每条取首个建议，默认停用待确认（报告 §6.2）。
    pub(super) fn add_pinyin_from_hits(&mut self, cx: &mut Context<Self>) {
        let mut n = 0;
        for h in self.audit.hits.iter().filter(|h| h.label == "拼音") {
            for (syl, han) in core::review::pinyin_suggestion_pairs(&h.text) {
                if !self.processing.pinyin_pairs.iter().any(|(k, _)| *k == syl) {
                    self.processing.pinyin_pairs.push((syl, han));
                    n += 1;
                }
            }
        }
        if n == 0 {
            self.report("没有新的拼音建议可加入", cx);
            return;
        }
        self.processing.pinyin_enabled = false;
        self.settings_changed(cx);
        self.report(
            format!("已加入 {n} 对拼音词（授权已重置；启用后预览确认才执行）"),
            cx,
        );
    }
    /// 多候选拼音：用户为某个音节挑选汉字，覆盖或新增词对（报告 §6.2）。
    pub(super) fn add_pinyin_candidate(
        &mut self,
        syl: String,
        han: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = self
            .processing
            .pinyin_pairs
            .iter_mut()
            .find(|(k, _)| *k == syl)
        {
            p.1 = han.clone();
        } else {
            self.processing
                .pinyin_pairs
                .push((syl.clone(), han.clone()));
        }
        // P0-04：词表内容变化即收回整表授权。
        self.processing.pinyin_enabled = false;
        self.settings_changed(cx);
        self.report(format!("已选 {syl}→{han}（授权已重置，须重新启用）"), cx);
    }
    /// 应用一条审核修复建议：Plan 类打补丁并预览；拼音类导入词表；结构类去重预览。
    pub(super) fn apply_audit_fix(&mut self, label: &'static str, cx: &mut Context<Self>) {
        use novel_genius_core::review::FixKind;
        let Some(fix) = self.audit.fixes.iter().find(|f| f.label == label).copied() else {
            return;
        };
        match fix.kind {
            FixKind::Plan => {
                if let Some(apply) = fix.apply {
                    if self.audit_plan_before.is_none() {
                        self.audit_plan_before = Some(self.plan.clone());
                    }
                    apply(&mut self.plan);
                    self.proof_preview(cx);
                }
            }
            FixKind::Pinyin => self.import_pinyin(cx),
            FixKind::Structural => self.remove_duplicate_chapters(cx),
            FixKind::Manual => self.report(format!("{label}：仅人工复核或需授权规则"), cx),
        }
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
    /// 打开规则编辑器：index=None 新建；Some(i) 编辑第 i 条。
    pub(super) fn open_rule_editor(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.rule_editor.edit_index = index;
        self.rule_editor.open = true;
        let (name, pattern, repl, mode, group) = match index.and_then(|i| self.rules.rules.get(i)) {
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
            name,
            pattern,
            replacement,
            enabled: false,
            legacy: false,
            group: self.rule_editor.group.read(cx).value().trim().to_owned(),
        };
        let mut revoked = false;
        match self.rule_editor.edit_index {
            Some(i) if i < self.rules.rules.len() => {
                let old = &self.rules.rules[i];
                // P0-04：仅改名/分组保留原授权；表达式或替换内容变化即收回，
                // 防止编辑后的规则继承旧的执行授权。
                let unchanged =
                    old.pattern == entry.pattern && old.replacement == entry.replacement;
                revoked = old.enabled && !unchanged;
                entry.enabled = old.enabled && unchanged;
                entry.legacy = old.legacy;
                self.rules.rules[i] = entry;
            }
            _ => {
                self.rules.rules.push(entry);
                self.rule_page = (self.rules.rules.len() - 1) / 8;
            }
        }
        self.rule_editor.open = false;
        self.settings_changed(cx);
        self.report(
            if revoked {
                "规则内容已修改，原启用授权已收回，请复核后重新启用"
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
                let rule = entry.to_rule().compile()?;
                let matches = core::search::find(&book, &rule)?;
                Ok((matches.len(), matches.first().map(|m| m.excerpt.clone())))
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
        self.find_inner(false, cx);
    }
    fn find_inner(&mut self, keep_index: bool, cx: &mut Context<Self>) {
        // 查找前先落当前章草稿，保证命中基于最新正文（P0-02）；组字中拒绝。
        if self.edit_mode {
            self.select(self.selected, cx);
            if self.edit_mode {
                return;
            }
        }
        let old_index = self.search.index;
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
                v.search.match_count = Some(matches.len());
                v.search.matches = matches;
                if v.search.matches.is_empty() {
                    v.report("未找到匹配", cx);
                    return;
                }
                let index = if keep_index {
                    old_index.min(v.search.matches.len() - 1)
                } else {
                    0
                };
                v.jump_to_match(index, cx);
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
        let n = (self.search.index + 1) % self.search.matches.len();
        self.jump_to_match(n, cx);
    }
    pub(super) fn prev_match(&mut self, cx: &mut Context<Self>) {
        if self.search.matches.is_empty() {
            return;
        }
        let n = (self.search.index + self.search.matches.len() - 1) % self.search.matches.len();
        self.jump_to_match(n, cx);
    }
    pub(super) fn jump_to_match_index(&mut self, i: usize, cx: &mut Context<Self>) {
        self.jump_to_match(i, cx);
    }
    /// 选区内替换（报告 4.1）：仅对编辑器当前选中文本应用查找→替换。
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
        match r.and_then(|rule| rule.compile()?.apply(&sel)) {
            Ok(text) => {
                self.editor
                    .update(cx, |e, cx| e.replace_selection_with(&text, cx));
                self.report("已替换选区（可撤销）", cx);
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    /// 替换当前命中（与全部替换同一模板语义），提交后刷新命中并停在下一处。
    pub(super) fn replace_current(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(m) = self.search.matches.get(self.search.index).cloned() else {
            return;
        };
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
        self.work(
            "替换中…",
            cx,
            move || {
                let rule = r?.compile()?;
                core::search::replace_match(&snapshot, &rule, m.chapter, m.range.clone())
            },
            move |v, next, cx| {
                let Some(l) = &mut v.loaded else { return };
                if l.doc.revision() != revision {
                    v.report("文档已变化，未提交旧快照", cx);
                    return;
                }
                match l.doc.commit(revision, next) {
                    Ok(true) => {
                        v.committed("已替换当前命中", cx);
                        v.find_inner(true, cx);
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
    fn preview_job(
        &mut self,
        job: impl FnOnce(OwnedBook) -> core::Result<(OwnedBook, String, Vec<String>)> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.idle() {
            return;
        }
        let Some(l) = &self.loaded else {
            return;
        };
        let snapshot = l.doc.snapshot();
        let revision = l.doc.revision();
        self.work(
            "正在生成校对预览…",
            cx,
            move || job((*snapshot).clone()),
            move |v, (book, summary, examples), cx| {
                if v.loaded
                    .as_ref()
                    .is_none_or(|l| l.doc.revision() != revision)
                {
                    v.report("文档已变化，已取消旧预览", cx);
                    return;
                }
                v.start_preview(book, summary, examples, false, cx);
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
        // 「整理并导出」同样先过统一制作前检查（P1-07），通过后再整理+出版。
        if let Action::Export(dir) = action {
            self.pending_organize_export = Some(dir.clone());
            self.preflight_export(dir, cx);
            return;
        }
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
            if let Action::Export(dir) = action {
                self.pending_organize_export = Some(dir.clone());
                self.preflight_export(dir, cx);
            } else {
                self.organize_inner(action, cx);
            }
        }
    }
    /// 不再整理，只把当前已确认书稿制作成电子书（导出页同一语义）。
    pub(super) fn export_without_reorganize(&mut self, cx: &mut Context<Self>) {
        if let Some(Action::Export(dir)) = self.rerun_prompt.take() {
            self.pending_organize_export = None;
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
    pub(super) fn preflight_export(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(l) = &self.loaded else {
            return;
        };
        let snapshot = l.doc.snapshot();
        let base = self.image_base();
        let formats = self.export.format.kinds().to_vec();
        let converter = self.converter_path(cx);
        let risky_rules = self
            .rules
            .rules
            .iter()
            .filter(|r| r.enabled && r.replacement.as_deref() == Some(""))
            .count()
            + usize::from(self.rules.literals_enabled && !self.rules.literals.is_empty());
        let epub_version = self.export.epub_version;
        let font_missing = self.export.embed_font && self.export.font_bytes.is_none();
        let check_dir = dir.clone();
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
    /// 制作前检查放行后：若来自「整理并导出」则继续整理+出版流程，否则直接出版。
    fn finish_preflight(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if let Some(dir) = self.pending_organize_export.take() {
            self.organize_inner(Action::Export(dir), cx);
        } else {
            self.export_to(dir, cx);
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
                let output = export.as_ref().map(|(p, _, _)| p.clone());
                if let Some((path, formats, options)) = export {
                    result.publish(&path, formats, converter.as_deref(), &options)?;
                    summary = format!("已导出：{}\n{summary}", path.display());
                }
                Ok((result, summary, output))
            },
            move |v, (result, summary, output), cx| {
                let Some(l) = &mut v.loaded else { return };
                if l.doc.revision() != revision {
                    v.report("文档已变化，未提交旧快照", cx);
                    return;
                }
                if preview {
                    let structural = result.report.formatting.moved != 0;
                    v.start_preview(result.book, summary, result.examples, structural, cx);
                    if let Some(p) = &mut v.preview {
                        p.organize = Some(record);
                    }
                    return;
                }
                let lines = result.report.detail_lines();
                // 整理并导出也生成了 EPUB：供「用系统阅读器打开」（报告 §6.4）。
                if let Some(dir) = &output {
                    v.export.last_epub = Some(dir.join("book.epub"));
                }
                v.panel = Panel::Proof;
                match l.doc.commit(revision, result.book) {
                    Ok(true) => {
                        let mut rec = record;
                        rec.revision = l.doc.revision();
                        rec.detail = summary.clone();
                        v.last_organize = Some(rec);
                        v.last_result = Some(OrganizeResult {
                            lines,
                            output,
                            revision: l.doc.revision(),
                            committed: true,
                        });
                        v.record_processing(action_label, &summary);
                        v.committed(&summary, cx);
                    }
                    Ok(false) => {
                        // 正文无需修改也要展示本次结果（含新输出目录），
                        // 但没有提交事务，不提供「撤销整理」。
                        // 文档与配置均未变：同样记入 last_organize，重复执行仍受防护（NG-009）。
                        let mut rec = record;
                        rec.detail = summary.clone();
                        v.last_organize = Some(rec);
                        v.last_result = Some(OrganizeResult {
                            lines,
                            output,
                            revision: l.doc.revision(),
                            committed: false,
                        });
                        v.report(summary, cx);
                    }
                    Err(e) => v.report(e.to_string(), cx),
                }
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

/// 复现 refresh 的全书重负载：告警分析、逐章非空白字数、���符/汉字/行计数、标记集合。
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
    fn per_hunk_reject_restores_original_and_commit_composes() {
        let original = OwnedBook::from_text("第1章\n甲\n乙\n丙\n", "书", None, None).unwrap();
        let mut doc = Document::new(original.clone());
        let mut next = original.clone();
        next.chapters[0].body = "甲X\n乙\n丙Y\n".into();
        let mut p = Preview::new(&doc, next, String::new(), vec![], false, 0);
        // 差异段：0=甲→甲X，1=共享「乙」，2=丙→丙Y。
        p.toggle_reject(0, 0, &doc);
        assert_eq!(p.next.chapters[0].body, "甲\n乙\n丙Y\n");
        assert!(p.seg_rejected(0, 0));
        p.toggle_reject(0, 2, &doc);
        assert_eq!(p.next.chapters[0].body, "甲\n乙\n丙\n");
        // 恢复第一处：只保留第二处修改。
        p.toggle_reject(0, 0, &doc);
        assert_eq!(p.next.chapters[0].body, "甲X\n乙\n丙\n");
        assert!(p.apply(&mut doc).unwrap());
        assert_eq!(doc.book().chapters[0].body, "甲X\n乙\n丙\n");
        assert!(doc.undo());
        assert_eq!(doc.book(), &original);
    }

    #[test]
    fn structural_delete_does_not_mark_shifted_unchanged_chapters() {
        let original =
            OwnedBook::from_text("第1章\n甲\n第2章\n乙\n第3章\n丙\n", "书", None, None).unwrap();
        let doc = Document::new(original.clone());
        let mut next = original.clone();
        next.chapters.remove(1); // 删除第2章
        let p = Preview::new(&doc, next, String::new(), vec![], true, 0);
        assert!(p.structural);
        // 第3章平移到下标1但内容未变：不应被标为「有变化」（报告 4.2 问题四）。
        assert!(!p.changed_at(1));
        assert!(p.changed.is_empty());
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
    fn metadata_only_preview_can_be_committed_and_undone() {
        let mut original = book();
        original.title = "万里".into();
        original.author = Some("东风".into());
        let mut doc = Document::new(original.clone());
        let plan = Plan {
            convert: Some(core::convert::Variant::Traditional),
            ..Plan::default()
        };
        let result = core::workflow::Workflow::new(&plan, &RuleLibrary::default(), vec![])
            .unwrap()
            .run(original.clone())
            .unwrap();
        let p = Preview::new(&doc, result.book, String::new(), vec![], false, 0);
        assert!(p.metadata_changed && p.changed.is_empty());
        assert!(p.apply(&mut doc).unwrap());
        // 简繁为字级映射（文档约定需人工复核），不做词级消歧：里→裡。
        assert_eq!(doc.book().title, "萬裡");
        assert_eq!(doc.book().author.as_deref(), Some("東風"));
        assert!(doc.undo());
        assert_eq!(doc.book(), &original);
    }
    #[test]
    fn structural_preview_never_restores_by_index() {
        let doc = Document::new(book());
        let mut next = book();
        next.chapters.swap(0, 1);
        let mut p = Preview::new(&doc, next.clone(), String::new(), vec![], true, 0);
        p.toggle_skip(0, &doc);
        assert_eq!(p.next, next);
        assert!(p.skipped.is_empty());
    }
    #[test]
    fn preview_is_versioned_and_skips_selected_chapters() {
        let original = book();
        let mut doc = Document::new(original.clone());
        let mut next = book();
        next.chapters[0].body = "改\n".into();
        next.chapters[1].body = "次\n".into();
        let stale = Preview::new(&doc, next.clone(), String::new(), vec![], false, 0);
        let mut p = Preview::new(&doc, next, String::new(), vec![], false, 0);
        p.toggle_skip(1, &doc);
        assert_eq!(p.next.chapters[1], doc.book().chapters[1]);
        assert!(!p.changed_at(1));
        assert_eq!(p.next_change(0), Some(0));
        p.toggle_skip(0, &doc);
        assert_eq!(p.next_change(1), None);
        p.toggle_skip(0, &doc);
        p.toggle_skip(1, &doc);
        assert_eq!(p.next_change(0), Some(1));
        assert_eq!(p.next.chapters[1].body, "次\n");
        p.toggle_skip(1, &doc);
        let shown = p.next.clone();
        assert!(p.apply(&mut doc).unwrap());
        assert_eq!(doc.book(), &shown);
        assert_eq!(doc.book().chapters[1].body, "乙\n");
        assert!(stale.apply(&mut doc).is_err());
        assert!(doc.undo());
        assert_eq!(doc.book(), &original);
    }
}
