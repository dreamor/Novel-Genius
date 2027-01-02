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

/// NG-118/D06：选中态只做视觉呈现（active 配色），可用性由调用方决定——
/// 与 [`clickable`] 的 enabled 参数语义解耦，分组筛选 chip 恒可点击。
pub(super) fn pill(label: impl Into<String>, active: bool) -> gpui::Div {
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
        .child(label.into())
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

pub(super) fn checkbox(label: &'static str, on: bool) -> gpui::Div {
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

pub(super) fn toggle(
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

pub(super) fn choice(
    cx: &Context<AppView>,
    label: &'static str,
    active: bool,
    set: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    clickable(cx, label, pill(label, active), true, set)
}

pub(super) fn choices<T: Clone + PartialEq + 'static>(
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
                    .child(button(cx, "迁移 EasyPub 配置", true, Self::import_easypub))
                    .child(button(cx, "导出方案", true, Self::export_plan)),
            )
            .child(note(
                "EasyPub 迁移只覆盖映射到的项（缩进/段间空行/行高/字号）；分章正则不自动应用，须人工确认。",
            ))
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

    pub(super) fn title_options(&self, cx: &Context<Self>) -> gpui::Div {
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

    pub(super) fn plan_actions(&self, cx: &Context<Self>) -> gpui::Div {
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

    /// 切换为文字封面：标脏并触发恢复。封面变更属可持久化改动，不再编辑便关闭
    /// 也不得丢失（此前仅刷新界面，不标脏不触发恢复）。
    pub(super) fn set_text_cover(&mut self, cx: &mut Context<Self>) {
        self.export.cover = Cover::Text;
        self.export.cover_label = "文字封面".into();
        self.export.cover_thumb = None;
        self.settings_changed(cx);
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
                        |v, cx| v.set_text_cover(cx),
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
}
