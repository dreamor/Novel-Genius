//! 右侧工具面板。所有改书操作交给 AppView，预览确认时由主视图接管。
use super::*;

fn column() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .gap_3()
}

fn row() -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .gap_1()
}

fn heading(label: &str) -> gpui::Div {
    div()
        .mt_2()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(TEXT))
        .child(label.to_owned())
}

fn note(text: impl Into<String>) -> gpui::Div {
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
fn clickable(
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

fn button(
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
fn pager(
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
        let body = match self.panel {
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
            .id(("tools", self.panel as usize))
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
            .child(note("输入编码 · 仅下次打开 TXT 生效，之后恢复自动"))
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
            .child(heading("方案预设 · 一键日常"))
            .child(note(
                "智能整理（推荐）：清洗+排版+标题规范化+章节整理；保守整理：仅修明确格式、不动版式；网文精校：智能+屏蔽码/句号分段（配合已授权规则）；Kindle成书：智能整理后导出。",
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
                "已启用规则 {} 条，删除词 {} 条，错字词对 {} 条。导出：TXT + {} + 报告。",
                self.rules.rules.iter().filter(|r| r.enabled).count(),
                if self.rules.literals_enabled {
                    self.rules.literals.len()
                } else {
                    0
                },
                if self.pairs_enabled {
                    self.review_pairs.len()
                } else {
                    0
                },
                self.format.label()
            )))
            .child(
                row()
                    .child(button(cx, "整理预览", has_book, Self::auto_preview))
                    .child(button(cx, "编辑本章", has_book, Self::begin_edit)),
            )
            .child(heading("查找替换"))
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
                            v.match_count = None;
                            cx.notify();
                        },
                    ))
                    .child(button(cx, "查找", has_book, Self::find))
                    .child(button(cx, "预览全部替换", has_book, Self::replace_all))
                    .when_some(self.match_count, |r, n| {
                        r.child(note(format!("命中 {n} 处")))
                    }),
            )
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
                    )),
            )
            .child(heading("自动排版方案"))
            .child(note(
                "保守排版和全关会停用规则、删除清单与替换对，不删除已导入的内容。",
            ))
            .child(
                row()
                    .child(button(cx, "智能整理", true, |v, cx| {
                        v.plan = core::automation::auto_plan();
                        v.settings_changed(cx);
                    }))
                    .child(button(cx, "保守排版", true, |v, cx| {
                        v.plan = Plan::standard();
                        v.rules.disable_all();
                        v.pairs_enabled = false;
                        v.settings_changed(cx);
                    }))
                    .child(button(cx, "全关", true, |v, cx| {
                        v.plan = Plan::default();
                        v.rules.disable_all();
                        v.pairs_enabled = false;
                        v.settings_changed(cx);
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
            .child(self.result_panel(cx))
            .child(self.audit_panel(cx))
    }

    fn result_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let Some((lines, output)) = &self.last_result else {
            return column();
        };
        let mut col = column()
            .child(heading("整理结果"))
            .children(lines.iter().map(|l| note(l.clone())));
        if let Some(dir) = output {
            col = col
                .child(note(format!("输出目录：{}", dir.display())))
                .child(note(
                    "产物：book.txt · book.epub · report.json（Kindle 格式另需 Calibre）",
                ));
            let dir = dir.clone();
            col = col.child(row().child(button(cx, "打开输出目录", true, move |v, cx| {
                v.open_output_dir(dir.clone(), cx)
            })));
        }
        col.child(
            row()
                .child(button(cx, "撤销整理", self.idle(), Self::undo_edit))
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
        if !self.audit_findings.is_empty() {
            let hits: usize = self.audit_findings.iter().map(|(_, n, _)| n).sum();
            col = col.child(note(format!("共 {hits} 处命中（检测→建议修复→预览）：")));
            for fix in &self.audit_fixes {
                let entry = self.audit_findings.iter().find(|(l, _, _)| l == fix.label);
                let count = entry.map_or(0, |(_, n, _)| *n);
                col = col.child(note(format!("{} · {count}", fix.label)).text_color(rgb(0x975412)));
                if let Some((_, _, samples)) = entry {
                    for s in samples.iter().take(2) {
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
            }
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
        let (bar, range) = pager(
            cx,
            "rules",
            self.rules.rules.len(),
            self.rule_page,
            |v, n| v.rule_page = n,
        );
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
                    .child(button(cx, "全部停用", enabled || self.pairs_enabled, |v, cx| {
                        v.rules.disable_all();
                        v.pairs_enabled = false;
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
            .when(self.rules.rules.is_empty(), |d| d.child(note("尚无规则")))
            .child(bar)
            .children(range.map(|i| self.rule_card(i, cx)))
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
                    .child(button(cx, "导入审阅词典", true, Self::import_review))
                    .child(button(
                        cx,
                        "扫描",
                        has_book && !self.review_terms.is_empty(),
                        Self::review_scan,
                    )),
            )
            .child(note(self.review_count.map_or_else(
                || "未扫描".into(),
                |n| format!("命中 {n} 处，仅提示"),
            )))
            .child(heading("错字/敏感词替换对"))
            .child(note(
                "格式：错→正（制表符/等号/空格/两行一组），兼容 txtFormat custerr.txt / replace.txt（推断格式）。仅替换正文，默认只供预览确认；授权后自动整理和批处理直接替换。",
            ))
            .child(
                row()
                    .child(button(cx, "导入替换对", true, Self::import_review_pairs))
                    .child(button(
                        cx,
                        "预览替换",
                        has_book && !self.review_pairs.is_empty(),
                        Self::apply_review_pairs,
                    )),
            )
            .child(note(format!("已导入 {} 对替换", self.review_pairs.len())))
            .when(!self.review_pairs.is_empty(), |d| {
                d.child(toggle(cx, "授权自动整理和批处理使用词对", self.pairs_enabled, |v| {
                    v.pairs_enabled = !v.pairs_enabled;
                }))
            })
            .child(heading("拼音还原（用户词表）"))
            .child(note(
                "无内置词典。导入用户确认的 拼音→汉字 词表（格式同替换对），仅替换正文中带声调的拼音（如 dēng→登）。默认只供预览确认；授权后自动整理直接还原。",
            ))
            .child(
                row()
                    .child(button(cx, "导入拼音词表", true, Self::import_pinyin))
                    .child(button(
                        cx,
                        "预览还原",
                        has_book && !self.pinyin_pairs.is_empty(),
                        Self::apply_pinyin,
                    )),
            )
            .child(note(format!("已导入 {} 对拼音还原词", self.pinyin_pairs.len())))
            .when(!self.pinyin_pairs.is_empty(), |d| {
                d.child(toggle(cx, "授权自动整理使用拼音词表", self.pinyin_enabled, |v| {
                    v.pinyin_enabled = !v.pinyin_enabled;
                }))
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
            .child(note(format!("匹配：{}", rule.pattern)))
            .when_some(
                rule.replacement.as_ref().filter(|s| !s.is_empty()),
                |d, s| d.child(note(format!("替换为：{s:?}"))),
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
            .child(note(
                "按章号稳定重排卷内章序（正文不变）；删除完全重复章（每组保留首个）；导出带 ??? 告警的章节清单。",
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
            .child(note(
                "目录中 Cmd 点击切换多选、Shift 点击选范围；「删除选中」逆序移除，预览确认，不可全选。",
            ))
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
                                    .enumerate()
                                    .filter(|(_, c)| c.level == 0)
                                    .map(|(i, _)| i)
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
                        v.chapter_op(|b| b.move_chapter(i, i - 1), cx)
                    }))
                    .child(button(cx, "下移", next, move |v, cx| {
                        v.chapter_op(|b| b.move_chapter(i, i + 1), cx)
                    }))
                    .child(button(cx, "与下章合并", next, move |v, cx| {
                        v.chapter_op(|b| b.merge_with_next(i), cx)
                    }))
                    .child(button(
                        cx,
                        "删除本章",
                        ready && count > 1,
                        move |v, cx| v.chapter_op(|b| b.remove(i), cx),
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
            .child(note("按指定字数均分（会重建手工边界）。"))
            .child(self.split_size.clone())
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
            .child(note(&self.cover_label))
            .child(
                row()
                    .child(choice(
                        cx,
                        "文字封面",
                        matches!(self.cover, Cover::Text),
                        |v, cx| {
                            v.cover = Cover::Text;
                            v.cover_label = "文字封面".into();
                            cx.notify();
                        },
                    ))
                    .child(button(cx, "选择图片", true, Self::pick_cover)),
            )
            .child(choices(
                cx,
                "电子书样式 · 不修改正文",
                self.theme,
                [
                    ("简洁", Theme::Simple),
                    ("网文护眼", Theme::Webnovel),
                    ("古籍", Theme::Classic),
                ],
                |v, n| v.theme = n,
            ))
    }

    fn export_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let ready = self.loaded.is_some() && !self.busy;
        column()
            .child(heading("制作电子书"))
            .child(choices(
                cx,
                "EPUB 版本",
                self.epub_version,
                [("EPUB 2", EpubVersion::V2), ("EPUB 3", EpubVersion::V3)],
                |v, n| v.epub_version = n,
            ))
            .child(choices(
                cx,
                "输出格式",
                self.format,
                [Format::Epub, Format::Mobi, Format::Azw3, Format::All].map(|f| (f.label(), f)),
                |v, f| v.format = f,
            ))
            .child(row().child(button(cx, "制作电子书", ready, Self::export)))
            .child(row().child(button(cx, "选择输出位置", true, Self::pick_output)))
            .child(note(self.export_base.as_ref().map_or_else(
                || "默认在原始 TXT 旁创建新目录。打开项目请先选择位置。".into(),
                |p| p.display().to_string(),
            )))
            .child(note(
                "制作电子书只导出当前已确认内容，不重复整理。两种导出均另存 UTF-8 TXT 和报告。Kindle 格式需本机安装 Calibre。",
            ))
            .child(heading("Calibre 转换器 · MOBI/AZW3 需要"))
            .child(self.converter_field.clone())
            .child(row().child(button(cx, "选择程序", true, Self::pick_converter)))
            .child(note(self.converter_status(cx)))
            .child(heading("嵌入字体 · 可选"))
            .child(note(&self.font_label))
            .child(
                row()
                    .child(toggle(cx, "嵌入字体", self.embed_font, |v| {
                        v.embed_font = !v.embed_font;
                    }))
                    .child(button(cx, "选择字体", true, Self::pick_font)),
            )
            .child(note(
                "按全书用字子集化 TTF/TTC/OTF 后嵌入 EPUB，显著减小体积。",
            ))
            .when(self.embed_font && self.font_bytes.is_none(), |d| {
                d.child(note("尚未选择字体，请先「选择字体」。").text_color(rgb(0xa34a17)))
            })
            .child(heading("导出 TXT"))
            .child(choices(
                cx,
                "编码",
                self.txt_encoding,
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
                |v, n| v.txt_encoding = n,
            ))
            .child(choices(
                cx,
                "换行",
                self.txt_newline,
                [("LF", 0), ("CRLF", 1), ("CR", 2)],
                |v, n| v.txt_newline = n,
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
            .child(note(if self.project_label.is_empty() {
                "尚未保存或加载项目"
            } else {
                &self.project_label
            }))
            .child(
                row()
                    .child(button(
                        cx,
                        "保存项目",
                        self.loaded.is_some(),
                        Self::save_project,
                    ))
                    .child(button(cx, "加载项目", true, Self::load_project)),
            )
            .child(note(".ngproj 保存正文、章节、书籍信息与规则库。"))
            .when(!self.recoveries.is_empty(), |d| {
                d.child(heading("恢复自动保存")).children(
                    self.recoveries
                        .iter()
                        .enumerate()
                        .map(|(i, p)| paths("recover", i, p.clone())),
                )
            })
            .child(heading("最近打开"))
            .when(self.recent.is_empty(), |d| d.child(note("暂无记录")))
            .children(
                self.recent
                    .iter()
                    .enumerate()
                    .map(|(i, p)| paths("recent", i, PathBuf::from(p))),
            )
    }

    fn batch_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let idle = !self.batch_running;
        let ready = idle
            && self.batch_out.is_some()
            && !self.batch_inputs.is_empty()
            && self.plan.validate().is_ok();
        column()
            .child(heading("批处理"))
            .child(
                row()
                    .child(button(cx, "选择输入文件", idle, Self::batch_pick_inputs))
                    .child(button(cx, "选择目录", idle, Self::batch_pick_dir))
                    .child(button(cx, "选择输出目录", idle, Self::batch_pick_out)),
            )
            .child(toggle(cx, "递归子目录", self.batch_recursive, |v| {
                v.batch_recursive = !v.batch_recursive;
            }))
            .child(note(format!(
                "输入 {} 项（文件/目录，仅 .txt，自然排序）· {}",
                self.batch_inputs.len(),
                self.format.label()
            )))
            .child(note(self.batch_out.as_ref().map_or_else(
                || "尚未选择输出目录".into(),
                |p| p.display().to_string(),
            )))
            .child(note(self.rule_summary()))
            .child(note(
                "批处理使用自动探测编码，直接执行当前排版、已启用的规则、已授权的替换对与拼音词表。可先用单本「整理预览」复核。",
            ))
            .child(note("失败重试次数（0 表示不重试）："))
            .child(self.batch_retry_field.clone())
            .when_some(self.plan.validate().err(), |d, e| {
                d.child(note(e.to_string()).text_color(rgb(0xa34a17)))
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
                        ready,
                        Self::batch_run,
                    ))
                    .child(button(cx, "取消批处理", !idle, Self::batch_cancel)),
            )
            .when(!self.batch_reports.is_empty(), |d| {
                d.child(heading("处理结果"))
            })
            .children(self.batch_reports.iter().map(|r| {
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
