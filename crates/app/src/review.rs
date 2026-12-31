//! 审核与审阅工作流：快速审核、精确字符定位、单点/同类最小修复预览、
//! 三级忽略（本次/本书/长期）与拼音建议入词表（报告 §6.2 / §7.1 模块拆分）。
use super::panels::{button, clickable, column, heading, note, pager, row};
use super::*;

/// NG-051/NG-071：白名单条目匹配，三级格式向后兼容：
/// - NG-071 单命中精度：`@@类别::起::止::行文本`，按类别+行文本+**行内字节区间**
///   精确匹配同一行内的某一处命中（同行多处命中各自独立，不再整行连带过滤）。
///   行文本提供上下文；按内容+区间匹配，章节重排不失效。
/// - NG-051 类别+内容：`类别::行文本`，匹配该类别下该行文本的全部命中。
/// - 旧格式整行文本（无 `::`）：匹配任意类别的该行。
fn whitelist_matches(
    entry: &str,
    label: &str,
    text: &str,
    span: Option<&std::ops::Range<usize>>,
) -> bool {
    if let Some(rest) = entry.strip_prefix("@@") {
        let parts: Vec<&str> = rest.splitn(4, "::").collect();
        if parts.len() == 4 {
            if let (Ok(s), Ok(e)) = (parts[1].parse::<usize>(), parts[2].parse::<usize>()) {
                return parts[0] == label && parts[3] == text && span == Some(&(s..e));
            }
        }
        return false;
    }
    match entry.split_once("::") {
        Some((l, t)) => l == label && t == text,
        None => entry == text,
    }
}

/// NG-071：由命中构造白名单条目。可精确定位（有 span）→单命中精度格式；
/// 无法单点定位的类别（括号/引号匹配、硬回车等）退回类别+行文本。
fn whitelist_entry(h: &core::review::AuditHit) -> String {
    let text = h.text.trim();
    match &h.span {
        Some(r) => format!("@@{}::{}::{}::{}", h.label, r.start, r.end, text),
        None => format!("{}::{}", h.label, text),
    }
}

