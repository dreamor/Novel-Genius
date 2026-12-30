//! 制作向导面板：六步引导（打开→方案→书籍信息→输出→预览→确认制作），
//! 未完成原因常显（报告 §6.3 / §7.1 模块拆分）。
use super::panels::{button, choices, column, heading, note, row, toggle};
use super::*;

impl AppView {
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
                    [
                        Format::Epub,
                        Format::Mobi,
                        Format::Mobi7,
                        Format::Azw3,
                        Format::All,
                    ]
                    .map(|f| (f.label(), f)),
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
}
