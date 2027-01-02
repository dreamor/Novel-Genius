//! 校对预览：独立快照、行级差异、逐章跳过/逐处拒绝、确认提交与放弃
//! （报告 §4.2 / §7.1 模块拆分）。确认前绝不修改正式文档。
use super::panels::{button, note, row};
use super::workflow::OrganizeRecord;
use super::*;

pub(super) struct Preview {
    version: u64,
    pub next: std::sync::Arc<OwnedBook>,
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
    pub(super) organize: Option<OrganizeRecord>,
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
            next: std::sync::Arc::new(next),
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
    /// 「确认应用」按钮启用条件（NG-012）：元数据变化、结构变化（纯删除/重排
    /// 时 changed 可为空）或仍有未跳过的内容变化。渲染与测试共用此判定。
    /// NG-031：无变化的整理预览（organize 记录存在且无内容变化）也是有效的
    /// 「检查完成，未发现需要修改的内容」，允许确认继续制作。
    pub(super) fn confirm_enabled(&self) -> bool {
        self.metadata_changed
            || self.structure_changed
            || self.changed.len() > self.skipped.len()
            || (self.organize.is_some() && self.changed.is_empty())
    }
    fn toggle_skip(&mut self, i: usize, doc: &Document) {
        if self.structural
            || self.version != doc.revision()
            || self.changed.binary_search(&i).is_err()
        {
            return;
        }
        if let Some(edited) = self.skipped.remove(&i) {
            std::sync::Arc::make_mut(&mut self.next).chapters[i] = edited;
        } else {
            let edited = std::mem::replace(
                &mut std::sync::Arc::make_mut(&mut self.next).chapters[i],
                doc.book().chapters[i].clone(),
            );
            self.skipped.insert(i, edited);
        }
    }
    fn apply(self, doc: &mut Document) -> core::Result<bool> {
        // 预览书稿为共享 Arc：无其他持有者时零拷贝提交，否则才复制。
        let next = std::sync::Arc::try_unwrap(self.next).unwrap_or_else(|arc| (*arc).clone());
        doc.commit(self.version, next)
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
        if let Some(c) = std::sync::Arc::make_mut(&mut self.next).chapters.get_mut(i) {
            c.body = body;
        }
    }
    fn seg_rejected(&self, i: usize, seg: usize) -> bool {
        self.rejected.get(&i).is_some_and(|s| s.contains(&seg))
    }
}

