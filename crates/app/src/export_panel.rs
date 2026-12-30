//! 导出与项目面板：制作电子书、Calibre/字体/TXT 导出选项、项目存档与
//! 恢复存档管理、整理结果展示（报告 §6.1 / §7.1 模块拆分）。
use super::panels::{button, choices, clickable, column, heading, note, row, toggle};
use super::*;

impl AppView {
    pub(super) fn result_panel(&self, cx: &Context<Self>) -> gpui::Div {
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

    pub(super) fn export_panel(&self, cx: &Context<Self>) -> gpui::Div {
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
                [Format::Epub, Format::Mobi, Format::Mobi7, Format::Azw3, Format::All]
                    .map(|f| (f.label(), f)),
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

    pub(super) fn project_panel(&self, cx: &Context<Self>) -> gpui::Div {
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
}