impl AppView {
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
                let (hits, protected, by_label) = core::review::audit_hits_counted(&book);
                Ok((findings, hits, protected, by_label))
            },
            |v, (findings, hits, protected, by_label), cx| {
                // 修复建议仍按 quick_audit 原始检测生成（可用性不变）。
                v.audit.fixes = core::review::audit_fixes(&findings);
                // NG-104：分类计数与总数同一口径——按展开 span 数（含受保护排除），
                // 而非 quick_audit 的字符/行计数，使各类别之和恒等于检测总数。
                v.audit.findings = findings
                    .into_iter()
                    .enumerate()
                    .map(|(i, f)| {
                        (
                            f.label.to_owned(),
                            by_label.get(i).copied().unwrap_or(0),
                            f.samples,
                        )
                    })
                    .collect();
                let loaded = hits.len();
                v.audit.hits = hits
                    .into_iter()
                    .filter(|h| {
                        let t = h.text.trim();
                        let sp = h.span.as_ref();
                        !v.audit
                            .whitelist
                            .iter()
                            .any(|w| whitelist_matches(w, h.label, t, sp))
                            && !v
                                .audit
                                .global_whitelist
                                .iter()
                                .any(|w| whitelist_matches(w, h.label, t, sp))
                    })
                    .collect();
                v.audit.hit_page = 0;
                v.audit_focus = None;
                // NG-103/104：统计与命中清单同一口径（同一次逐 span 展开）。
                // 结构保护排除 = 展开时被保护结构跳过的命中数（核心同源返回），
                // 不再用快速审核计数减去命中数（两种口径相减会把计数单位差异、
                // 标题/重复章节名差异误算成「结构保护排除」）。
                // 已忽略 = 保护后命中 - 白名单过滤后；尚未加载 = 0（无截断）。
                v.audit.protected = protected;
                v.audit.ignored = loaded.saturating_sub(v.audit.hits.len());
                v.audit.not_loaded = 0;
                // 检测总数 = 保护后命中 + 受保护排除，恒等于 待处理+已忽略+保护排除+尚未加载。
                let total = loaded + protected;
                v.audit.total = total;
                v.report(
                    format!(
                        "快速审核：{total} 处检测 · 待处理 {} 处 · 已忽略 {} 处 · 结构保护排除 {} 处（只读，未改正文）",
                        v.audit.hits.len(),
                        v.audit.ignored,
                        v.audit.protected
                    ),
                    cx,
                );
            },
        );
    }
    /// 直接消费核心给出的字段+绝对字节范围（NG-021）：仅正文命中可字符高亮/修复。
    /// 不再用「含标题行号」换算正文行号、也不在正文里二次查找原文。
    fn hit_body_range(
        field: core::review::TextField,
        range: Option<&std::ops::Range<usize>>,
    ) -> Option<std::ops::Range<usize>> {
        match (field, range) {
            (core::review::TextField::Body, Some(r)) => Some(r.clone()),
            _ => None,
        }
    }
    /// 命中对应的正文行号（0 起），供阅读区滚动；标题命中或无区间回到首行。
    fn audit_body_line(
        &self,
        chapter: usize,
        field: core::review::TextField,
        range: Option<&std::ops::Range<usize>>,
    ) -> usize {
        if field != core::review::TextField::Body {
            return 0;
        }
        let Some(r) = range else { return 0 };
        let Some(snap) = self.loaded.as_ref().map(|l| l.doc.snapshot()) else {
            return 0;
        };
        let Some(c) = snap.chapters.get(chapter) else {
            return 0;
        };
        c.body[..r.start.min(c.body.len())].matches('\n').count()
    }
    /// 跳到审核问题所在章：行级滚动 + 命中字符范围高亮（报告 §6.2）。
    pub(super) fn jump_to_audit_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(h) = self.audit.hits.get(i) else {
            return;
        };
        let (chapter, label, line) = (h.chapter, h.label, h.line);
        let (field, range) = (h.field, h.range.clone());
        let focus = Self::hit_body_range(field, range.as_ref()).map(|r| (chapter, r));
        let body_line = self.audit_body_line(chapter, field, range.as_ref());
        self.select(chapter, cx);
        self.audit_focus = focus;
        self.scroll_reading_to_line(body_line);
        self.report(format!("{label} · 第 {} 章 第 {line} 行", chapter + 1), cx);
    }
    /// 跳到审阅词命中位置（报告 §6.2：词典扫描给出具体位置而不只是总数）。
    pub(super) fn jump_to_term_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(h) = self.processing.term_hits.get(i) else {
            return;
        };
        let (chapter, line, term) = (h.chapter, h.line, h.term.clone());
        let (field, range) = (h.field, h.range.clone());
        let focus = Self::hit_body_range(field, Some(&range)).map(|r| (chapter, r));
        let body_line = self.audit_body_line(chapter, field, Some(&range));
        self.select(chapter, cx);
        self.audit_focus = focus;
        self.scroll_reading_to_line(body_line);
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
        let Some(span) = h.span.clone() else {
            self.report("该项不支持单点修复，请用整类建议或人工处理", cx);
            return;
        };
        let Some(replacement) = core::review::replacement_for(h.label, &h.text[span.clone()])
        else {
            self.report("该处需人工复核（如合法人名间隔符），不提供默认删除", cx);
            return;
        };
        let Some(range) = Self::hit_body_range(h.field, h.range.as_ref()) else {
            self.report("命中在标题或无法精确定位，请人工处理", cx);
            return;
        };
        let chapter = h.chapter;
        let label = h.label;
        let line = h.line;
        let before = h.text[span].to_owned();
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
        let mut edits: Vec<(usize, std::ops::Range<usize>, String, String)> = Vec::new();
        let mut skipped = 0usize;
        for h in self.audit.hits.iter().filter(|h| h.label == label) {
            let one = h.span.clone().and_then(|span| {
                core::review::replacement_for(h.label, &h.text[span.clone()]).and_then(|rep| {
                    Self::hit_body_range(h.field, h.range.as_ref())
                        .map(|r| (h.chapter, r, rep, h.text[span].to_owned()))
                })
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
        let mut kept: Vec<(usize, std::ops::Range<usize>, String, String)> = Vec::new();
        for (ch, r, rep, before) in edits {
            if let Some((lch, lr, _, _)) = kept.last() {
                if *lch == ch && r.end > lr.start {
                    skipped += 1;
                    continue;
                }
            }
            kept.push((ch, r, rep, before));
        }
        self.preview_job(
            move |mut book| {
                // NG-043：逐处校验原文仍等于命中文字才替换；编辑后过期坐标
                // （区间越界/文字已变）拒绝提交，与单点修复同一保护。
                let mut applied = 0usize;
                let mut stale = 0usize;
                for (ch, r, rep, before) in kept {
                    let Some(body) = book.chapters.get_mut(ch).map(|c| &mut c.body) else {
                        stale += 1;
                        continue;
                    };
                    if body.get(r.clone()) == Some(before.as_str()) {
                        body.replace_range(r, &rep);
                        applied += 1;
                    } else {
                        stale += 1;
                    }
                }
                if applied == 0 {
                    return Err(core::Error::Edit(
                        "审核命中已过期（正文已修改），请重新审核后再修复".into(),
                    ));
                }
                let mut summary = format!("同类修复：{label} · {applied} 处");
                if skipped + stale > 0 {
                    summary.push_str(&format!("（另有 {} 处需人工/已过期）", skipped + stale));
                }
                Ok((
                    book,
                    summary,
                    vec![format!("共替换 {applied} 处，未套用排版方案")],
                ))
            },
            cx,
        );
    }
    /// 忽略本次审核问题（仅从当前清单移除，不改正文、不写白名单）。
    pub(super) fn ignore_audit_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.audit.hits.len() {
            self.audit.hits.remove(i);
            self.audit.ignored += 1;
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
            // NG-071：单命中精度——有 span 按行内区间精确过滤该处，无 span 退回
            // 类别+行文本（NG-051），避免整行/同类误过滤其他命中。
            let entry = whitelist_entry(h);
            if !text.is_empty() && !self.audit.whitelist.contains(&entry) {
                self.audit.whitelist.push(entry);
            }
            self.audit.hits.remove(i);
            self.audit.ignored += 1;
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
        // NG-071：长期白名单同样按单命中精度记录。
        let entry = whitelist_entry(h);
        if !text.is_empty() && !self.audit.global_whitelist.contains(&entry) {
            self.audit.global_whitelist.push(entry);
        }
        if let Err(e) = storage::save_global_whitelist(&self.audit.global_whitelist) {
            self.report(format!("长期白名单保存失败：{e}"), cx);
            return;
        }
        self.audit.hits.remove(i);
        self.audit.ignored += 1;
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
}

impl AppView {
    /// 快速审核面板：检测→建议修复→预览，问题清单点击跳转与三级忽略（报告 §6.2）。
    pub(super) fn audit_panel(&self, cx: &Context<Self>) -> gpui::Div {
        use super::core::review::FixKind;
        let has_book = self.loaded.is_some();
        let mut col = column()
            .child(heading("快速审核 · 18 项只读"))
            .child(note(
                "扫描防和谐间隔符/半角标点/硬回车/繁体/括号引号匹配/拼音/HTML 等，仅报告不改正文。",
            ))
            .child(row().child(button(cx, "快速审核", has_book, Self::run_audit)));
        if !self.audit.findings.is_empty() {
            // NG-103/104：标题总数与命中清单同源（展开总数），等于下方各项之和。
            let total = self.audit.total;
            col = col.child(note(format!(
                "共 {total} 处检测 · 待处理 {} 处 · 已忽略 {} 处 · 结构保护排除 {} 处（检测→建议修复→预览）：",
                self.audit.hits.len(),
                self.audit.ignored,
                self.audit.protected
            )));
            for fix in &self.audit.fixes {
                let entry = self.audit.findings.iter().find(|(l, _, _)| l == fix.label);
                let count = entry.map_or(0, |(_, n, _)| *n);
                col = col.child(note(format!("{} · {count}", fix.label)).text_color(rgb(0x975412)));
                if let Some((_, _, samples)) = entry {
                    for s in samples.iter().take(3) {
                        col = col.child(note(format!("  {s}")));
                    }
                }
                col = col.child(note(format!("  建议：{}", fix.description)));
                let label = fix.label;
                let (btn, enabled) = match fix.kind {
                    FixKind::Plan => ("应用并预览", has_book),
                    FixKind::Pinyin => ("导入拼音词表", true),
                    FixKind::Structural => ("删除重复章", has_book),
                    FixKind::Manual => ("仅人工复核", false),
                };
                col = col.child(row().child(button(cx, btn, enabled, move |v, cx| {
                    v.apply_audit_fix(label, cx)
                })));
                // 单点可修复标签：整批最小替换，一次预览（不套排版方案，报告 §6.2）。
                if core::review::single_fixable(fix.label) {
                    col = col.child(row().child(button(
                        cx,
                        "预览全部同类修复",
                        has_book,
                        move |v, cx| v.fix_audit_kind(label, cx),
                    )));
                }
                if fix.label == "拼音" {
                    col = col.child(row().child(button(
                        cx,
                        "全部加入拼音词表",
                        has_book,
                        Self::add_pinyin_from_hits,
                    )));
                }
            }
        }
        if !self.audit.hits.is_empty() {
            col = col
                .child(heading("问题清单 · 点击跳转"))
                .child(note(format!(
                    "共 {} 条：点击跳转并高亮命中字符；可修复此处，或按粒度忽略（本次/本书/长期）。",
                    self.audit.hits.len()
                )))
                .child(row().child(button(cx, "重新检查", has_book, Self::run_audit)));
            let (bar, range) = pager(
                cx,
                "audit-hits",
                self.audit.hits.len(),
                self.audit.hit_page,
                |v, n| v.audit.hit_page = n,
            );
            col = col.child(bar).children(range.map(|i| {
                let h = &self.audit.hits[i];
                let text = format!(
                    "{} · 第{}章 L{} · {}",
                    h.label,
                    h.chapter + 1,
                    h.line,
                    h.text
                );
                let is_pinyin = h.label == "拼音";
                let fixable = core::review::single_fix(h.label, &h.text).is_some();
                // 多候选拼音：列出每个多候选音节的全部汉字供用户挑选（报告 §6.2）。
                let cands: Vec<(String, &'static str)> = if is_pinyin {
                    core::review::pinyin_suggestion_pairs(&h.text)
                        .into_iter()
                        .filter(|(syl, _)| core::review::pinyin_candidates(syl).len() > 1)
                        .flat_map(|(syl, _)| {
                            core::review::pinyin_candidates(&syl)
                                .iter()
                                .map(move |han| (syl.clone(), *han))
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let item = note(text).p_2().rounded_md().w_full().bg(rgb(0xf8f2e8));
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w_full()
                    .child(clickable(cx, ("audit-hit", i), item, true, move |v, cx| {
                        v.jump_to_audit_hit(i, cx)
                    }))
                    .child(
                        row()
                            .flex_wrap()
                            .child(button(cx, "忽略本次", true, move |v, cx| {
                                v.ignore_audit_hit(i, cx)
                            }))
                            .child(button(cx, "忽略本书", true, move |v, cx| {
                                v.whitelist_audit_hit(i, cx)
                            }))
                            .child(button(cx, "长期白名单", true, move |v, cx| {
                                v.global_whitelist_audit_hit(i, cx)
                            }))
                            .when(fixable, |d| {
                                d.child(button(cx, "修复此处", true, move |v, cx| {
                                    v.fix_audit_hit(i, cx)
                                }))
                            })
                            .when(is_pinyin, |d| {
                                d.child(button(cx, "加入拼音词表", true, move |v, cx| {
                                    v.add_pinyin_from_hit(i, cx)
                                }))
                            }),
                    )
                    .when(!cands.is_empty(), |d| {
                        d.child(note(
                            "多候选拼音 · 点击选择汉字（加入词表后须启用并预览）：",
                        ))
                        .child(row().flex_wrap().children(
                            cands.into_iter().enumerate().map(|(j, (syl, han))| {
                                let label = format!("{syl}→{han}");
                                clickable(
                                    cx,
                                    ("pinyin-cand", i * 64 + j),
                                    note(label)
                                        .px_2()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(rgb(0xc9b28a)),
                                    true,
                                    move |v, cx| {
                                        v.add_pinyin_candidate(syl.clone(), han.to_owned(), cx)
                                    },
                                )
                            }),
                        ))
                    })
            }));
        }
        col
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NG-071：单命中精度格式按类别+行文本+行内区间精确匹配；NG-051 类别+内容
    /// 与旧整行格式向后兼容。
    #[test]
    fn whitelist_single_hit_precision_and_compat() {
        let span = 3..4;
        let line = "甲,乙,丙。";
        let precise = "@@半角标点符号::3::4::甲,乙,丙。";
        assert!(whitelist_matches(
            precise,
            "半角标点符号",
            line,
            Some(&span)
        ));
        // 同行另一处区间不匹配（单命中独立）。
        assert!(!whitelist_matches(
            precise,
            "半角标点符号",
            line,
            Some(&(7..8))
        ));
        // 无 span 不匹配单命中条目。
        assert!(!whitelist_matches(precise, "半角标点符号", line, None));
        // 类别不符不匹配。
        assert!(!whitelist_matches(precise, "干扰符", line, Some(&span)));
        // 行文本（上下文）不符不匹配。
        assert!(!whitelist_matches(
            precise,
            "半角标点符号",
            "甲,乙。",
            Some(&span)
        ));
        // NG-051 类别+内容：匹配该类别该行全部命中（不论区间）。
        let kind = "半角标点符号::甲,乙,丙。";
        assert!(whitelist_matches(kind, "半角标点符号", line, Some(&span)));
        assert!(whitelist_matches(kind, "半角标点符号", line, Some(&(7..8))));
        assert!(!whitelist_matches(kind, "干扰符", line, Some(&span)));
        // 旧整行格式：匹配任意类别该行。
        assert!(whitelist_matches(line, "半角标点符号", line, Some(&span)));
        assert!(whitelist_matches(line, "干扰符", line, None));
    }

    /// NG-071：可定位命中生成单命中精度条目；无法单点定位退回类别+行文本。
    #[test]
    fn whitelist_entry_uses_span_when_locatable() {
        let h = core::review::AuditHit {
            label: "半角标点符号",
            chapter: 0,
            line: 1,
            text: std::sync::Arc::from("甲,乙,丙。"),
            span: Some(3..4),
            field: core::review::TextField::Body,
            range: Some(3..4),
        };
        assert_eq!(whitelist_entry(&h), "@@半角标点符号::3::4::甲,乙,丙。");
        let mut h2 = h.clone();
        h2.span = None;
        assert_eq!(whitelist_entry(&h2), "半角标点符号::甲,乙,丙。");
    }
}