impl AppView {
    pub(super) fn start_preview(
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
        // NG-151（四轮）：新预览即新正文版本——递增预览修订（旧选区坐标失效）。
        self.preview_rev = self.preview_rev.wrapping_add(1);
        self.refresh(cx);
        self.report("预览中 · 确认前不会修改正文", cx);
    }
    pub(super) fn accept(&mut self, cx: &mut Context<Self>) {
        let Some(mut preview) = self.preview.take() else {
            return;
        };
        // NG-159（五轮）：先校验后消费——所有可能失败的验证（结构/版本）
        // 发生在 take() 整理记录与 restore_audit_plan 之前；校验失败时预览
        // 连同 organize 记录原样保留（丢失记录会破坏重复整理防护）。
        // NG-145/157/158（四/五轮）：预览确认对**最终候选书稿**按操作意图做
        // 结构校验——用户可能在预览中拒绝了破坏性修改，最终结果恢复合法即
        // 允许确认。文本校对预览（structural=false）逐章比对（防跨章抵消）；
        // 章节集合编辑预览（structural=true）允许结构随整章增删移动。
        if let Some(l) = self.loaded.as_ref() {
            let intent = if preview.structural {
                core::epub::StructureIntent::ChapterSetEdit
            } else {
                core::epub::StructureIntent::TextCorrection
            };
            let violations =
                core::epub::chapter_structure_violation_count(l.doc.book(), &preview.next, intent);
            if violations > 0 {
                self.preview = Some(preview);
                self.report(
                    format!(
                        "结构校验未通过：图片/链接结构变化 {violations} 处，已拒绝确认；请在预览中拒绝该处修改或修正规则"
                    ),
                    cx,
                );
                return;
            }
        }
        // 校验通过后才恢复审核临时方案并消费整理记录。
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
                    rec.detail = label.clone();
                    self.last_organize = Some(rec);
                }
                self.record_processing("应用预览", &label);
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
    pub(super) fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.preview.take() {
            self.restore_audit_plan(cx);
            self.show_original = false;
            self.selected = p.selected_before;
            self.refresh(cx);
            self.report("预览已放弃", cx);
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
                            // NG-151/152（四轮）：整章跳过/恢复同样改变预览正文。
                            // NG-166（五轮）：锚点/拖选一并清理。
                            v.preview_rev = v.preview_rev.wrapping_add(1);
                            v.read_anchor = None;
                            v.read_selecting = false;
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
            .child(action(cx, "确认应用", p.confirm_enabled(), Self::accept))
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
                                            // NG-151/152（四轮）：预览正文变化——
                                            // 递增预览修订（选区版本键失效）并刷新
                                            // 统计（预览字数不再沿用初始值）。
                                            // NG-166（五轮）：锚点/拖选一并清理
                                            //（旧锚点经 Shift 扩选重新带入旧坐标）。
                                            v.preview_rev = v.preview_rev.wrapping_add(1);
                                            v.read_anchor = None;
                                            v.read_selecting = false;
                                            v.refresh_stats(cx);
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
    /// 后台生成预览快照：修订不一致时丢弃结果，绝不提交过期预览。
    pub(super) fn preview_job(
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> OwnedBook {
        OwnedBook::from_text("第1章 起\n甲\n第2章 承\n乙\n", "书", None, None).unwrap()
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
        let mut doc = Document::new(original.clone());
        let mut next = original.clone();
        next.chapters.remove(1); // 删除第2章
        let p = Preview::new(&doc, next, String::new(), vec![], true, 0);
        assert!(p.structural);
        // 第3章平移到下标1但内容未变：不应被标为「有变化」（报告 4.2 问题四）。
        assert!(!p.changed_at(1));
        assert!(p.changed.is_empty());
        // NG-012：纯删除 changed 为空，但结构变化必须允许确认应用。
        assert!(p.structure_changed);
        assert!(p.confirm_enabled());
        assert!(p.apply(&mut doc).unwrap());
        assert_eq!(doc.book().chapters.len(), 2);
        assert_eq!(doc.book().chapters[1].body, "丙\n");
        assert!(doc.undo());
        assert_eq!(doc.book(), &original);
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
        let mut doc = Document::new(book());
        // next 派生自同一书稿（章节稳定 ID 一致），仅重排顺序。
        let mut next = doc.book().clone();
        next.chapters.swap(0, 1);
        let mut p = Preview::new(&doc, next.clone(), String::new(), vec![], true, 0);
        p.toggle_skip(0, &doc);
        assert_eq!(*p.next, next);
        assert!(p.skipped.is_empty());
        // NG-012：纯重排必须允许确认，且提交后顺序为移动后的序列。
        assert!(p.structure_changed && p.changed.is_empty());
        assert!(p.confirm_enabled());
        assert!(p.apply(&mut doc).unwrap());
        assert_eq!(doc.book().chapters[0].title, "第2章 承");
        assert_eq!(doc.book().chapters[1].title, "第1章 起");
        assert!(doc.undo());
        assert_eq!(doc.book().chapters[0].title, "第1章 起");
    }

    /// NG-012 反例：内容变化全部被跳过且无结构/元数据变化时，确认按钮禁用。
    #[test]
    fn confirm_disabled_when_all_changes_skipped() {
        let doc = Document::new(book());
        let mut next = doc.book().clone();
        next.chapters[0].body = "改\n".into();
        let mut p = Preview::new(&doc, next, String::new(), vec![], false, 0);
        assert!(p.confirm_enabled());
        p.toggle_skip(0, &doc);
        assert!(!p.confirm_enabled());
        // 元数据变化单独即可确认（与内容跳过无关）。
        let mut meta = doc.book().clone();
        meta.title = "新书名".into();
        let p2 = Preview::new(&doc, meta, String::new(), vec![], false, 0);
        assert!(p2.metadata_changed && p2.confirm_enabled());
    }

    /// §7.4：预览书稿以 Arc 共享——阅读/切章零拷贝，
    /// 逐章跳过才写时复制，渲染层旧快照不受影响；确认时无其他持有者则零拷贝提交。
    #[test]
    fn preview_book_is_shared_until_copy_on_write() {
        let mut doc = Document::new(book());
        let mut next = doc.book().clone();
        next.chapters[0].body = "改\n".into();
        next.chapters[1].body = "改2\n".into();
        let mut p = Preview::new(&doc, next, String::new(), vec![], false, 0);
        assert_eq!(std::sync::Arc::strong_count(&p.next), 1);
        let shared = p.next.clone(); // 模拟渲染层持有的只读快照
        assert_eq!(std::sync::Arc::strong_count(&p.next), 2);
        let _ = &p.next.chapters[1]; // 切章阅读不触发复制
        assert_eq!(std::sync::Arc::strong_count(&p.next), 2);
        p.toggle_skip(0, &doc); // 写时复制
        assert_eq!(std::sync::Arc::strong_count(&p.next), 1);
        assert_eq!(shared.chapters[0].body, "改\n");
        assert_eq!(p.next.chapters[0].body, "甲\n");
        assert_eq!(p.next.chapters[1].body, "改2\n"); // 未跳过的变化保留
        drop(shared);
        // 第 2 章仍有变化：无其他持有者时零拷贝提交成功。
        assert!(p.apply(&mut doc).unwrap());
        assert_eq!(doc.book().chapters[0].body, "甲\n");
        assert_eq!(doc.book().chapters[1].body, "改2\n");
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
        let shown = (*p.next).clone();
        assert!(p.apply(&mut doc).unwrap());
        assert_eq!(doc.book(), &shown);
        assert_eq!(doc.book().chapters[1].body, "乙\n");
        assert!(stale.apply(&mut doc).is_err());
        assert!(doc.undo());
        assert_eq!(doc.book(), &original);
    }
}
