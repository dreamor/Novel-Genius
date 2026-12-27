//! 全文替换、规则及章节操作都先生成独立快照，确认时只提交一次。
use super::*;
use novel_genius_core::rules::{Pipeline, Rule};

pub(super) struct Preview {
    version: u64,
    pub next: OwnedBook,
    pub changed: Vec<usize>,
    label: String,
    examples: Vec<String>,
    structural: bool,
    skipped: std::collections::BTreeSet<usize>,
    selected_before: usize,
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
        let changed = (0..old.len().max(next.chapters.len()))
            .filter(|&i| old.get(i) != next.chapters.get(i))
            .collect();
        Self {
            version: current.revision(),
            next,
            changed,
            label,
            examples,
            structural,
            selected_before,
            skipped: Default::default(),
        }
    }
    fn apply(mut self, doc: &mut Document) -> core::Result<bool> {
        if doc.revision() != self.version {
            return Err(core::Error::Edit("预览过期，请重新检查".into()));
        }
        for i in self.skipped {
            self.next.chapters[i] = doc.book().chapters[i].clone();
        }
        doc.commit(self.version, self.next)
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

fn run_pipeline(
    book: OwnedBook,
    pipe: Pipeline,
    plan: Option<Plan>,
) -> core::Result<(OwnedBook, String, Vec<String>)> {
    let input = book.to_text();
    let preview =
        pipe.preview_with_limits(&input, None, Some(std::time::Duration::from_secs(30)))?;
    let mut summary = preview.summary();
    let examples = preview.examples(16);
    let mut next = core::document::apply_stages(&book, &preview.stages())?;
    if let Some(plan) = plan {
        let n = plan.apply(&mut next)?;
        summary.push_str(&format!("；排版改变 {n} 章"));
    }
    Ok((next, summary, examples))
}

fn excerpt(a: &str, b: &str) -> String {
    let start = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let pos = a[..start]
        .char_indices()
        .rev()
        .nth(11)
        .map_or(0, |(i, _)| i);
    let clip = |s: &str| {
        s[pos..]
            .chars()
            .take(48)
            .collect::<String>()
            .replace('\n', "↵")
            .replace('\t', "⇥")
            .replace(' ', "·")
            .replace('　', "□")
    };
    format!("原：{}\n新：{}", clip(a), clip(b))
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
        self.select(index, cx);
        self.report("预览中 · 确认前不会修改正文", cx);
    }
    fn accept(&mut self, cx: &mut Context<Self>) {
        let (Some(preview), Some(l)) = (self.preview.take(), self.loaded.as_mut()) else {
            return;
        };
        self.show_original = false;
        match preview.apply(&mut l.doc) {
            Ok(true) => self.committed("已应用，可撤销", cx),
            Ok(false) => self.report("未修改正文", cx),
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.preview.take() {
            self.show_original = false;
            self.select(p.selected_before, cx);
            self.report("预览已放弃", cx);
        }
    }
    pub(super) fn preview_panel(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.preview.as_ref().expect("preview");
        let old = self.loaded.as_ref().unwrap().doc.book();
        let i = self.selected;
        let skip = p.skipped.contains(&i);
        let mut diff = String::new();
        if let (Some(a), Some(b)) = (old.chapters.get(i), p.next.chapters.get(i)) {
            if a.heading != b.heading || a.title != b.title {
                diff = format!("标题：{} → {}\n", a.title, b.title);
            }
            if a.body != b.body {
                diff.push_str(&excerpt(&a.body, &b.body));
            }
        }
        let mut col = div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .child(format!(
                "{} → {} 章 · {} 项变化",
                old.chapters.len(),
                p.next.chapters.len(),
                p.changed.len()
            ))
            .child(p.label.clone())
            .child(action(
                cx,
                if self.show_original {
                    "查看结果"
                } else {
                    "查看原书"
                },
                true,
                |v, cx| {
                    v.show_original = !v.show_original;
                    v.select(v.selected, cx);
                },
            ))
            .child(action(
                cx,
                "下一处变化",
                !p.changed.is_empty(),
                |v, cx| {
                    if let Some(p) = &v.preview {
                        let n = p
                            .changed
                            .iter()
                            .find(|&&x| x > v.selected)
                            .copied()
                            .unwrap_or(p.changed[0]);
                        v.show_original = n >= p.next.chapters.len();
                        v.select(n, cx);
                    }
                },
            ))
            .when(!p.structural, |d| {
                d.child(action(
                    cx,
                    if skip {
                        "恢复本章改动"
                    } else {
                        "跳过本章"
                    },
                    p.changed.binary_search(&i).is_ok(),
                    move |v, cx| {
                        if let Some(p) = &mut v.preview {
                            if !p.skipped.remove(&i) {
                                p.skipped.insert(i);
                            }
                            cx.notify();
                        }
                    },
                ))
            })
            .child(format!("跳过 {} 章 · 结构变更须整体确认", p.skipped.len()))
            .child(action(
                cx,
                "确认应用",
                p.changed.len() > p.skipped.len(),
                Self::accept,
            ))
            .child(action(cx, "放弃 / 返回", true, Self::discard));
        if !diff.is_empty() {
            col = col.child(div().p_2().bg(rgb(0xfaf2de)).child(diff));
        }
        for s in &p.examples {
            col = col.child(div().p_2().bg(rgb(0xeaf2ee)).child(s.clone()));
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
        self.editor
            .update(cx, |e, cx| e.set_value(self.draft.clone(), cx));
        self.edit_mode = true;
        self.report("正在编辑当前章 · 结束编辑前不能换书或切章", cx);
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
                self.draft.clear();
                self.committed("本章已保存到工作区", cx);
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    pub(super) fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.edit_mode = false;
        self.draft.clear();
        self.save_recovery(cx);
        self.report("已放弃本章草稿", cx);
    }
    fn committed(&mut self, msg: &str, cx: &mut Context<Self>) {
        self.refresh(cx);
        self.save_recovery(cx);
        self.report(msg, cx);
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
        op: impl FnOnce(&mut OwnedBook) -> core::Result<()>,
        cx: &mut Context<Self>,
    ) {
        if !self.idle() {
            return;
        }
        let Some(l) = &self.loaded else {
            return;
        };
        let mut next = l.doc.book().clone();
        match op(&mut next) {
            Ok(()) => self.start_preview(
                next,
                "请核对调整前后的章节和正文，删除或重新切分不得自动确认。".into(),
                vec![],
                true,
                cx,
            ),
            Err(e) => self.report(e.to_string(), cx),
        }
    }
    pub(super) fn split_chapter(&mut self, cx: &mut Context<Self>) {
        let i = self.selected;
        let Ok(n) = self.split_line.read(cx).value().trim().parse::<usize>() else {
            self.report("请输入正文行号", cx);
            return;
        };
        self.chapter_op(
            |b| {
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
        self.chapter_op(|b| b.rename(i, &name), cx);
    }
    pub(super) fn renumber(&mut self, cx: &mut Context<Self>) {
        let Ok(start) = self.renumber_start.read(cx).value().trim().parse() else {
            self.report("请输入非负整数", cx);
            return;
        };
        let reset = self.reset_volume;
        self.chapter_op(|b| heading::renumber(b, start, reset), cx);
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
    pub(super) fn resplit_pattern(&mut self, cx: &mut Context<Self>) {
        let p = self.chapter_pattern.read(cx).value().trim().to_owned();
        let a = self.chapter_additional.read(cx).value().trim().to_owned();
        self.chapter_op(
            |b| {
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
        let pairs = self.review_pairs.clone();
        if pairs.is_empty() {
            self.report("请先导入错字/敏感词替换对", cx);
            return;
        }
        self.preview_job(
            move |mut b| {
                let mut n = 0;
                for c in &mut b.chapters {
                    for (wrong, right) in &pairs {
                        let count = c.body.matches(wrong.as_str()).count();
                        if count > 0 {
                            c.body = c.body.replace(wrong.as_str(), right);
                            n += count;
                        }
                    }
                }
                Ok((b, format!("词对替换 {n} 处（仅正文）"), vec![]))
            },
            cx,
        );
    }
    /// 快速审核（18 项只读审计）：后台扫描当前书，报告命中与样例，不改正文。
    pub(super) fn run_audit(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let book = l.doc.book().clone();
        self.work(
            "快速审核中…",
            cx,
            move || Ok(core::review::quick_audit(&book.to_text())),
            |v, findings, cx| {
                v.audit_findings = findings
                    .into_iter()
                    .map(|f| (f.label.to_owned(), f.count, f.samples))
                    .collect();
                let hits: usize = v.audit_findings.iter().map(|(_, n, _)| n).sum();
                v.report(format!("快速审核：{hits} 处命中（只读，未改正文）"), cx);
            },
        );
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
        self.chapter_op(
            |b| {
                *b = OwnedBook::split_by_length(&b.to_text(), &b.title, b.author.as_deref(), n)?;
                Ok(())
            },
            cx,
        );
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
    pub(super) fn find(&mut self, cx: &mut Context<Self>) {
        self.match_count = None;
        let r = search_rule(self.search_field.read(cx).value(), None, self.use_regex);
        let Some(l) = &self.loaded else {
            return;
        };
        let book = l.doc.book().clone();
        self.work(
            "查找中…",
            cx,
            move || {
                let p = Pipeline::new().push(r?.compile()?);
                let src = book.to_text();
                let preview = p.preview(&src)?;
                Ok(preview.stats().highlights)
            },
            |v, n, cx| {
                v.match_count = Some(n);
                v.report(format!("命中 {n} 处"), cx);
            },
        );
    }
    pub(super) fn replace_all(&mut self, cx: &mut Context<Self>) {
        let r = search_rule(
            self.search_field.read(cx).value(),
            Some(self.replace_field.read(cx).value()),
            self.use_regex,
        );
        self.preview_job(
            move |b| run_pipeline(b, Pipeline::new().push(r?.compile()?), None),
            cx,
        );
    }
    pub(super) fn review_scan(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let book = l.doc.book().clone();
        let terms = self.review_terms.clone();
        self.work(
            "词典扫描中…",
            cx,
            move || {
                let text = book.to_text();
                let mut n = 0;
                for term in terms {
                    n += text.matches(&term).count();
                }
                Ok(n)
            },
            |v, n, cx| {
                v.review_count = Some(n);
                v.report(format!("审阅命中 {n} 处，未改正文"), cx);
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
        let book = l.doc.book().clone();
        let revision = l.doc.revision();
        self.work(
            "正在生成校对预览…",
            cx,
            move || job(book),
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
        let plan = self.plan.clone();
        self.preview_job(
            move |mut b| {
                let n = plan.apply(&mut b)?;
                Ok((b, format!("排版改变 {n} 章，未执行规则库"), vec![]))
            },
            cx,
        );
    }
    fn rules_with(&mut self, plan: Option<Plan>, cx: &mut Context<Self>) {
        let library = self.rules.clone();
        self.preview_job(
            move |book| {
                let (p, errors) = library.to_pipeline();
                if !errors.is_empty() {
                    return Err(core::Error::Edit(errors.join("；")));
                }
                run_pipeline(book, p, plan)
            },
            cx,
        );
    }
    pub(super) fn auto_preview(&mut self, cx: &mut Context<Self>) {
        self.rules_with(Some(self.plan.clone()), cx);
    }
    /// 一键自动整理：安全流水线（基础排版+规范化+按章号重排）一次提交，可整体撤销，
    /// 不逐步预览、不改原文件。不含广告删除/屏蔽码/导入规则/重编号（需显式授权）。
    pub(super) fn auto_organize(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(l) = &self.loaded else {
            return;
        };
        let book = l.doc.book().clone();
        let revision = l.doc.revision();
        self.work(
            "自动整理中…",
            cx,
            move || {
                let mut next = book;
                let (formatted, moved) = core::automation::auto_organize(&mut next)?;
                Ok((next, formatted, moved))
            },
            move |v, (next, formatted, moved), cx| {
                let Some(l) = &mut v.loaded else {
                    return;
                };
                if l.doc.revision() != revision {
                    v.report("文档已变化，已取消自动整理", cx);
                    return;
                }
                match l.doc.commit(revision, next) {
                    Ok(true) => v.committed(
                        &format!("自动整理：排版 {formatted} 章 + 重排 {moved} 章，可撤销"),
                        cx,
                    ),
                    Ok(false) => v.report("自动整理：无需改动", cx),
                    Err(e) => v.report(e.to_string(), cx),
                }
            },
        );
    }
    pub(super) fn rule_preview(&mut self, cx: &mut Context<Self>) {
        self.rules_with(None, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn book() -> OwnedBook {
        OwnedBook::from_text("第1章 起\n甲\n第2章 承\n乙\n", "书", None, None).unwrap()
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
    fn preview_is_versioned_and_skips_selected_chapters() {
        let mut doc = Document::new(book());
        let mut next = book();
        next.chapters[0].body = "改\n".into();
        next.chapters[1].body = "次\n".into();
        let stale = Preview::new(&doc, next.clone(), String::new(), vec![], false, 0);
        let mut p = Preview::new(&doc, next, String::new(), vec![], false, 0);
        p.skipped.insert(1);
        assert!(p.apply(&mut doc).unwrap());
        assert_eq!(doc.book().chapters[1].body, "乙\n");
        assert!(stale.apply(&mut doc).is_err());
        assert!(doc.undo());
        assert_eq!(doc.book(), &book());
    }
}
