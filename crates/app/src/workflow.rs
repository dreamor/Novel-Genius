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
    skipped: std::collections::BTreeMap<usize, core::model::OwnedChapter>,
    metadata_changed: bool,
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
            metadata_changed: current.book().title != next.title
                || current.book().author != next.author,
            structural: structural || old.len() != next.chapters.len(),
            next,
            changed,
            label,
            examples,
            selected_before,
            skipped: Default::default(),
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

enum Action {
    Preview,
    PlanOnly,
    RulesOnly,
    PairsOnly,
    PinyinOnly,
    Apply,
    Export(PathBuf),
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
        self.selected = index;
        self.refresh(cx);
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
            self.selected = p.selected_before;
            self.refresh(cx);
            self.report("预览已放弃", cx);
        }
    }
    pub(super) fn preview_panel(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.preview.as_ref().expect("preview");
        let old = self.loaded.as_ref().unwrap().doc.book();
        let i = self.selected;
        let skip = p.skipped.contains_key(&i);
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
            .child(format!("跳过 {} 章 · 结构变更须整体确认", p.skipped.len()))
            .child(action(
                cx,
                "确认应用",
                p.metadata_changed || p.changed.len() > p.skipped.len(),
                Self::accept,
            ))
            .child(secondary_action(cx, "放弃 / 返回", true, Self::discard));
        if !diff.is_empty() {
            col = col.child(div().p_2().bg(rgb(0xfaf2de)).child(diff));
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
            |b| {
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
    /// 删除多选章节：逆序移除选中下标，预览确认；拒绝空选与全选（不得删空全书）。
    pub(super) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let remove: Vec<usize> = self.selected_set.iter().copied().collect();
        let count = self.active().map_or(0, |b| b.chapters.len());
        if remove.is_empty() {
            self.report("请先在目录中多选章节（Cmd 点击切换，Shift 点击选范围）", cx);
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
        self.organize(Action::PairsOnly, cx);
    }
    /// 拼音还原：仅用用户确认词表替换正文中带声调拼音，生成预览逐章确认。
    pub(super) fn apply_pinyin(&mut self, cx: &mut Context<Self>) {
        self.organize(Action::PinyinOnly, cx);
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
                v.audit_fixes = core::review::audit_fixes(&findings);
                v.audit_findings = findings
                    .into_iter()
                    .map(|f| (f.label.to_owned(), f.count, f.samples))
                    .collect();
                let hits: usize = v.audit_findings.iter().map(|(_, n, _)| n).sum();
                v.report(format!("快速审核：{hits} 处命中（只读，未改正文）"), cx);
            },
        );
    }
    /// 应用一条审核修复建议：Plan 类打补丁并预览；拼音类导入词表；结构类去重预览。
    pub(super) fn apply_audit_fix(&mut self, label: &'static str, cx: &mut Context<Self>) {
        use novel_genius_core::review::FixKind;
        let Some(fix) = self.audit_fixes.iter().find(|f| f.label == label).copied() else {
            return;
        };
        match fix.kind {
            FixKind::Plan => {
                if let Some(apply) = fix.apply {
                    apply(&mut self.plan);
                    self.settings_changed(cx);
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
            move |b| {
                let pipe = Pipeline::new().push(r?.compile()?);
                let input = b.to_text();
                let preview = pipe.preview_with_limits(
                    &input,
                    None,
                    Some(std::time::Duration::from_secs(30)),
                )?;
                let next = core::document::apply_stages(&b, &preview.stages())?;
                Ok((next, preview.summary(), preview.examples(16)))
            },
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
        self.organize(Action::PlanOnly, cx);
    }
    /// 应用命名方案预设（智能/保守/网文精校/Kindle），替换当前方案并触发自动保存。
    pub(super) fn apply_preset(&mut self, name: &'static str, cx: &mut Context<Self>) {
        if let Some(plan) = core::automation::preset_plan(name) {
            self.plan = plan;
            self.settings_changed(cx);
            self.report(format!("已切换到「{name}」方案"), cx);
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
        if self.pairs_enabled {
            self.review_pairs.clone()
        } else {
            Vec::new()
        }
    }
    pub(super) fn authorized_pinyin(&self) -> Vec<(String, String)> {
        if self.pinyin_enabled {
            self.pinyin_pairs.clone()
        } else {
            Vec::new()
        }
    }
    fn organize(&mut self, action: Action, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(l) = &self.loaded else { return };
        let book = l.doc.book().clone();
        let revision = l.doc.revision();
        let preview = !matches!(action, Action::Apply | Action::Export(_));
        let (plan, rules, pairs) = match action {
            Action::PlanOnly => (self.plan.clone(), RuleLibrary::default(), Vec::new()),
            Action::RulesOnly => (Plan::default(), self.rules.clone(), Vec::new()),
            Action::PairsOnly => (
                Plan::default(),
                RuleLibrary::default(),
                self.review_pairs.clone(),
            ),
            Action::PinyinOnly => (Plan::default(), RuleLibrary::default(), Vec::new()),
            _ => (
                self.plan.clone(),
                self.rules.clone(),
                self.authorized_pairs(),
            ),
        };
        let pinyin = match action {
            Action::PinyinOnly => self.pinyin_pairs.clone(),
            Action::Preview | Action::Apply | Action::Export(_) => self.authorized_pinyin(),
            _ => Vec::new(),
        };
        let export = match action {
            Action::Export(path) => Some((path, self.format.kinds(), self.export_options())),
            _ => None,
        };
        let converter = self.converter_path(cx);
        self.work(
            "按当前方案整理中…",
            cx,
            move || {
                let result = core::workflow::Workflow::new(&plan, &rules, pairs)?
                    .with_pinyin(pinyin)
                    .run(book)?;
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
                    return;
                }
                let lines = result.report.detail_lines();
                v.panel = Panel::Proof;
                match l.doc.commit(revision, result.book) {
                    Ok(true) => {
                        v.committed(&summary, cx);
                        v.last_result = Some((lines, output));
                    }
                    Ok(false) => v.report(summary, cx),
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
        let mut doc = Document::new(book());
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
        assert_eq!(doc.book(), &book());
    }
}
