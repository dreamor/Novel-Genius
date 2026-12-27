//! 文件操作及恢复会话。只在创建文档时解析 TXT；项目往返与成书直接消费确认过的书籍。
use super::*;
use novel_genius_core::text::{Encoding, EncodingMeta, Newline};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn load(path: &Path) -> core::Result<Project> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ngproj"))
    {
        return Project::load(path);
    }
    let (decoded, meta) = text::decode_strict_with_meta(&fs::read(path)?)?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("小说");
    let (title, author) = publication::suggest_metadata(stem, &decoded);
    let mut p = Project::from_source_text(
        &decoded,
        &title,
        author.as_deref(),
        RuleLibrary::with_builtin(),
        meta,
        Some(path),
    )?;
    p.plan = Plan::standard();
    Ok(p)
}

fn encoding_index(meta: EncodingMeta) -> usize {
    match meta.encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => usize::from(meta.has_bom),
        Encoding::Gb18030 => 2,
        Encoding::Utf16Le => {
            if meta.has_bom {
                3
            } else {
                5
            }
        }
        Encoding::Utf16Be => {
            if meta.has_bom {
                4
            } else {
                6
            }
        }
        Encoding::Big5 => 7,
    }
}
fn output_encoding(i: usize) -> EncodingMeta {
    let encoding = match i {
        1 => Encoding::Utf8Bom,
        2 => Encoding::Gb18030,
        3 | 5 => Encoding::Utf16Le,
        4 | 6 => Encoding::Utf16Be,
        7 => Encoding::Big5,
        _ => Encoding::Utf8,
    };
    EncodingMeta {
        encoding,
        has_bom: matches!(i, 1 | 3 | 4),
    }
}

fn new_file(path: &Path, bytes: &[u8]) -> core::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    file.write_all(bytes)?;
    Ok(())
}

