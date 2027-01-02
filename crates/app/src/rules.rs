//! 规则库面板：正则规则/字面清单/规则方案/沙盒，以及错字敏感词审阅、
//! 替换对与拼音词表的管理界面（报告 §6.2 / §7.1 模块拆分）。
//! 词表增删改的业务逻辑在 dictionary.rs，授权收回规则（P0-04）在那里执行。
use super::panels::{button, choice, clickable, column, heading, note, pager, pill, row, toggle};
use super::*;

impl AppView {
    pub(super) fn rule_summary(&self) -> String {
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

    pub(super) fn rules_panel(&self, cx: &Context<Self>) -> gpui::Div {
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
            .child(note(
                "custreg 兼容提示：含超 255 字符后顾（如 {0,4096}）的 .NET 正则可能无法编译，需在规则库停用该条后再执行。",
            ))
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
                // NG-118/D06：分组筛选 chip 恒可点击（enabled 与 selected 解耦）——
                // 选中态只做 pill 配色呈现。旧实现把 active 传给 clickable 的
                // enabled，未选中的分组被禁用无法点击切换。
                r = r.child(clickable(
                    cx,
                    "group-all",
                    pill(
                        format!("全部 ({})", self.rules.rules.len()),
                        self.rule_editor.group_filter.is_empty(),
                    ),
                    true,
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
                        pill(g, active),
                        true,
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
            .child(note(if self.rule_editor.edit_id.is_some() {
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
        // NG-107：编辑按钮按稳定 ID 定位目标（列表重排不影响）。
        let rule_id = rule.id;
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
                        v.open_rule_editor(Some(rule_id), cx)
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
}
