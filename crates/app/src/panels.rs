//! 右侧工具面板。所有改书操作交给 AppView，预览确认时由主视图接管。
use super::*;

pub(super) fn column() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .gap_3()
}

pub(super) fn row() -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .gap_1()
}

pub(super) fn heading(label: &str) -> gpui::Div {
    div()
        .mt_2()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(TEXT))
        .child(label.to_owned())
}

pub(super) fn note(text: impl Into<String>) -> gpui::Div {
    div()
        .min_w_0()
        .max_w_full()
        .text_size(px(12.))
        .line_height(px(18.))
        .whitespace_normal()
        .text_color(rgb(MUTED))
        .child(text.into())
}

fn pill(label: &'static str, active: bool) -> gpui::Div {
    div()
        .px_2()
        .h(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(12.))
        .line_height(px(18.))
        .border_2()
        .border_color(rgb(if active { 0xbad2c8 } else { BORDER }))
        .bg(rgb(if active { SELECTED } else { SURFACE }))
        .text_color(rgb(if active { ACCENT } else { TEXT }))
        .child(label)
}

// 禁用时不注册监听器；使用完整点击，避免拖动和滚动时误触。
pub(super) fn clickable(
    cx: &Context<AppView>,
    id: impl Into<gpui::ElementId>,
    body: gpui::Div,
    enabled: bool,
    run: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let run = std::sync::Arc::new(run);
    let key_run = run.clone();
    let item = body.id(id);
    if enabled {
        item.cursor_pointer()
            .focusable()
            .focus_visible(|s| s.border_color(rgb(0x8a5a14)).border_2())
            .on_key_down(cx.listener(move |view, event, _, cx| {
                if activates(event) {
                    key_run(view, cx);
                    cx.stop_propagation();
                }
            }))
            .hover(|s| s.opacity(0.82))
            .on_click(cx.listener(move |view, _, _, cx| run(view, cx)))
    } else {
        item.opacity(0.5)
    }
}

pub(super) fn button(
    cx: &Context<AppView>,
    label: &'static str,
    enabled: bool,
    run: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let body = div()
        .h(px(32.))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if enabled { TEXT } else { 0x87918c }))
        .border_2()
        .border_color(rgb(if enabled { BORDER } else { 0xe8edea }))
        .bg(rgb(if enabled { SURFACE } else { CANVAS }))
        .child(label);
    clickable(cx, label, body, enabled, run)
}