impl AppView {
    fn choose(
        &mut self,
        dialog: rfd::AsyncFileDialog,
        save: bool,
        cx: &mut Context<Self>,
        callback: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        if !self.idle() {
            return;
        }
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let file = if save {
                dialog.save_file().await
            } else {
                dialog.pick_file().await
            };
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                if let Some(f) = file {
                    callback(v, f.path().to_owned(), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn open_dialog(&mut self, cx: &mut Context<Self>) {
        self.choose(
            rfd::AsyncFileDialog::new().add_filter("小说或项目", &["txt", "ngproj"]),
            false,
            cx,
            Self::open,
        );
    }
    pub(super) fn load_project(&mut self, cx: &mut Context<Self>) {
        self.choose(
            rfd::AsyncFileDialog::new().add_filter("项目", &["ngproj"]),
            false,
            cx,
            Self::open,
        );
    }
    pub(super) fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        // 若上一会话还有防抖草稿任务，立即转交保存，不能让旧任务在新书中取快照。
        if self.edit_timer.is_some() {
            self.save_recovery(cx);
        }
        self.work(
            "正在打开…",
            cx,
            move || {
                let p = load(&path)?;
                let meta = p.encoding_meta()?;
                let nl = p.newline_kind()?;
                Ok((path, p, meta, nl))
            },
            |v, (path, p, meta, nl), cx| {
                v.edit_timer = None;
                v.save_sequence += 1;
                v.edit_mode = false;
                v.preview = None;
                v.show_original = false;
                v.draft.clear();
                v.editor.update(cx, |e, cx| e.set_value(String::new(), cx));
                let project_file = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("ngproj"));
                v.project_label = if project_file {
                    path.display().to_string()
                } else {
                    String::new()
                };
                v.txt_encoding = encoding_index(meta);
                v.txt_newline = match nl {
                    Newline::Lf => 0,
                    Newline::CrLf => 1,
                    Newline::Cr => 2,
                };
                v.title_field
                    .update(cx, |f, cx| f.set_value(p.book.title.clone(), cx));
                v.author_field.update(cx, |f, cx| {
                    f.set_value(p.book.author.clone().unwrap_or_default(), cx)
                });
                v.plan = p.plan;
                v.rules = p.rules;
                // 项目也可能来自旧版或外部。规则定义恢复，执行必须重新授权。
                v.rules.disable_all();
                v.rule_page = 0;
                v.literal_page = 0;
                v.review_terms.clear();
                v.sandbox_out.clear();
                v.cover = Cover::Text;
                v.cover_label = "文字封面".into();
                v.embed_font = false;
                v.font_bytes = None;
                v.font_label = "未选择字体".into();
                v.review_pairs.clear();
                v.audit_findings.clear();
                v.chapter_additional
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
                v.collapsed.clear();
                v.selected = 0;
                v.chapter_scroll = UniformListScrollHandle::new();
                let file = path.display().to_string();
                project::push_recent(&file);
                v.recent = project::load_recent();
                v.loaded = Some(Loaded {
                    doc: Document::new(p.book),
                    source: p.source_path.map(PathBuf::from),
                    path,
                    meta,
                    newline: nl,
                    recovery: Recovery::new(),
                });
                v.refresh(cx);
                v.report(
                    format!("{file} · {} · {:?}", project::encoding_label(meta), nl),
                    cx,
                );
            },
        );
    }
    fn current_book(&self, cx: &App) -> Option<OwnedBook> {
        let mut b = self.loaded.as_ref()?.doc.book().clone();
        b.title = self.title_field.read(cx).value().trim().into();
        let author = self.author_field.read(cx).value().trim();
        b.author = (!author.is_empty()).then(|| author.into());
        Some(b)
    }
    fn snapshot(&self, cx: &App) -> Option<Project> {
        let l = self.loaded.as_ref()?;
        let mut book = self.current_book(cx)?;
        if self.edit_mode {
            // 只保存稳定的、非 IME 组字状态的草稿，不提交工作区历史。
            let mut draft = Document::new(book);
            draft
                .replace_body(self.selected, &text::normalize_to_lf(&self.draft))
                .ok()?;
            book = draft.book().clone();
        }
        Some(Project::from_book(
            book,
            self.rules.clone(),
            self.plan.clone(),
            l.meta,
            l.newline,
            l.source.as_deref(),
        ))
    }
    pub(super) fn defer_save(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(Duration::from_millis(800));
        self.edit_timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |v, cx| v.save_recovery(cx));
        }));
    }
    pub(super) fn settings_changed(&mut self, cx: &mut Context<Self>) {
        if self.loaded.is_some() {
            self.defer_save(cx);
        }
        cx.notify();
    }
    pub(super) fn save_recovery(&mut self, cx: &mut Context<Self>) {
        self.edit_timer = None;
        let Some(l) = &self.loaded else {
            return;
        };
        let session = l.recovery.clone();
        let Some(p) = self.snapshot(cx) else {
            return;
        };
        self.save_sequence += 1;
        let seq = self.save_sequence;
        let job = cx
            .background_executor()
            .spawn(async move { session.save(seq, &p) });
        cx.spawn(async move |this, cx| {
            let saved = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.save_sequence == seq {
                    if let Err(e) = saved {
                        v.report(format!("自动保存失败：{e}"), cx);
                    } else {
                        v.recoveries = project::recoveries();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    pub(super) fn save_project(&mut self, cx: &mut Context<Self>) {
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("项目", &["ngproj"])
                .set_file_name("book.ngproj"),
            true,
            cx,
            |v, path, cx| {
                if !path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("ngproj"))
                {
                    v.report("请使用 .ngproj 扩展名", cx);
                    return;
                }
                let Some(p) = v.snapshot(cx) else {
                    return;
                };
                v.work(
                    "保存中…",
                    cx,
                    move || {
                        p.save(&path)?;
                        Ok(path)
                    },
                    |v, path, cx| {
                        v.project_label = path.display().to_string();
                        v.report(format!("已保存 {}", path.display()), cx);
                    },
                );
            },
        );
    }
    /// 导出章节标题列表（顺序/标题/字数/检查标记），对应 txtFormat 的「导出章节标题列表」。
    pub(super) fn export_chapter_list(&mut self, cx: &mut Context<Self>) {
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .set_file_name("章节标题列表.txt"),
            true,
            cx,
            |v, path, cx| {
                let Some(book) = v.current_book(cx) else {
                    return;
                };
                match fs::write(&path, heading::export_list(&book).as_bytes()) {
                    Ok(()) => v.report(format!("已导出章节标题列表：{}", path.display()), cx),
                    Err(e) => v.report(format!("导出章节列表失败：{e}"), cx),
                }
            },
        );
    }
    pub(super) fn export_txt(&mut self, cx: &mut Context<Self>) {
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .set_file_name("整理后.txt"),
            true,
            cx,
            |v, path, cx| {
                let Some(l) = &v.loaded else {
                    return;
                };
                let book = l.doc.book().clone();
                let meta = output_encoding(v.txt_encoding);
                let nl = match v.txt_newline {
                    0 => Newline::Lf,
                    2 => Newline::Cr,
                    _ => Newline::CrLf,
                };
                v.work(
                    "导出 TXT…",
                    cx,
                    move || {
                        let content = text::restore_newline(&book.to_text(), nl);
                        new_file(&path, &text::encode(&content, meta)?)?;
                        Ok(path)
                    },
                    |v, path, cx| v.report(format!("TXT：{}", path.display()), cx),
                );
            },
        );
    }
    pub(super) fn pick_cover(&mut self, cx: &mut Context<Self>) {
        self.choose(
            rfd::AsyncFileDialog::new().add_filter("图片", &["jpg", "jpeg", "png", "gif", "svg"]),
            false,
            cx,
            |v, path, cx| {
                v.work(
                    "读取封面…",
                    cx,
                    move || {
                        let mime = match path
                            .extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default()
                            .to_lowercase()
                            .as_str()
                        {
                            "png" => "image/png",
                            "gif" => "image/gif",
                            "svg" => "image/svg+xml",
                            "jpg" | "jpeg" => "image/jpeg",
                            _ => return Err(core::Error::Book("不支持的封面格式".into())),
                        };
                        let bytes = fs::read(&path)?;
                        Ok((
                            path,
                            Cover::Image {
                                bytes,
                                mime: mime.into(),
                            },
                        ))
                    },
                    |v, (path, cover), cx| {
                        v.cover = cover;
                        v.cover_label = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        v.report("已载入图片封面", cx);
                    },
                );
            },
        );
    }
    fn export_options(&self) -> ExportOptions {
        let style = match self.theme {
            Theme::Webnovel => StyleOptions::webnovel(),
            Theme::Classic => StyleOptions::classic(),
            _ => StyleOptions::simple(),
        };
        ExportOptions {
            version: self.epub_version,
            cover: self.cover.clone(),
            style,
            include_ncx: true,
            // 原始字体字节；导出时按全书用字自动子集化（单本/批处理逐文件裁剪）。
            embed_font: if self.embed_font {
                self.font_bytes.clone()
            } else {
                None
            },
        }
    }
    pub(super) fn pick_font(&mut self, cx: &mut Context<Self>) {
        self.choose(
            rfd::AsyncFileDialog::new().add_filter("字体", &["ttf", "ttc", "otf"]),
            false,
            cx,
            |v, path, cx| {
                v.work(
                    "读取字体…",
                    cx,
                    move || Ok((path.clone(), fs::read(&path)?)),
                    |v, (path, bytes), cx| {
                        v.font_label = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        v.font_bytes = Some(bytes);
                        v.embed_font = true;
                        v.report("已载入字体，导出时按用字子集化嵌入", cx);
                    },
                );
            },
        );
    }
    pub(super) fn import_review_pairs(&mut self, cx: &mut Context<Self>) {
        self.import(
            "txt",
            |v, s| {
                v.review_pairs = core::review::parse_pairs(s);
                Ok(format!("导入 {} 对错字/敏感词替换", v.review_pairs.len()))
            },
            cx,
        );
    }
    pub(super) fn export(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(book) = self.current_book(cx) else {
            return;
        };
        if book.title.is_empty() {
            self.report("请填写书名", cx);
            return;
        }
        let base = self
            .loaded
            .as_ref()
            .unwrap()
            .path
            .parent()
            .unwrap_or(Path::new("."));
        let dir = base.join(format!(
            "novel-genius-export-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        ));
        let opts = self.export_options();
        let formats = self.format.kinds();
        self.work(
            "正在制作电子书…",
            cx,
            move || {
                if let Err(e) =
                    publication::export_with_options(&book.as_book(), &dir, formats, None, &opts)
                {
                    if dir.join("book.epub").is_file() {
                        return Err(core::Error::Book(format!(
                            "EPUB 已保留在 {}，{e}",
                            dir.display()
                        )));
                    }
                    return Err(e);
                }
                Ok(dir)
            },
            |v, dir, cx| v.report(format!("完成：{}", dir.display()), cx),
        );
    }
    fn import(
        &mut self,
        ext: &'static str,
        apply: impl FnOnce(&mut Self, &str) -> core::Result<String> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.choose(
            rfd::AsyncFileDialog::new().add_filter("导入", &[ext]),
            false,
            cx,
            |v, path, cx| {
                v.work(
                    "正在导入…",
                    cx,
                    move || Ok(text::decode_strict(&fs::read(path)?)?.0),
                    |v, s, cx| match apply(v, &s) {
                        Ok(msg) => {
                            v.settings_changed(cx);
                            v.report(msg, cx);
                        }
                        Err(e) => v.report(e.to_string(), cx),
                    },
                );
            },
        );
    }
    pub(super) fn load_custreg(&mut self, cx: &mut Context<Self>) {
        self.import(
            "txt",
            |v, s| {
                v.rule_page = v.rules.rules.len() / 8;
                let n = v.rules.add_custreg(s)?;
                Ok(format!("已导入 {n} 条，均未启用"))
            },
            cx,
        );
    }
    pub(super) fn load_remove(&mut self, cx: &mut Context<Self>) {
        self.import(
            "txt",
            |v, s| {
                v.literal_page = v.rules.literals.len() / 8;
                let n = v.rules.add_remove(s);
                Ok(format!("已导入 {n} 条，字面删除未启用"))
            },
            cx,
        );
    }
    pub(super) fn import_rules(&mut self, cx: &mut Context<Self>) {
        self.import(
            "json",
            |v, s| {
                v.rules = RuleLibrary::from_json(s)?;
                v.rule_page = 0;
                v.literal_page = 0;
                Ok("已导入规则库，请逐条启用".into())
            },
            cx,
        );
    }
    pub(super) fn import_review(&mut self, cx: &mut Context<Self>) {
        self.import(
            "txt",
            |v, s| {
                v.review_terms = core::legacy_import::parse_review_list(s);
                v.review_count = None;
                Ok(format!("导入 {} 个审阅词", v.review_terms.len()))
            },
            cx,
        );
    }
    pub(super) fn import_plan(&mut self, cx: &mut Context<Self>) {
        self.import(
            "json",
            |v, s| {
                let plan: Plan =
                    serde_json::from_str(s).map_err(|e| core::Error::Book(e.to_string()))?;
                plan.validate()?;
                v.plan = plan;
                Ok("排版方案已载入，未修改正文".into())
            },
            cx,
        );
    }
    fn write_json(&mut self, json: core::Result<String>, name: &str, cx: &mut Context<Self>) {
        let data = match json {
            Ok(s) => s,
            Err(e) => {
                self.report(e.to_string(), cx);
                return;
            }
        };
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("JSON", &["json"])
                .set_file_name(name),
            true,
            cx,
            move |v, path, cx| {
                v.work(
                    "写入 JSON…",
                    cx,
                    move || new_file(&path, data.as_bytes()),
                    |v, _, cx| v.report("已导出 JSON", cx),
                );
            },
        );
    }
    pub(super) fn export_rules(&mut self, cx: &mut Context<Self>) {
        self.write_json(self.rules.to_json(), "rules.json", cx);
    }
    pub(super) fn export_plan(&mut self, cx: &mut Context<Self>) {
        let json = self.plan.validate().and_then(|_| {
            serde_json::to_string_pretty(&self.plan).map_err(|e| core::Error::Book(e.to_string()))
        });
        self.write_json(json, "plan.json", cx);
    }
    pub(super) fn batch_pick_inputs(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let files = rfd::AsyncFileDialog::new()
                .add_filter("TXT", &["txt"])
                .pick_files()
                .await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                if let Some(files) = files {
                    v.batch_inputs = files.into_iter().map(|f| f.path().to_owned()).collect();
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn batch_pick_out(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let out = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                if let Some(f) = out {
                    v.batch_out = Some(f.path().to_owned());
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn batch_run(&mut self, cx: &mut Context<Self>) {
        let Some(out_dir) = self.batch_out.clone() else {
            return;
        };
        let job = core::batch::BatchJob {
            inputs: self.batch_inputs.clone(),
            rules: self.rules.clone(),
            out_dir,
            formats: self.format.kinds().to_vec(),
            export_epub: true,
        };
        let plan = self.plan.clone();
        let options = self.export_options();
        self.batch_running = true;
        self.work(
            "正在批量处理…",
            cx,
            move || {
                Ok(core::batch::run_with_plan(
                    &job,
                    None,
                    &plan,
                    &options,
                    |_, _, _| {},
                ))
            },
            |v, reports, cx| {
                let n = reports.iter().filter(|r| r.ok).count();
                v.report(format!("批处理成功 {n}/{}", reports.len()), cx);
                v.batch_reports = reports;
            },
        );
    }
}
