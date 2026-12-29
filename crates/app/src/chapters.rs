//! 章节整理面板：目录过滤/多选删除/重排去重、本章调整（移动/合并/拆分/
//! 层级）、批量重编号与全书重分章，以及章节告警清单（报告 §7.1 模块拆分）。
use super::panels::{button, checkbox, choices, clickable, column, heading, note, pager, row};
use super::*;

impl AppView {
    pub(super) fn chapters_panel(&self, cx: &Context<Self>) -> gpui::Div {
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
}