fn checkbox(label: &'static str, on: bool) -> gpui::Div {
    let mark = div()
        .w(px(16.))
        .h(px(16.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(if on { ACCENT } else { 0x9eaaa4 }))
        .bg(rgb(if on { ACCENT } else { SURFACE }))
        .text_color(rgb(0xffffff))
        .text_size(px(11.))
        .child(if on { "✓" } else { "" });
    div()
        .min_h(px(30.))
        .flex()
        .items_center()
        .gap_2()
        .pr_2()
        .flex_shrink_0()
        .text_size(px(12.))
        .text_color(rgb(TEXT))
        .child(mark)
        .child(label)
}

fn toggle(
    cx: &Context<AppView>,
    label: &'static str,
    on: bool,
    set: impl Fn(&mut AppView) + 'static,
) -> gpui::Stateful<gpui::Div> {
    clickable(cx, label, checkbox(label, on), true, move |view, cx| {
        set(view);
        view.settings_changed(cx);
    })
}

fn choice(
    cx: &Context<AppView>,
    label: &'static str,
    active: bool,
    set: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    clickable(cx, label, pill(label, active), true, set)
}

fn choices<T: Clone + PartialEq + 'static>(
    cx: &Context<AppView>,
    label: &'static str,
    current: T,
    values: impl IntoIterator<Item = (&'static str, T)>,
    set: fn(&mut AppView, T),
) -> gpui::Div {
    column()
        .gap_1()
        .child(note(label))
        .child(
            row()
                .id(label)
                .children(values.into_iter().map(|(name, value)| {
                    choice(cx, name, current == value, move |view, cx| {
                        set(view, value.clone());
                        view.settings_changed(cx);
                    })
                })),
        )
}

fn spacing(
    cx: &Context<AppView>,
    label: &'static str,
    current: Option<usize>,
    set: fn(&mut Plan, Option<usize>),
) -> gpui::Div {
    let n = current.unwrap_or(0);
    column().gap_1().child(note(label)).child(
        row()
            .id(label)
            .child(choice(cx, "保留", current.is_none(), move |v, cx| {
                set(&mut v.plan, None);
                v.settings_changed(cx);
            }))
            .children(["0", "1", "2"].into_iter().enumerate().map(|(i, name)| {
                choice(cx, name, current == Some(i), move |v, cx| {
                    set(&mut v.plan, Some(i));
                    v.settings_changed(cx);
                })
            }))
            .child(button(cx, "−", n > 0, move |v, cx| {
                set(&mut v.plan, Some(n - 1));
                v.settings_changed(cx);
            }))
            .child(note(
                current.map_or_else(|| "原样".into(), |n| format!("{n} 行")),
            ))
            .child(button(cx, "+", n < 16, move |v, cx| {
                set(&mut v.plan, Some(n + 1));
                v.settings_changed(cx);
            })),
    )
}

// 只构建当前页，页码在导入、换书、撤销使总数缩小时也不越界。
pub(super) fn pager(
    cx: &Context<AppView>,
    id: &'static str,
    count: usize,
    page: usize,
    set: fn(&mut AppView, usize),
) -> (gpui::Div, std::ops::Range<usize>) {
    const SIZE: usize = 8;
    let last = count.saturating_sub(1) / SIZE;
    let page = page.min(last);
    let start = page * SIZE;
    let go = |name, dest| {
        button(cx, name, page != dest, move |v, cx| {
            set(v, dest);
            cx.notify();
        })
    };
    let bar = div().when(last > 0, |d| {
        d.child(
            row()
                .id(id)
                .child(go("首页", 0))
                .child(go("上页", page.saturating_sub(1)))
                .child(note(format!("{} / {}", page + 1, last + 1)))
                .child(go("下页", (page + 1).min(last)))
                .child(go("末页", last)),
        )
    });
    (bar, start..(start + SIZE).min(count))
}

impl AppView {
    pub(super) fn render_panel(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        // 简洁模式下专业面板不可达，回落到校对页。
        let panel = if self.simple_mode
            && !matches!(
                self.panel,
                Panel::Proof | Panel::Book | Panel::Export | Panel::Project
            ) {
            Panel::Proof
        } else {
            self.panel
        };
        let body = match panel {
            Panel::Proof => self.proof_panel(cx),
            Panel::Rules => self.rules_panel(cx),
            Panel::Chapters => self.chapters_panel(cx),
            Panel::Book => self.book_panel(cx),
            Panel::Export => self.export_panel(cx),
            Panel::Project => self.project_panel(cx),
            Panel::Batch => self.batch_panel(cx),
        };
        // 面板内容独立滚动，固定标签不会随内容移出视口。
        div()
            .id(("tools", panel as usize))
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .child(body.pb_4().pr_1())
    }

    fn proof_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let doc = self.loaded.as_ref().map(|l| &l.doc);
        let has_book = doc.is_some();
        let p = &self.plan;
        let mut flags = row();
        type Flag = fn(&mut Plan) -> &mut bool;
        let switches: [(&str, bool, Flag); 10] = [
            ("按章号安全重排", p.reorder, |p| &mut p.reorder),
            ("去行尾空白", p.trim_trailing, |p| &mut p.trim_trailing),
            ("解码汉字实体", p.decode_han, |p| &mut p.decode_han),
            ("压缩汉字间空格", p.compact_han, |p| {
                &mut p.compact_han
            }),
            ("句号分段", p.split_sentences, |p| {
                &mut p.split_sentences
            }),
            ("规范省略号", p.normalize_ellipsis, |p| {
                &mut p.normalize_ellipsis
            }),
            ("规范破折号", p.normalize_dash, |p| {
                &mut p.normalize_dash
            }),
            ("直引号转弯引号", p.normalize_quotes, |p| {
                &mut p.normalize_quotes
            }),
            ("标点连击归一", p.normalize_punct_runs, |p| {
                &mut p.normalize_punct_runs
            }),
            ("去屏蔽码 · 高风险", p.restore_mask, |p| {
                &mut p.restore_mask
            }),
        ];
        for (name, on, field) in switches {
            flags = flags.child(toggle(cx, name, on, move |v| *field(&mut v.plan) = !on));
        }
        column()
            .child(note(&self.status))
            .when(!self.simple_mode, |d| {
                d.child(note("输入编码 · 仅下次打开 TXT 生效，之后恢复自动"))
            .child(
                row().id("input-encoding").children(
                    [
                        ("自动", None),
                        ("UTF-8", Some(text::Encoding::Utf8)),
                        ("GB18030", Some(text::Encoding::Gb18030)),
                        ("BIG5", Some(text::Encoding::Big5)),
                        ("UTF-16LE", Some(text::Encoding::Utf16Le)),
                        ("UTF-16BE", Some(text::Encoding::Utf16Be)),
                    ]
                    .into_iter()
                    .map(|(name, enc)| {
                        // 一次性打开选项，不触发当前书籍的自动保存。
                        let chip = pill(name, self.input_encoding == enc);
                        clickable(cx, name, chip, true, move |v, cx| {
                            v.input_encoding = enc;
                            cx.notify();
                        })
                    }),
                ),
            )
            })
            .child(heading("方案预设 · 一键日常"))
            .child(note(
                "智能整理（推荐）：清洗+排版+标题规范化+章节整理；保守整理：仅修明确格式、不动版式；网文精校：智能+屏蔽码/句号分段（配合已授权规则）；Kindle成书：智能整理并切换 EPUB+MOBI 输出（需 Calibre）。",
            ))
            .child(
                row()
                    .child(button(cx, "智能整理", true, |v, cx| v.apply_preset("智能整理", cx)))
                    .child(button(cx, "保守整理", true, |v, cx| v.apply_preset("保守整理", cx)))
                    .child(button(cx, "网文精校", true, |v, cx| v.apply_preset("网文精校", cx)))
                    .child(button(cx, "Kindle成书", true, |v, cx| v.apply_preset("Kindle成书", cx))),
            )
            .child(heading("当前方案 · 自动整理与批处理共用"))
            .child(note(format!(
                "已启用规则 {} 条，删除词 {} 条，错字词对 {} 条，拼音还原 {} 对。导出：TXT + {} + 报告。",
                self.rules.rules.iter().filter(|r| r.enabled).count(),
                if self.rules.literals_enabled {
                    self.rules.literals.len()
                } else {
                    0
                },
                if self.processing.pairs_enabled {
                    self.processing.review_pairs.len()
                } else {
                    0
                },
                if self.processing.pinyin_enabled {
                    self.processing.pinyin_pairs.len()
                } else {
                    0
                },
                self.export.format.label()
            )))
            .child(
                row()
                    .child(button(cx, "整理预览", has_book, Self::auto_preview))
                    .child(button(cx, "编辑本章", has_book, Self::begin_edit)),
            )
            .child(heading("查找替换 · Enter 查找 · F3 下一处"))
            .child(self.search_field.clone())
            .child(self.replace_field.clone())
            .child(
                row()
                    .child(clickable(
                        cx,
                        "regex",
                        checkbox("正则", self.use_regex),
                        true,
                        |v, cx| {
                            v.use_regex = !v.use_regex;
                            v.invalidate_search();
                            cx.notify();
                        },
                    ))
                    .child(clickable(
                        cx,
                        "current-chapter",
                        checkbox("仅当前章", self.search.current_only),
                        true,
                        |v, cx| {
                            v.search.current_only = !v.search.current_only;
                            v.invalidate_search();
                            cx.notify();
                        },
                    ))
                    .child(button(cx, "查找", has_book, Self::find))
                    .child(button(cx, "预览全部替换", has_book, Self::replace_all))
                    .when_some(self.search.match_count, |r, n| {
                        r.child(note(format!("命中 {n} 处")))
                    }),
            )
            .when(!self.search.matches.is_empty(), |d| {
                d.child(self.search_results(cx))
            })
            .child(
                row()
                    .child(button(
                        cx,
                        "撤销",
                        doc.is_some_and(|d| d.can_undo()),
                        Self::undo_edit,
                    ))
                    .child(button(
                        cx,
                        "重做",
                        doc.is_some_and(|d| d.can_redo()),
                        Self::redo_edit,
                    ))
                    .child(note(
                        "Cmd/Ctrl+Z：非编辑态撤销整理事务，编辑态仅撤销章内草稿，输入框内撤销输入。",
                    )),
            )
            .when(!self.simple_mode, |d| {
                d.child(heading("自动排版方案"))
            .child(note(
                "保守排版和全关会停用规则、删除清单、替换对与拼音词表，不删除已导入的内容。",
            ))
            .child(
                row()
                    .child(button(cx, "智能整理", true, |v, cx| {
                        v.plan = core::automation::auto_plan();
                        v.settings_changed(cx);
                    }))
                    .child(button(cx, "保守排版", true, |v, cx| {
                        v.disable_all_processing(Plan::standard(), cx);
                    }))
                    .child(button(cx, "全关", true, |v, cx| {
                        v.disable_all_processing(Plan::default(), cx);
                    }))
                    .child(button(cx, "导入方案", true, Self::import_plan))
                    .child(button(cx, "导出方案", true, Self::export_plan)),
            )
            .child(flags)
            .when(p.restore_mask, |d| {
                d.child(
                    note("将删除汉字间的单个星号、竖线或尖号，请逐项复核。")
                        .text_color(rgb(0xa34a17)),
                )
            })
            .child(choices(
                cx,
                "标点",
                p.punctuation,
                [
                    ("保留", Punctuation::Keep),
                    ("中文", Punctuation::Chinese),
                    ("半角", Punctuation::Ascii),
                ],
                |v, n| v.plan.punctuation = n,
            ))
            .child(choices(
                cx,
                "正文数字",
                p.digits,
                [
                    ("保留", Punctuation::Keep),
                    ("全角", Punctuation::Chinese),
                    ("半角", Punctuation::Ascii),
                ],
                |v, n| v.plan.digits = n,
            ))
            .child(choices(
                cx,
                "正文英文",
                p.letters,
                [
                    ("保留", Punctuation::Keep),
                    ("全角", Punctuation::Chinese),
                    ("半角", Punctuation::Ascii),
                ],
                |v, n| v.plan.letters = n,
            ))
            .child(choices(
                cx,
                "正文缩进",
                p.indent.clone(),
                [
                    ("保留", None),
                    ("顶格", Some(String::new())),
                    ("全角×2", Some("　　".into())),
                    ("半角×4", Some("    ".into())),
                    ("Tab", Some("\t".into())),
                ],
                |v, n| v.plan.indent = n,
            ))
            .child(choices(
                cx,
                "硬回车续行 · 智能识别等宽断行，或指定上行字数阈值",
                (p.detect_wrap && p.join_after.is_none(), p.join_after),
                [
                    ("关闭", (false, None)),
                    ("智能", (true, None)),
                    ("20", (false, Some(20))),
                    ("30", (false, Some(30))),
                    ("40", (false, Some(40))),
                    ("60", (false, Some(60))),
                    ("80", (false, Some(80))),
                ],
                |v, (detect, limit)| {
                    v.plan.detect_wrap = detect;
                    v.plan.join_after = limit;
                },
            ))
            .when_some(p.join_after, |d, n| {
                d.child(note(format!("阈值 {n} 字，不跨空行或标题续行。")))
            })
            .child(spacing(
                cx,
                "正文段间空行",
                p.paragraph_blank_lines,
                |p, n| p.paragraph_blank_lines = n,
            ))
            .child(choices(
                cx,
                "简繁转换 · 字级映射，一简多繁需复核",
                p.convert,
                [
                    ("关闭", None),
                    ("简→繁", Some(Variant::Traditional)),
                    ("繁→简", Some(Variant::Simplified)),
                ],
                |v, n| v.plan.convert = n,
            ))
            .when(p.convert == Some(Variant::Traditional), |d| {
                d.child(toggle(
                    cx,
                    "词组消歧（保守 curated，部分覆盖，非 OpenCC）",
                    p.convert_phrases,
                    |v| v.plan.convert_phrases = !v.plan.convert_phrases,
                ))
                .child(note(
                    "仅简→繁生效：头发/皇后/山谷等按词组纠正；未覆盖词仍走字级映射，需复核。",
                ))
            })
            .child(self.title_options(cx))
            .child(self.plan_actions(cx))
            })
            .child(self.result_panel(cx))
            .child(self.audit_panel(cx))
    }

    fn result_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let Some(result) = &self.last_result else {
            return column();
        };
        let mut col = column()
            .child(heading("整理结果"))
            .children(result.lines.iter().map(|l| note(l.clone())));
        if let Some(dir) = &result.output {
            col = col
                .child(note(format!("输出目录：{}", dir.display())))
                .child(note(
                    "产物：book.txt · book.epub · report.json（Kindle 格式另需 Calibre）",
                ));
            let dir = dir.clone();
            let epub = dir.join("book.epub");
            let epub_ok = epub.is_file();
            col = col
                .child(row().child(button(cx, "打开输出目录", true, move |v, cx| {
                    v.open_output_dir(dir.clone(), cx)
                })))
                .child(row().child(button(
                    cx,
                    "用系统阅读器打开 EPUB",
                    epub_ok,
                    move |v, cx| v.open_epub(epub.clone(), cx),
                )))
                .when(epub_ok, |d| {
                    d.child(note(
                        "EPUB 回读检查通过：元数据、阅读顺序、目录、章节标题与逐段正文。",
                    ))
                });
        }
        // 「撤销整理」只针对本次整理事务：文档此后有任何新修改即过期，
        // 不得再提供会撤掉无关手工编辑的入口。
        let undo_ok = self
            .loaded
            .as_ref()
            .is_some_and(|l| super::workflow::result_undo_available(result, &l.doc, self.idle()));
        let stale = result.committed
            && self
                .loaded
                .as_ref()
                .is_some_and(|l| l.doc.revision() != result.revision);
        col.when(stale, |d| {
            d.child(
                note("文档已有新修改，此结果已过期，不能直接撤销整理；如需回退请用普通撤销逐步操作。")
                    .text_color(rgb(0xa34a17)),
            )
        })
        .when(!result.committed, |d| {
            d.child(note("本次未修改正文，无需撤销。"))
        })
        .child(
            row()
                .child(button(cx, "撤销整理", undo_ok, Self::undo_edit))
                .child(button(cx, "关闭结果", true, |v, cx| {
                    v.last_result = None;
                    cx.notify();
                })),
        )
    }

    fn audit_panel(&self, cx: &Context<Self>) -> gpui::Div {
        use super::core::review::FixKind;
        let has_book = self.loaded.is_some();
        let mut col = column()
            .child(heading("快速审核 · 18 项只读"))
            .child(note(
                "扫描防和谐间隔符/半角标点/硬回车/繁体/括号引号匹配/拼音/HTML 等，仅报告不改正文。",
            ))
            .child(row().child(button(cx, "快速审核", has_book, Self::run_audit)));
        if !self.audit.findings.is_empty() {
            let hits: usize = self.audit.findings.iter().map(|(_, n, _)| n).sum();
            col = col.child(note(format!("共 {hits} 处命中（检测→建议修复→预览）：")));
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

    fn title_options(&self, cx: &Context<Self>) -> gpui::Div {
        column()
            .child(heading("标题规范化"))
            .child(choices(
                cx,
                "不重编号，保留章号数值和副标题",
                self.plan.numbers,
                [
                    ("关闭", None),
                    ("仅整理间距", Some(NumberStyle::Keep)),
                    ("半角数字", Some(NumberStyle::Arabic)),
                    ("中文数字", Some(NumberStyle::Chinese)),
                    ("全角数字", Some(NumberStyle::FullWidth)),
                ],
                |v, n| v.plan.numbers = n,
            ))
            .child(spacing(
                cx,
                "标题前后空行",
                self.plan.blank_lines,
                |p, n| p.blank_lines = n,
            ))
    }

    fn plan_actions(&self, cx: &Context<Self>) -> gpui::Div {
        let valid = self.loaded.is_some() && self.plan.validate().is_ok();
        column()
            .gap_1()
            .when_some(self.plan.validate().err(), |d, e| {
                d.child(note(e.to_string()).text_color(rgb(0xa34a17)))
            })
            .child(
                row()
                    .child(button(cx, "仅预览排版", valid, Self::proof_preview))
                    .child(button(cx, "预览完整整理", valid, Self::auto_preview)),
            )
    }

    fn rule_summary(&self) -> String {
        let active = self.rules.rules.iter().filter(|r| r.enabled).count();
        let literals = if self.rules.literals_enabled {
            "已启用删除"
        } else {
            "关闭"
        };
        format!(
            "规则已启用 {active}/{} · 字面清单 {} 条（{literals}）",
            self.rules.rules.len(),
            self.rules.literals.len()
        )
    }

    fn rules_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let has_book = self.loaded.is_some();
        let enabled = self.rules.rules.iter().any(|r| r.enabled) || self.rules.literals_enabled;
        // 规则搜索：按名称/表达式子串过滤；分组过滤叠加；分页作用于过滤后的列表。
        let q = self.rule_editor.search_text.to_lowercase();
        let indices: Vec<usize> = self
            .rules
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                (q.is_empty()
                    || r.name.to_lowercase().contains(&q)
                    || r.pattern.to_lowercase().contains(&q))
                    && (self.rule_editor.group_filter.is_empty()
                        || r.group == self.rule_editor.group_filter)
            })
            .map(|(i, _)| i)
            .collect();
        let (bar, range) = pager(cx, "rules", indices.len(), self.rule_page, |v, n| {
            v.rule_page = n
        });
        column()
            .child(heading("规则库校对"))
            .child(note(self.rule_summary()))
            .child(
                row()
                    .child(button(
                        cx,
                        "预览规则",
                        has_book && enabled,
                        Self::rule_preview,
                    ))
                    .child(button(cx, "全部停用", enabled || self.processing.pairs_enabled || self.processing.pinyin_enabled, |v, cx| {
                        v.disable_processing_inputs();
                        v.settings_changed(cx);
                    })),
            )
            .child(note(
                "导入默认关闭。启用即授权自动整理和批处理直接执行，删除和替换不会再次确认。仅审阅不改正文。",
            ))
            .child(
                row()
                    .child(button(cx, "导入 custreg", true, Self::load_custreg))
                    .child(button(cx, "导入 remove", true, Self::load_remove)),
            )
            .child(
                row()
                    .child(button(cx, "导入规则 JSON", true, Self::import_rules))
                    .child(button(cx, "导出规则 JSON", true, Self::export_rules)),
            )
            .child(self.literal_panel(cx))
            .child(heading("正则规则"))
            .child(note("匹配冲突时，排在前面的规则优先。"))
            .child(self.rule_editor.search.clone())
            .child({
                let mut groups: Vec<String> = self
                    .rules
                    .rules
                    .iter()
                    .map(|r| r.group.clone())
                    .filter(|g| !g.is_empty())
                    .collect();
                groups.sort();
                groups.dedup();
                let mut r = row().id("rule-groups");
                r = r.child(clickable(
                    cx,
                    "group-all",
                    note(format!("全部 ({})", self.rules.rules.len())),
                    self.rule_editor.group_filter.is_empty(),
                    |v, cx| {
                        v.rule_editor.group_filter.clear();
                        v.rule_page = 0;
                        cx.notify();
                    },
                ));
                for (gi, g) in groups.into_iter().enumerate() {
                    let active = self.rule_editor.group_filter == g;
                    let gg = g.clone();
                    r = r.child(clickable(
                        cx,
                        ("group", gi),
                        note(g),
                        active,
                        move |v, cx| {
                            v.rule_editor.group_filter = gg.clone();
                            v.rule_page = 0;
                            cx.notify();
                        },
                    ));
                }
                r
            })
            .child(
                row()
                    .child(button(cx, "新建规则", true, |v, cx| {
                        v.open_rule_editor(None, cx)
                    }))
                    .child(button(
                        cx,
                        "冲突检查",
                        has_book && enabled,
                        Self::check_rule_conflicts,
                    )),
            )
            .child(heading("规则方案 · 多套切换"))
            .child(self.rule_editor.profile_name.clone())
            .child(
                row().child(button(cx, "保存当前为方案", true, Self::save_rule_profile)),
            )
            .when(self.rule_editor.profiles.is_empty(), |d| {
                d.child(note("尚无已保存方案。"))
            })
            .children(self.rule_editor.profiles.iter().map(|name| {
                let load_name = name.clone();
                let del_name = name.clone();
                row()
                    .child(note(name.clone()).flex_1())
                    .child(button(cx, "切换", true, move |v, cx| {
                        v.load_rule_profile(load_name.clone(), cx)
                    }))
                    .child(button(cx, "删除", true, move |v, cx| {
                        v.delete_rule_profile(del_name.clone(), cx)
                    }))
            }))
            .when(self.rule_editor.open, |d| d.child(self.rule_editor_panel(cx)))
            .when(indices.is_empty(), |d| {
                d.child(note(if self.rules.rules.is_empty() {
                    "尚无规则"
                } else {
                    "没有匹配搜索词的规则"
                }))
            })
            .child(bar)
            .children(range.map(|k| self.rule_card(indices[k], cx)))
            .child(heading("规则沙盒"))
            .child(note("使用「校对」页的查找、替换和正则开关，不修改原书。"))
            .child(self.sandbox_sample.clone())
            .child(row().child(button(cx, "试跑样本", true, Self::sandbox_run)))
            .when(!self.sandbox_out.is_empty(), |d| {
                d.child(note(&self.sandbox_out))
            })
            .child(heading("错字与敏感词审阅"))
            .child(
                row()
                    .flex_wrap()
                    .child(button(cx, "导入审阅词典", true, Self::import_review))
                    .child(button(
                        cx,
                        "导出审阅词典",
                        !self.processing.review_terms.is_empty(),
                        Self::export_review_terms,
                    ))
                    .child(button(
                        cx,
                        "扫描",
                        has_book && !self.processing.review_terms.is_empty(),
                        Self::review_scan,
                    )),
            )
            .child(note(self.processing.review_count.map_or_else(
                || "未扫描".into(),
                |n| format!("命中 {n} 处，仅提示"),
            )))
            .when(!self.processing.term_hits.is_empty(), |d| {
                let (bar, range) = pager(
                    cx,
                    "term-hits",
                    self.processing.term_hits.len(),
                    self.processing.term_hit_page,
                    |v, n| v.processing.term_hit_page = n,
                );
                d.child(heading("审阅命中 · 点击跳转"))
                    .child(bar)
                    .children(range.map(|i| {
                        let h = &self.processing.term_hits[i];
                        let text = format!(
                            "「{}」· 第{}章 L{} · {}",
                            h.term,
                            h.chapter + 1,
                            h.line,
                            h.text
                        );
                        clickable(
                            cx,
                            ("term-hit", i),
                            note(text).p_2().rounded_md().w_full().bg(rgb(0xf8f2e8)),
                            true,
                            move |v, cx| v.jump_to_term_hit(i, cx),
                        )
                    }))
            })
            .child(self.processing.term_input.clone())
            .when(self.processing.term_edit.is_some(), |d| {
                d.child(
                    row()
                        .child(note(format!(
                            "正在编辑第 {} 条，点「添加审阅词」保存覆盖",
                            self.processing.term_edit.unwrap_or(0) + 1
                        )))
                        .child(button(cx, "取消编辑", true, Self::cancel_dict_edit)),
                )
            })
            .child(row().child(button(cx, "添加审阅词", true, Self::add_review_term)))
            .child({
                let (bar, range) = pager(
                    cx,
                    "terms",
                    self.processing.review_terms.len(),
                    self.processing.term_page,
                    |v, n| v.processing.term_page = n,
                );
                let mut col = column().gap_1().child(bar);
                for i in range {
                    let t = self.processing.review_terms[i].clone();
                    col = col.child(
                        row()
                            .child(note(t).flex_1())
                            .child(button(cx, "编辑", true, move |v, cx| {
                                v.edit_review_term(i, cx)
                            }))
                            .child(button(cx, "删除", true, move |v, cx| {
                                v.delete_review_term(i, cx)
                            })),
                    );
                }
                col
            })
            .child(heading("错字/敏感词替换对"))
            .child(note(
                "格式：错→正（制表符/等号/空格/两行一组），兼容 txtFormat custerr.txt / replace.txt（推断格式）。仅替换正文，默认只供预览确认；授权后自动整理和批处理直接替换。",
            ))
            .child(
                row()
                    .flex_wrap()
                    .child(button(cx, "导入替换对", true, Self::import_review_pairs))
                    .child(button(
                        cx,
                        "导出替换对",
                        !self.processing.review_pairs.is_empty(),
                        Self::export_review_pairs,
                    ))
                    .child(button(
                        cx,
                        "预览替换",
                        has_book && !self.processing.review_pairs.is_empty(),
                        Self::apply_review_pairs,
                    )),
            )
            .child(note(format!(
                "已导入 {} 对替换",
                self.processing.review_pairs.len()
            )))
            .when(!self.processing.review_pairs.is_empty(), |d| {
                d.child(toggle(cx, "授权自动整理和批处理使用词对", self.processing.pairs_enabled, |v| {
                    v.processing.pairs_enabled = !v.processing.pairs_enabled;
                }))
            })
            .child(self.processing.pair_input.clone())
            .when(self.processing.pair_edit.is_some(), |d| {
                d.child(
                    row()
                        .child(note(format!(
                            "正在编辑第 {} 对，点「添加替换对」保存覆盖",
                            self.processing.pair_edit.unwrap_or(0) + 1
                        )))
                        .child(button(cx, "取消编辑", true, Self::cancel_dict_edit)),
                )
            })
            .child(row().child(button(cx, "添加替换对", true, Self::add_review_pair)))
            .child({
                let (bar, range) = pager(
                    cx,
                    "pairs",
                    self.processing.review_pairs.len(),
                    self.processing.pair_page,
                    |v, n| v.processing.pair_page = n,
                );
                let mut col = column().gap_1().child(bar);
                for i in range {
                    let (a, b) = self.processing.review_pairs[i].clone();
                    col = col.child(
                        row()
                            .child(note(format!("{a} → {b}")).flex_1())
                            .child(button(cx, "编辑", true, move |v, cx| {
                                v.edit_review_pair(i, cx)
                            }))
                            .child(button(cx, "删除", true, move |v, cx| {
                                v.delete_review_pair(i, cx)
                            })),
                    );
                }
                col
            })
            .child(heading("拼音还原（用户词表）"))
            .child(note(
                "无内置词典。导入用户确认的 拼音→汉字 词表（格式同替换对），仅替换正文中带声调的拼音（如 dēng→登）。默认只供预览确认；授权后自动整理直接还原。",
            ))
            .child(
                row()
                    .flex_wrap()
                    .child(button(cx, "导入拼音词表", true, Self::import_pinyin))
                    .child(button(
                        cx,
                        "导出拼音词表",
                        !self.processing.pinyin_pairs.is_empty(),
                        Self::export_pinyin_pairs,
                    ))
                    .child(button(
                        cx,
                        "预览还原",
                        has_book && !self.processing.pinyin_pairs.is_empty(),
                        Self::apply_pinyin,
                    )),
            )
            .child(note(format!(
                "已导入 {} 对拼音还原词",
                self.processing.pinyin_pairs.len()
            )))
            .when(!self.processing.pinyin_pairs.is_empty(), |d| {
                d.child(toggle(cx, "授权自动整理使用拼音词表", self.processing.pinyin_enabled, |v| {
                    v.processing.pinyin_enabled = !v.processing.pinyin_enabled;
                }))
            })
            .child(self.processing.pinyin_input.clone())
            .when(self.processing.pinyin_edit.is_some(), |d| {
                d.child(
                    row()
                        .child(note(format!(
                            "正在编辑第 {} 对，点「添加拼音词」保存覆盖",
                            self.processing.pinyin_edit.unwrap_or(0) + 1
                        )))
                        .child(button(cx, "取消编辑", true, Self::cancel_dict_edit)),
                )
            })
            .child(row().child(button(cx, "添加拼音词", true, Self::add_pinyin_pair)))
            .child({
                let (bar, range) = pager(
                    cx,
                    "pinyin",
                    self.processing.pinyin_pairs.len(),
                    self.processing.pinyin_page,
                    |v, n| v.processing.pinyin_page = n,
                );
                let mut col = column().gap_1().child(bar);
                for i in range {
                    let (a, b) = self.processing.pinyin_pairs[i].clone();
                    col = col.child(
                        row()
                            .child(note(format!("{a} → {b}")).flex_1())
                            .child(button(cx, "编辑", true, move |v, cx| {
                                v.edit_pinyin_pair(i, cx)
                            }))
                            .child(button(cx, "删除", true, move |v, cx| {
                                v.delete_pinyin_pair(i, cx)
                            })),
                    );
                }
                col
            })
    }

    fn literal_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let terms = &self.rules.literals;
        let mut panel = column().gap_1().child(heading("字面删除清单"));
        if terms.is_empty() {
            return panel.child(note("未导入 remove 词条。"));
        }
        let (bar, range) = pager(cx, "literals", terms.len(), self.literal_page, |v, n| {
            v.literal_page = n
        });
        let enabled = self.rules.literals_enabled;
        panel = panel
            .child(row().child(toggle(
                cx,
                if enabled {
                    "已启用 · 点击停用"
                } else {
                    "启用整表删除"
                },
                enabled,
                |v| {
                    v.rules.literals_enabled = !v.rules.literals_enabled;
                },
            )))
            .child(note("高风险：作用于全部词条，不限于当前页。").text_color(rgb(0xa34a17)));
        panel
            .child(bar)
            .children(range.map(|i| note(format!("{} · {:?}", i + 1, terms[i]))))
    }

    fn rule_editor_panel(&self, cx: &Context<Self>) -> gpui::Div {
        column()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(0xbad2c8))
            .child(note(if self.rule_editor.edit_index.is_some() {
                "编辑规则（保存前不生效）"
            } else {
                "新建规则（保存后默认关闭）"
            }))
            .child(self.rule_editor.name.clone())
            .child(self.rule_editor.pattern.clone())
            .child(self.rule_editor.replacement.clone())
            .child(self.rule_editor.group.clone())
            .child(row().id("rule-mode").children(
                [("仅审阅", 0u8), ("替换", 1), ("删除 · 高风险", 2)].map(|(name, m)| {
                    choice(cx, name, self.rule_editor.edit_mode == m, move |v, cx| {
                        v.rule_editor.edit_mode = m;
                        cx.notify();
                    })
                }),
            ))
            .child(
                row()
                    .child(button(cx, "保存规则", true, Self::save_rule_editor))
                    .child(button(cx, "取消", true, Self::close_rule_editor)),
            )
    }

    fn rule_card(&self, i: usize, cx: &Context<Self>) -> gpui::Div {
        use super::core::rules::Mode;
        let rule = &self.rules.rules[i];
        let (mode, color) = match rule.mode() {
            Mode::Highlight => ("仅审阅", 0x167769),
            Mode::Replace => ("替换", 0x90550c),
            Mode::Delete => ("删除 · 高风险", 0xa33822),
        };
        let state = if rule.enabled {
            "已启用"
        } else {
            "已关闭"
        };
        column()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(if rule.enabled { 0x62ac9a } else { 0xdce5e1 }))
            .child(
                row()
                    .id(("rule", i))
                    .child(toggle(cx, state, rule.enabled, move |v| {
                        if let Some(r) = v.rules.rules.get_mut(i) {
                            r.enabled = !r.enabled;
                        }
                    }))
                    .child(note(mode).text_color(rgb(color)))
                    .when(rule.legacy, |r| r.child(note("txtFormat"))),
            )
            .child(note(format!("{} · {}", i + 1, rule.name)).text_color(rgb(0x18342f)))
            .when(!rule.group.is_empty(), |d| {
                d.child(note(format!("分组：{}", rule.group)))
            })
            .when_some(self.rule_editor.conflicts.get(&i), |d, wins| {
                let names: Vec<String> = wins
                    .iter()
                    .filter_map(|&w| self.rules.rules.get(w).map(|r| r.name.clone()))
                    .collect();
                d.child(
                    note(format!("匹配冲突：「{}」优先于本规则", names.join("」「")))
                        .text_color(rgb(0xa34a17)),
                )
            })
            .child(note(format!("匹配：{}", rule.pattern)))
            .when_some(
                rule.replacement.as_ref().filter(|s| !s.is_empty()),
                |d, s| d.child(note(format!("替换为：{s:?}"))),
            )
            .child(
                row()
                    .id(("rule-ops", i))
                    .child(button(cx, "编辑", true, move |v, cx| {
                        v.open_rule_editor(Some(i), cx)
                    }))
                    .child(button(cx, "复制", true, move |v, cx| {
                        v.duplicate_rule(i, cx)
                    }))
                    .child(button(cx, "删除", true, move |v, cx| {
                        v.delete_rule(i, cx)
                    }))
                    .child(button(cx, "上移", i > 0, move |v, cx| {
                        v.move_rule(i, true, cx)
                    }))
                    .child(button(
                        cx,
                        "下移",
                        i + 1 < self.rules.rules.len(),
                        move |v, cx| v.move_rule(i, false, cx),
                    )),
            )
            .child(
                row()
                    .id(("rule-test", i))
                    .child(button(cx, "试跑样本", true, move |v, cx| {
                        v.sandbox_run_rule(i, cx)
                    }))
                    .child(button(
                        cx,
                        "本书命中",
                        self.loaded.is_some(),
                        move |v, cx| v.rule_hits_on_book(i, cx),
                    )),
            )
    }

    fn chapters_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let book = self.loaded.as_ref().map(|l| l.doc.book());
        let i = self.selected;
        let count = book.map_or(0, |b| b.chapters.len());
        let selected = book.and_then(|b| b.chapters.get(i));
        let ready = selected.is_some();
        let next = ready && i + 1 < count;
        column()
            .child(heading("章节整理"))
            .child(self.chapter_filter.search.clone())
            .child(
                row()
                    .child(clickable(
                        cx,
                        "flagged-only",
                        checkbox("仅告警章", self.chapter_filter.flagged_only),
                        true,
                        |v, cx| {
                            v.chapter_filter.flagged_only = !v.chapter_filter.flagged_only;
                            cx.notify();
                        },
                    ))
                    .child(button(cx, "上一章", ready && i > 0, move |v, cx| {
                        v.select(i - 1, cx)
                    }))
                    .child(button(cx, "下一章", next, move |v, cx| v.select(i + 1, cx)))
                    .child(button(cx, "定位当前", ready, |v, cx| {
                        v.chapter_filter.text.clear();
                        v.chapter_filter.flagged_only = false;
                        v.chapter_filter
                            .search
                            .update(cx, |f, cx| f.set_value(String::new(), cx));
                        let s = v.selected;
                        v.select(s, cx);
                    })),
            )
            .child(note(
                "搜索标题或输入章号过滤目录；Alt+↑/↓ 切换上下章。按章号稳定重排卷内章序（正文不变）；删除完全重复章（每组保留首个）；导出带 ??? 告警的章节清单。",
            ))
            .child(
                row()
                    .child(button(cx, "按章号重排", ready, Self::reorder_chapters))
                    .child(button(
                        cx,
                        "删除重复章",
                        ready,
                        Self::remove_duplicate_chapters,
                    )),
            )
            .child(note(format!(
                "目录中 {}；「删除选中」逆序移除，预览确认，不可全选。",
                multi_select_hint()
            )))
            .child(
                row()
                    .child(button(
                        cx,
                        "删除选中",
                        ready && !self.selected_set.is_empty(),
                        Self::delete_selected,
                    ))
                    .child(note(format!("已选 {} 项", self.selected_set.len()))),
            )
            .child(row().child(button(
                cx,
                "导出章节标题列表",
                ready,
                Self::export_chapter_list,
            )))
            .child(heading("章节检查"))
            .when_some(selected, |d, chapter| {
                d.child(note(format!(
                    "选中第 {} / {count} 项 · {}",
                    i + 1,
                    chapter.title
                )))
            })
            .when(!ready, |d| d.child(note("请先打开书籍。")))
            .when(ready, |d| d.child(self.issue_list(cx)))
            .child(
                row()
                    .child(button(cx, "折叠全部卷", ready, |v, cx| {
                        v.collapsed = v
                            .active()
                            .map(|b| {
                                b.chapters
                                    .iter()
                                    .filter(|c| c.level == 0)
                                    .map(|c| c.id)
                                    .collect()
                            })
                            .unwrap_or_default();
                        cx.notify();
                    }))
                    .child(button(cx, "展开全部卷", ready, |v, cx| {
                        v.collapsed.clear();
                        cx.notify();
                    })),
            )
            .child(heading("调整本章"))
            .child(
                row()
                    .child(button(cx, "上移", ready && i > 0, move |v, cx| {
                        v.chapter_op(
                            move |b| {
                                let level = b.chapters[i].level;
                                // 上一个同级兄弟子树的起点；越过上级（卷）不移动。
                                let mut start = i - 1;
                                while start > 0 && b.chapters[start].level > level {
                                    start -= 1;
                                }
                                if b.chapters[start].level != level {
                                    return Err(core::Error::Book(
                                        "上方没有同级章节可交换".into(),
                                    ));
                                }
                                b.move_subtree(i, start)
                            },
                            cx,
                        )
                    }))
                    .child(button(cx, "下移", next, move |v, cx| {
                        v.chapter_op(
                            move |b| {
                                let level = b.chapters[i].level;
                                let mut end = i + 1;
                                while end < b.chapters.len() && b.chapters[end].level > level {
                                    end += 1;
                                }
                                if end >= b.chapters.len() {
                                    return Err(core::Error::Book(
                                        "已是最后一个同级章节".into(),
                                    ));
                                }
                                if b.chapters[end].level != level {
                                    return Err(core::Error::Book(
                                        "下方没有同级章节可交换".into(),
                                    ));
                                }
                                // 越过下一个同级兄弟的整棵子树。
                                let next_level = b.chapters[end].level;
                                let mut e2 = end + 1;
                                while e2 < b.chapters.len() && b.chapters[e2].level > next_level {
                                    e2 += 1;
                                }
                                b.move_subtree(i, e2 - (end - i))
                            },
                            cx,
                        )
                    }))
                    .child(button(cx, "与下章合并", next, move |v, cx| {
                        v.chapter_op(move |b| b.merge_with_next(i), cx)
                    }))
                    .child(button(
                        cx,
                        "删除本章",
                        ready && count > 1,
                        move |v, cx| v.chapter_op(move |b| b.remove(i), cx),
                    )),
            )
            .child(self.rename_field.clone())
            .child(row().child(button(cx, "改名", ready, Self::rename_chapter)))
            .child(note("树编辑：设置选中项层级（卷/章/节），或在选中项前插入空卷（标题用上方框）。"))
            .child(
                row()
                    .child(button(cx, "升为卷", ready, |v, cx| v.set_chapter_level(0, cx)))
                    .child(button(cx, "设为章", ready, |v, cx| v.set_chapter_level(1, cx)))
                    .child(button(cx, "设为节", ready, |v, cx| v.set_chapter_level(2, cx)))
                    .child(button(cx, "插入卷", ready, Self::insert_volume)),
            )
            .child(note("在本章正文第 N 行前拆分"))
            .child(self.split_line.clone())
            .child(row().child(button(cx, "拆分本章", ready, Self::split_chapter)))
            .child(note(
                "行内多标题：把本章拼接的明确标题（如「第1章 起 第2章 承」）断行后重分本章，仅插入换行，预览确认。",
            ))
            .child(row().child(button(
                cx,
                "行内多标题拆分",
                ready,
                Self::split_inline_titles,
            )))
            .child(self.title_options(cx))
            .child(note("以下预览同时使用「校对」页的正文设置。"))
            .child(self.plan_actions(cx))
            .child(heading("批量重编号"))
            .child(note("仅为章、回重排编号。输入起始值："))
            .child(self.renumber_start.clone())
            .child(choices(
                cx,
                "编号范围",
                self.reset_volume,
                [("全书连续", false), ("每卷重置", true)],
                |v, reset| v.reset_volume = reset,
            ))
            .child(row().child(button(cx, "预览重编号", ready, Self::renumber)))
            .child(heading("全书重新分章"))
            .child(note("将重建手工边界。标题正则留空时使用默认规则。"))
            .child(self.chapter_pattern.clone())
            .child(note("附加分章表达式（EasyPub 风格），与主规则取并集。"))
            .child(self.chapter_additional.clone())
            .child(row().child(button(cx, "按标题重分", ready, Self::resplit_pattern)))
            .child(note("按指定字数均分（会重建手工边界）。选择切分边界："))
            .child(self.split_size.clone())
            .child(choices(
                cx,
                "切分边界 · 严格模式可能切断句子",
                self.split_size_mode,
                [
                    ("行边界", 0usize),
                    ("段落边界", 1),
                    ("句子边界", 2),
                    ("严格字数", 3),
                ],
                |v, m| v.split_size_mode = m,
            ))
            .child(row().child(button(cx, "按长度均分", ready, Self::resplit_length)))
    }

    fn issue_list(&self, cx: &Context<Self>) -> gpui::Div {
        use super::core::heading::IssueKind;
        let count = |kind| {
            self.issues
                .iter()
                .filter(|issue| issue.kind == kind)
                .count()
        };
        let (bar, range) = pager(cx, "issues", self.issues.len(), self.issue_page, |v, n| {
            v.issue_page = n
        });
        column()
            .gap_1()
            .child(note(format!(
                "重号 {} · 空章 {} · 缺号 {} · 倒序 {}",
                count(IssueKind::DuplicateNumber),
                count(IssueKind::Empty),
                count(IssueKind::MissingNumber),
                count(IssueKind::OutOfOrder)
            )))
            .when(self.issues.is_empty(), |d| {
                d.child(note("未发现章节告警。"))
            })
            .when(!self.issues.is_empty(), |d| {
                d.child(note(format!(
                    "共 {} 条告警，点击跳至对应章节。",
                    self.issues.len()
                )))
            })
            .child(bar)
            .children(range.map(|n| {
                let issue = &self.issues[n];
                let i = issue.index;
                let text = format!("第 {} 项 · {}", i + 1, issue.message);
                let item = note(text)
                    .p_2()
                    .rounded_md()
                    .w_full()
                    .bg(rgb(if self.selected == i {
                        0xe1f0ea
                    } else {
                        0xf8f2e8
                    }));
                clickable(cx, ("issue", n), item, true, move |v, cx| v.select(i, cx))
            }))
    }

    fn book_panel(&self, cx: &Context<Self>) -> gpui::Div {
        column()
            .child(heading("书籍信息"))
            .child(note(&self.stats))
            .child(note("书名"))
            .child(self.title_field.clone())
            .child(note("作者"))
            .child(self.author_field.clone())
            .when(
                self.loaded.is_some() && self.author_field.read(cx).value().trim().is_empty(),
                |d| d.child(note("未填作者，Kindle 可能显示 Unknown。").text_color(rgb(0xa34a17))),
            )
            .child(heading("封面"))
            .child(note(&self.export.cover_label))
            .child(
                row()
                    .child(choice(
                        cx,
                        "文字封面",
                        matches!(self.export.cover, Cover::Text),
                        |v, cx| {
                            v.export.cover = Cover::Text;
                            v.export.cover_label = "文字封面".into();
                            v.export.cover_thumb = None;
                            cx.notify();
                        },
                    ))
                    .child(button(cx, "选择图片", true, Self::pick_cover)),
            )
            .child(choices(
                cx,
                "电子书样式 · 不修改正文",
                self.export.theme,
                [
                    ("简洁", Theme::Simple),
                    ("网文护眼", Theme::Webnovel),
                    ("古籍", Theme::Classic),
                    ("自定义", Theme::Custom),
                ],
                |v, n| v.export.theme = n,
            ))
            .when(self.export.theme == Theme::Custom, |d| {
                d.child(heading("自定义样式参数"))
                    .child(note("字号 %"))
                    .child(self.export.custom_size.clone())
                    .child(note("行高 %"))
                    .child(self.export.custom_line.clone())
                    .child(note("页面顶部留白 px"))
                    .child(self.export.custom_margin.clone())
                    .child(note("首行缩进 em"))
                    .child(self.export.custom_indent.clone())
                    .child(note("段间距 em"))
                    .child(self.export.custom_spacing.clone())
                    .child(note("字体栈（可选）"))
                    .child(self.export.custom_font.clone())
            })
            .child(heading("成品预览"))
            .child(note("封面效果："))
            .child(if let Some(thumb) = &self.export.cover_thumb {
                div()
                    .w(px(120.))
                    .h(px(160.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .overflow_hidden()
                    .child(gpui::img(thumb.clone()).w(px(120.)).h(px(160.)))
            } else {
                let title = self
                    .loaded
                    .as_ref()
                    .map(|l| l.doc.book().title.clone())
                    .unwrap_or_else(|| "书名".into());
                let author = self
                    .loaded
                    .as_ref()
                    .and_then(|l| l.doc.book().author.clone())
                    .unwrap_or_default();
                div()
                    .w(px(120.))
                    .h(px(160.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .rounded_md()
                    .bg(rgb(SELECTED))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(author),
                    )
            })
            .child(note("正文排版样章（真实正文，按当前样式）："))
            .child({
                // 样章切换（报告 §6.4）：默认跟随当前章，可独立前后翻章。
                let n = self.active().map_or(0, |b| b.chapters.len());
                let idx = self
                    .export
                    .sample_chapter
                    .filter(|&i| i < n)
                    .unwrap_or_else(|| self.selected.min(n.saturating_sub(1)));
                let title = self
                    .active()
                    .and_then(|b| b.chapters.get(idx))
                    .map(|c| c.title.clone())
                    .unwrap_or_default();
                row()
                    .flex_wrap()
                    .child(button(cx, "上一章", idx > 0, move |v, cx| {
                        v.export.sample_chapter = Some(idx.saturating_sub(1));
                        cx.notify();
                    }))
                    .child(note(format!("样章：第 {} 章「{title}」", idx + 1)))
                    .child(button(cx, "下一章", idx + 1 < n, move |v, cx| {
                        v.export.sample_chapter = Some(idx + 1);
                        cx.notify();
                    }))
                    .child(button(
                        cx,
                        "跟随当前章",
                        self.export.sample_chapter.is_some(),
                        |v, cx| {
                            v.export.sample_chapter = None;
                            cx.notify();
                        },
                    ))
            })
            .child(choices(
                cx,
                "阅读宽度模拟",
                self.export.sample_width,
                [
                    ("手机 360", 0usize),
                    ("平板 600", 1),
                    ("Kindle 520", 2),
                    ("桌面 800", 3),
                ],
                |v, w| v.export.sample_width = w,
            ))
            .child({
                let style = match self.export.theme {
                    Theme::Webnovel => StyleOptions::webnovel(),
                    Theme::Classic => StyleOptions::classic(),
                    Theme::Custom => self.custom_style_from_fields(cx),
                    _ => StyleOptions::simple(),
                };
                let fs = 14. * style.font_size_percent as f32 / 100.;
                let lh = fs * style.line_height_percent as f32 / 100.;
                let indent = "　".repeat(style.indent_em.round() as usize);
                let width = [360., 600., 520., 800.][self.export.sample_width.min(3)];
                // 真实正文样例（Phase 2）：取样章前两个非空行，超长截断；
                // 无书稿时回退示意文案。
                let clip = |s: &str| -> String {
                    let t = s.trim();
                    if t.chars().count() > 120 {
                        let mut out: String = t.chars().take(120).collect();
                        out.push('…');
                        out
                    } else {
                        t.to_owned()
                    }
                };
                let n = self.active().map_or(0, |b| b.chapters.len());
                let idx = self
                    .export
                    .sample_chapter
                    .filter(|&i| i < n)
                    .unwrap_or_else(|| self.selected.min(n.saturating_sub(1)));
                let sample: Vec<String> = self
                    .active()
                    .and_then(|b| b.chapters.get(idx))
                    .map(|c| {
                        c.body
                            .lines()
                            .filter(|l| !l.trim().is_empty())
                            .take(2)
                            .map(clip)
                            .collect()
                    })
                    .unwrap_or_default();
                let (p1, p2) = match sample.len() {
                    0 => (
                        "这是正文排版示例。缩进、行高与段距按当前电子书样式渲染。".to_owned(),
                        "第二段示意。实际效果以阅读器为准。".to_owned(),
                    ),
                    1 => (sample[0].clone(), String::new()),
                    _ => (sample[0].clone(), sample[1].clone()),
                };
                // 自定义字体参与样章渲染（报告 §6.4）；未安装时按系统回退。
                let family = style.font_family.clone();
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0xfffcf5))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .w(px(width))
                    .max_w_full()
                    .child(
                        div()
                            .text_size(px(fs))
                            .line_height(px(lh))
                            .whitespace_normal()
                            .when_some(family.clone(), |d, f| d.font_family(f))
                            .child(format!("{indent}{p1}")),
                    )
                    .when(!p2.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(px(style.paragraph_spacing_em * fs))
                                .text_size(px(fs))
                                .line_height(px(lh))
                                .whitespace_normal()
                                .when_some(family, |d, f| d.font_family(f))
                                .child(format!("{indent}{p2}")),
                        )
                    })
            })
            .when_some(self.active().map(|b| b.chapters.len()), |d, n| {
                d.child(note(format!("最终目录（共 {n} 项，按层级嵌套）：")))
                    .child(button(
                        cx,
                        if self.export.toc_collapsed {
                            "展开全部目录"
                        } else {
                            "折叠目录"
                        },
                        n > 40,
                        |v, cx| {
                            v.export.toc_collapsed = !v.export.toc_collapsed;
                            cx.notify();
                        },
                    ))
            })
            .when_some(self.active(), |d, book| {
                let limit = if self.export.toc_collapsed {
                    40
                } else {
                    book.chapters.len()
                };
                d.children(
                    book.chapters
                        .iter()
                        .take(limit)
                        .map(|c| note(format!("{}{}", "　".repeat(c.level as usize), c.title))),
                )
                .when(book.chapters.len() > limit, |d| {
                    d.child(note(format!(
                        "… 其余 {} 项未展开",
                        book.chapters.len() - limit
                    )))
                })
            })
            .child(heading("插图资源"))
            .child(
                row()
                    .child(button(
                        cx,
                        "扫描插图清单",
                        self.loaded.is_some(),
                        Self::scan_image_list,
                    ))
                    .child(button(
                        cx,
                        "重新定位资源目录",
                        self.loaded.is_some(),
                        Self::pick_resource_base,
                    ))
                    .child(button(
                        cx,
                        "恢复自动定位",
                        self.export.resource_base.is_some(),
                        Self::reset_resource_base,
                    )),
            )
            .child(note(match &self.export.resource_base {
                Some(dir) => format!("资源目录（手动定位）：{}", dir.display()),
                None => match self.image_base() {
                    Some(b) => format!("资源目录（自动）：{}", b.display()),
                    None => "资源目录：未定位（相对路径插图将无法嵌入）".to_owned(),
                },
            }))
            .when(self.image_list.is_empty(), |d| {
                d.child(note("尚未扫描（正文无插图引用时清单为空）。"))
            })
            .children(self.image_list.iter().map(|(path, ok)| {
                note(format!(
                    "{} {path}",
                    if *ok { "✓" } else { "✗ 缺失/不支持" }
                ))
                .text_color(rgb(if *ok { MUTED } else { 0xa33822 }))
            }))
            // 可嵌入插图的实际缩略图（Phase 2）：最多 8 张，按资源基准解析相对路径。
            .child({
                let base = self.image_base();
                let thumbs: Vec<std::path::PathBuf> = self
                    .image_list
                    .iter()
                    .filter(|(_, ok)| *ok)
                    .take(8)
                    .filter_map(|(raw, _)| {
                        let p = std::path::Path::new(raw);
                        if p.is_absolute() {
                            Some(p.to_path_buf())
                        } else {
                            base.as_ref().map(|b| b.join(p))
                        }
                    })
                    .collect();
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .children(thumbs.into_iter().map(|p| {
                        div()
                            .w(px(64.))
                            .h(px(64.))
                            .overflow_hidden()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(BORDER))
                            .child(gpui::img(p).w(px(64.)).h(px(64.)))
                    }))
            })
    }

    fn export_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let ready = self.loaded.is_some() && !self.busy();
        column()
            .child(heading("制作电子书"))
            .child(choices(
                cx,
                "EPUB 版本",
                self.export.epub_version,
                [("EPUB 2", EpubVersion::V2), ("EPUB 3", EpubVersion::V3)],
                |v, n| v.export.epub_version = n,
            ))
            .child(choices(
                cx,
                "输出格式",
                self.export.format,
                [Format::Epub, Format::Mobi, Format::Azw3, Format::All].map(|f| (f.label(), f)),
                |v, f| v.export.format = f,
            ))
            .child(row().child(button(cx, "制作电子书", ready, Self::export)))
            .child(row().child(button(cx, "选择输出位置", true, Self::pick_output)))
            .child(row().child(button(
                cx,
                "用系统阅读器打开 EPUB",
                self.export.last_epub.is_some(),
                |v, cx| {
                    if let Some(p) = v.export.last_epub.clone() {
                        v.open_epub(p, cx);
                    }
                },
            )))
            .child(note(self.export.base.as_ref().map_or_else(
                || "默认在原始 TXT 旁创建新目录。打开项目请先选择位置。".into(),
                |p| p.display().to_string(),
            )))
            .child(note(
                "制作电子书只导出当前已确认内容，不重复整理。两种导出均另存 UTF-8 TXT 和报告。Kindle 格式需本机安装 Calibre。",
            ))
            .child(heading("Calibre 转换器 · MOBI/AZW3 需要"))
            .child(self.export.converter_field.clone())
            .child(row().child(button(cx, "选择程序", true, Self::pick_converter)))
            .child(note(self.converter_status(cx)))
            .child(heading("嵌入字体 · 可选"))
            .child(note(&self.export.font_label))
            .child(
                row()
                    .child(toggle(cx, "嵌入字体", self.export.embed_font, |v| {
                        v.export.embed_font = !v.export.embed_font;
                    }))
                    .child(button(cx, "选择字体", true, Self::pick_font)),
            )
            .child(note(
                "按全书用字子集化 TTF/TTC/OTF 后嵌入 EPUB，显著减小体积。",
            ))
            .when(self.export.embed_font && self.export.font_bytes.is_none(), |d| {
                d.child(note("尚未选择字体，请先「选择字体」。").text_color(rgb(0xa34a17)))
            })
            .child(heading("导出 TXT"))
            .child(choices(
                cx,
                "编码",
                self.export.txt_encoding,
                [
                    ("UTF-8", 0),
                    ("UTF-8 BOM", 1),
                    ("GB18030", 2),
                    ("UTF-16LE BOM", 3),
                    ("UTF-16BE BOM", 4),
                    ("UTF-16LE 无 BOM", 5),
                    ("UTF-16BE 无 BOM", 6),
                    ("BIG5", 7),
                ],
                |v, n| v.export.txt_encoding = n,
            ))
            .child(choices(
                cx,
                "换行",
                self.export.txt_newline,
                [("LF", 0), ("CRLF", 1), ("CR", 2)],
                |v, n| v.export.txt_newline = n,
            ))
            .child(row().child(button(cx, "导出 TXT", ready, Self::export_txt)))
    }

    fn project_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let paths = |id: &'static str, i: usize, path: PathBuf| {
            let title = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
            clickable(
                cx,
                (id, i),
                column()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(0xeef4f1))
                    .child(note(title).text_color(rgb(0x145f53)))
                    .child(
                        note(path.display().to_string())
                            .truncate()
                            .text_ellipsis_middle(),
                    ),
                true,
                move |v, cx| v.open(path.clone(), cx),
            )
        };
        column()
            .child(heading("项目存档"))
            .child(note(if self.project.label.is_empty() {
                "尚未保存或加载项目"
            } else {
                &self.project.label
            }))
            .child(
                row()
                    .child(button(
                        cx,
                        "保存项目",
                        self.loaded.is_some(),
                        Self::save_project,
                    ))
                    .child(button(
                        cx,
                        "另存为",
                        self.loaded.is_some(),
                        Self::save_project_as,
                    ))
                    .child(button(cx, "加载项目", true, Self::load_project))
                    .child(button(
                        cx,
                        "打包可移植项目",
                        self.loaded.is_some(),
                        Self::package_portable,
                    )),
            )
            .child(note(
                "打包：项目 + 插图 + 字体复制到同一目录，整目录拷走即可在任何机器打开并成书。",
            ))
            .child(note(if self.project.dirty {
                "有未正式保存的修改（●）。Cmd/Ctrl+S 保存，Cmd/Ctrl+Shift+S 另存为。"
            } else {
                "Cmd/Ctrl+S 保存，Cmd/Ctrl+Shift+S 另存为。"
            }))
            .when_some(self.project.last_saved, |d, t| {
                let mins = t.elapsed().map(|d| d.as_secs() / 60).unwrap_or(0);
                d.child(note(format!(
                    "上次正式保存：{}",
                    if mins == 0 {
                        "刚刚".to_owned()
                    } else if mins < 60 {
                        format!("{mins} 分钟前")
                    } else {
                        format!("{} 小时前", mins / 60)
                    }
                )))
            })
            .child(note(
                ".ngproj 保存正文、章节、书籍信息、规则库与排版方案。自动恢复存档不是正式保存。",
            ))
            .when(!self.project.recoveries.is_empty(), |d| {
                d.child(heading("恢复自动保存"))
                    .child(note(
                        "自动恢复存档不是正式保存；恢复后请用「保存项目」另存为正式项目。",
                    ))
                    .children({
                        // 按书籍分组（报告 6.1）：同名书稿的恢复存档归在一起。
                        let mut groups: std::collections::BTreeMap<
                            String,
                            Vec<&project::RecoveryInfo>,
                        > = std::collections::BTreeMap::new();
                        for info in &self.project.recoveries {
                            let title = info.title.clone().unwrap_or_else(|| {
                                info.path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned()
                            });
                            groups.entry(title).or_default().push(info);
                        }
                        let mut elems: Vec<gpui::Div> = Vec::new();
                        for (title, infos) in groups {
                            elems.push(
                                note(format!("《{title}》 · {} 份存档", infos.len()))
                                    .text_color(rgb(0x145f53)),
                            );
                            for info in infos {
                                let when = info
                                    .modified
                                    .and_then(|t| t.elapsed().ok())
                                    .map(|d| {
                                        let mins = d.as_secs() / 60;
                                        if mins < 60 {
                                            format!("{mins} 分钟前")
                                        } else {
                                            format!("{} 小时前", mins / 60)
                                        }
                                    })
                                    .unwrap_or_else(|| "时间未知".into());
                                let size = format!("{:.1} MB", info.bytes as f64 / 1_048_576.);
                                let path = info.path.clone();
                                let confirming =
                                    self.project.delete_confirm.as_ref() == Some(&path);
                                let open_path = path.clone();
                                let del_path = path;
                                elems.push(
                                    column()
                                        .gap_1()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(0xeef4f1))
                                        .child(note(format!("{when} · {size}")))
                                        .child(
                                            note(info.path.display().to_string())
                                                .truncate()
                                                .text_ellipsis_middle(),
                                        )
                                        .child(
                                            row()
                                                .child(button(cx, "恢复", true, move |v, cx| {
                                                    v.open(open_path.clone(), cx)
                                                }))
                                                .child(button(
                                                    cx,
                                                    if confirming {
                                                        "确认删除"
                                                    } else {
                                                        "删除"
                                                    },
                                                    true,
                                                    move |v, cx| {
                                                        v.request_delete_recovery(
                                                            del_path.clone(),
                                                            cx,
                                                        )
                                                    },
                                                )),
                                        ),
                                );
                            }
                        }
                        elems
                    })
                    .child(choices(
                        cx,
                        "恢复存档保留份数（清理时保留最近 N 份）",
                        self.project.keep,
                        [("3", 3usize), ("5", 5), ("10", 10), ("20", 20)],
                        |v, n| v.project.keep = n,
                    ))
                    .child(toggle(
                        cx,
                        "按书籍保留（每本书各保留最近 N 份）",
                        self.project.keep_per_book,
                        |v| v.project.keep_per_book = !v.project.keep_per_book,
                    ))
                    .child(row().child(button(
                        cx,
                        if self.project.cleanup_confirm {
                            "确认清理"
                        } else {
                            "清理旧存档"
                        },
                        !self.cleanup_candidates().is_empty(),
                        Self::request_recovery_cleanup,
                    )))
            })
            .child(heading("最近打开"))
            .when(self.project.recent.is_empty(), |d| {
                d.child(note("暂无记录"))
            })
            .children(
                self.project
                    .recent
                    .iter()
                    .enumerate()
                    .map(|(i, p)| paths("recent", i, PathBuf::from(p))),
            )
            .child(heading("处理记录"))
            .when(self.project.history.is_empty(), |d| {
                d.child(note("暂无处理记录。"))
            })
            .children(self.project.history.iter().take(10).map(|r| {
                let when = std::time::UNIX_EPOCH
                    .elapsed()
                    .map(|now| now.as_secs().saturating_sub(r.at) / 60)
                    .map(|mins| {
                        if mins < 60 {
                            format!("{mins} 分钟前")
                        } else {
                            format!("{} 小时前", mins / 60)
                        }
                    })
                    .unwrap_or_default();
                note(format!("{} · {} · {}", r.action, when, r.detail))
            }))
    }

    /// 一键制作向导面板（报告 §10 第四轮）：六步引导，复用既有操作。
    pub(super) fn wizard_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let has_book = self.loaded.is_some();
        let step = self.wizard_step;
        let titles = [
            "打开小说",
            "选择整理方案",
            "检查书名 / 作者 / 封面",
            "选择输出格式与位置",
            "整理预览",
            "确认并制作",
        ];
        let mut col = column()
            .gap_2()
            .child(heading(&format!("制作向导 · 步骤 {}/6", step + 1)))
            .child(note(titles[step.min(5)]));
        col = match step {
            0 => col.child(note("打开 TXT 或加载项目开始。")).child(action(
                cx,
                "打开小说",
                true,
                Self::open_dialog,
            )),
            1 => col
                .child(
                    row()
                        .child(button(cx, "智能整理", true, |v, cx| {
                            v.apply_preset("智能整理", cx)
                        }))
                        .child(button(cx, "保守整理", true, |v, cx| {
                            v.apply_preset("保守整理", cx)
                        }))
                        .child(button(cx, "网文精校", true, |v, cx| {
                            v.apply_preset("网文精校", cx)
                        }))
                        .child(button(cx, "Kindle成书", true, |v, cx| {
                            v.apply_preset("Kindle成书", cx)
                        })),
                )
                .child(toggle(
                    cx,
                    "不整理，直接制作（跳过整理与预览）",
                    self.wizard_skip,
                    |v| {
                        v.wizard_skip = !v.wizard_skip;
                        if v.wizard_skip {
                            v.wizard_plan_chosen = true;
                        }
                    },
                ))
                .child(note(
                    "勾选后按当前书稿内容直接导出，不做任何整理；第 5 步仍会列出风险项供核对。",
                )),
            2 => col
                .child(note("书名"))
                .child(self.title_field.clone())
                .child(note("作者"))
                .child(self.author_field.clone())
                .child(row().child(button(cx, "选择封面图片", true, Self::pick_cover))),
            3 => col
                .child(choices(
                    cx,
                    "输出格式",
                    self.export.format,
                    [Format::Epub, Format::Mobi, Format::Azw3, Format::All].map(|f| (f.label(), f)),
                    |v, f| v.export.format = f,
                ))
                .child(row().child(button(cx, "选择输出位置", true, Self::pick_output))),
            4 => col
                .child(note(if self.wizard_skip {
                    "已选择「不整理，直接制作」：本步跳过，可直接下一步。"
                } else if self.preview.is_some() {
                    "有未确认的整理预览：请在预览页确认或放弃。"
                } else if self.wizard_organize_ok() {
                    "整理已确认且与当前书稿/配置一致，可以下一步。"
                } else {
                    "生成整理预览，逐处确认后再制作；修改方案或正文后须重新确认。"
                }))
                .child(action(cx, "整理预览", has_book, Self::auto_preview))
                .child(toggle(
                    cx,
                    "不整理，直接制作（跳过整理与预览）",
                    self.wizard_skip,
                    |v| {
                        v.wizard_skip = !v.wizard_skip;
                        if v.wizard_skip {
                            v.wizard_plan_chosen = true;
                        }
                    },
                )),
            _ => {
                // 最终摘要（报告 §6.3）：书名/格式/章节数/输出位置/风险项，
                // 须明确勾选确认后才允许制作。
                let book = self.loaded.as_ref().map(|l| l.doc.book());
                let title = book.map_or_else(String::new, |b| b.title.clone());
                let chapters = book.map_or(0, |b| b.chapters.len());
                let out = self
                    .output_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "未选择".into());
                let mut risks = Vec::new();
                if !self.issues.is_empty() {
                    risks.push(format!("标题问题 {} 处", self.issues.len()));
                }
                if !self.flagged.is_empty() {
                    risks.push(format!("告警章节 {} 章", self.flagged.len()));
                }
                let missing = self.image_list.iter().filter(|(_, ok)| !ok).count();
                if missing > 0 {
                    risks.push(format!("缺失插图 {} 张", missing));
                }
                if !self.audit.hits.is_empty() {
                    risks.push(format!("审核命中 {} 处未处理", self.audit.hits.len()));
                }
                if self.wizard_skip {
                    risks.push("未整理：按当前内容直接导出".to_owned());
                }
                col.child(note("只导出当前已确认内容，不重复整理。"))
                    .child(note(format!("书名：{title}")))
                    .child(note(format!(
                        "格式：{} · 章节数：{chapters}",
                        self.export.format.label()
                    )))
                    .child(note(format!("输出位置：{out}")))
                    .child(
                        note(if risks.is_empty() {
                            "风险项：无".to_owned()
                        } else {
                            format!("风险项：{}", risks.join("；"))
                        })
                        .text_color(rgb(0xa34a17)),
                    )
                    .child(toggle(
                        cx,
                        "我已确认书名、格式、章节数与输出位置",
                        self.wizard_confirmed,
                        |v| {
                            v.wizard_confirmed = !v.wizard_confirmed;
                        },
                    ))
                    .child(action(
                        cx,
                        "制作电子书",
                        has_book && self.wizard_confirmed && self.wizard_organize_ok(),
                        Self::export,
                    ))
            }
        };
        // 未完成原因常显（报告 §6.3），不只靠点击「下一步」报错。
        let reason = match step {
            0 if !has_book => Some("请先打开小说"),
            1 if !(self.wizard_plan_chosen || self.wizard_skip) => {
                Some("请选择整理方案，或勾选「不整理，直接制作」")
            }
            2 if self
                .loaded
                .as_ref()
                .is_none_or(|l| l.doc.book().title.trim().is_empty()) =>
            {
                Some("请先填写书名")
            }
            3 if self.output_dir().is_none() => Some("请先选择输出位置"),
            4 if !self.wizard_organize_ok() => Some(if self.preview.is_some() {
                "有未确认的整理预览：请先确认或放弃"
            } else {
                "请先生成并确认整理预览，或选择「不整理，直接制作」"
            }),
            5 if !self.wizard_confirmed => Some("请勾选确认最终导出内容"),
            _ => None,
        };
        col.child(
            row()
                .child(button(cx, "上一步", step > 0, Self::wizard_prev))
                .child(button(
                    cx,
                    "下一步",
                    step < 5 && self.wizard_can_next(),
                    Self::wizard_next,
                ))
                .child(button(cx, "关闭向导", true, Self::close_wizard)),
        )
        .when_some(reason, |d, r| d.child(note(r).text_color(rgb(0xa34a17))))
    }

    pub(super) fn batch_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let idle = !self.batch_running();
        let ready = idle
            && self.batch.out.is_some()
            && !self.batch.inputs.is_empty()
            && self.plan.validate().is_ok();
        let books = self.batch.books_slot.lock().unwrap().clone();
        let resumable = idle
            && (self.batch.reports.iter().any(|r| !r.ok)
                || (!self.batch.finished
                    && books
                        .iter()
                        .any(|b| !matches!(b.stage, core::batch::BookStage::Done))));
        column()
            .child(heading("批处理"))
            .child(note(format!("任务状态：{}", self.batch_phase())))
            .child(
                row()
                    .child(button(cx, "选择输入文件", idle, Self::batch_pick_inputs))
                    .child(button(cx, "选择目录", idle, Self::batch_pick_dir))
                    .child(button(cx, "选择输出目录", idle, Self::batch_pick_out)),
            )
            .child(toggle(cx, "递归子目录", self.batch.recursive, |v| {
                v.batch.recursive = !v.batch.recursive;
            }))
            .child(note(format!(
                "输入 {} 项（文件/目录，仅 .txt，自然排序）· {}",
                self.batch.inputs.len(),
                self.export.format.label()
            )))
            // 输入清单可见可移除（Phase 2）：最多展示 30 项，其余计数提示。
            .children(self.batch.inputs.iter().take(30).enumerate().map(|(i, p)| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.display().to_string());
                row()
                    .child(note(format!("{}. {name}", i + 1)).flex_1().min_w_0())
                    .child(button(cx, "移除", idle, move |v, cx| {
                        v.batch_remove_input(i, cx)
                    }))
            }))
            .when(self.batch.inputs.len() > 30, |d| {
                d.child(note(format!("… 等共 {} 项", self.batch.inputs.len())))
            })
            .child(note(self.batch.out.as_ref().map_or_else(
                || "尚未选择输出目录".into(),
                |p| p.display().to_string(),
            )))
            .child(note(self.rule_summary()))
            .child(note(
                "批处理使用自动探测编码，直接执行当前排版、已启用的规则、已授权的替换对与拼音词表。可先用单本「整理预览」复核。",
            ))
            .child(note("失败重试次数（0 表示不重试）："))
            .child(self.batch.retry_field.clone())
            .when_some(self.plan.validate().err(), |d, e| {
                d.child(note(e.to_string()).text_color(rgb(0xa34a17)))
            })
            .when(!idle, |d| {
                let (i, total, file) = self.batch.progress.lock().unwrap().clone();
                d.child(
                    note(if total == 0 {
                        "正在准备…".to_owned()
                    } else {
                        format!("进度 {}/{total} · {file}", i + 1)
                    })
                    .text_color(rgb(0x975412)),
                )
            })
            // 运行前确认（Phase 2）：核对输入/输出/规则后再执行。
            .when(self.batch.confirm_run && idle, |d| {
                d.child(heading("确认运行批处理？"))
                    .child(note(format!(
                        "输入 {} 项 → {}\n{}",
                        self.batch.inputs.len(),
                        self.batch.out.as_ref().map_or_else(
                            || "（未选择输出目录）".into(),
                            |p| p.display().to_string(),
                        ),
                        self.rule_summary()
                    )))
                    .child(
                        row()
                            .child(button(cx, "确认运行", ready, |v, cx| {
                                v.batch.confirm_run = false;
                                v.batch_run(cx);
                            }))
                            .child(button(cx, "返回修改", true, |v, cx| {
                                v.batch.confirm_run = false;
                                cx.notify();
                            })),
                    )
            })
            .child(
                row()
                    .child(button(
                        cx,
                        if idle {
                            "运行批处理"
                        } else {
                            "运行中…"
                        },
                        ready && !self.batch.confirm_run,
                        |v, cx| {
                            v.batch.confirm_run = true;
                            cx.notify();
                        },
                    ))
                    .child(button(cx, "取消批处理", !idle, Self::batch_cancel))
                    .child(button(cx, "续跑", resumable, Self::batch_resume)),
            )
            // 逐书阶段（P1-05）：运行中与结束后都可查看每本书的状态。
            .when(!books.is_empty(), |d| {
                d.child(heading("逐书进度")).children(books.iter().map(|b| {
                    let stage = match b.stage {
                        core::batch::BookStage::Pending => "等待",
                        core::batch::BookStage::Running => "处理中",
                        core::batch::BookStage::Done => "成功",
                        core::batch::BookStage::Failed => "失败",
                        core::batch::BookStage::Cancelled => "已取消",
                    };
                    let name = std::path::Path::new(&b.file)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| b.file.clone());
                    note(format!("{stage} · {name}"))
                        .when(matches!(b.stage, core::batch::BookStage::Failed), |d| {
                            d.text_color(rgb(0xa34a17))
                        })
                }))
            })
            .when(!self.batch.reports.is_empty(), |d| {
                d.child(heading("处理结果"))
            })
            .children(self.batch.reports.iter().map(|r| {
                note(format!(
                    "{} · {}\n{}",
                    if r.ok { "成功" } else { "失败" },
                    r.file,
                    r.message
                ))
                .when(!r.ok, |d| d.text_color(rgb(0xa34a17)))
            }))
    }
}
