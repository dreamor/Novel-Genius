//! 文件操作及恢复会话。只在创建文档时解析 TXT；项目往返与成书直接消费确认过的书籍。
use super::*;
use novel_genius_core::text::{Encoding, EncodingMeta, Newline};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn parse_txt(path: &Path, bytes: &[u8], encoding: Option<Encoding>) -> core::Result<Project> {
    let (decoded, meta) = match encoding {
        Some(enc) => text::decode_with_encoding(bytes, enc)?,
        None => text::decode_strict_with_meta(bytes)?,
    };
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
    p.plan = core::automation::auto_plan();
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
        // 换书后旧会话不再有机会重试，不能只把最后一份快照交给后台。
        if !self.prepare_to_close(cx) {
            return;
        }
        let project_file = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("ngproj"));
        // 只在真正发起 TXT 读取时消费本次选择；取消选文件或打开项目均保留。
        let encoding = if project_file {
            None
        } else {
            self.input_encoding.take()
        };
        self.work(
            "正在打开…",
            cx,
            move || {
                let p = if project_file {
                    Project::load(&path)?
                } else {
                    parse_txt(&path, &fs::read(&path)?, encoding)?
                };
                let meta = p.encoding_meta()?;
                let nl = p.newline_kind()?;
                Ok((path, p, meta, nl))
            },
            move |v, (path, p, meta, nl), cx| {
                v.edit_timer = None;
                v.save_sequence += 1;
                v.edit_mode = false;
                v.preview = None;
                v.show_original = false;
                v.draft.clear();
                v.editor.update(cx, |e, cx| e.set_value(String::new(), cx));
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
                v.pairs_enabled = false;
                v.pinyin_pairs.clear();
                v.pinyin_enabled = false;
                v.audit_findings.clear();
                v.audit_fixes.clear();
                v.last_result = None;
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
                    from_project: project_file,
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
    fn current_book(&self, _cx: &App) -> Option<OwnedBook> {
        // 输入框的已上屏编辑已进入 Document；导出和快照绝不混入 IME 组字或预览值。
        Some(self.loaded.as_ref()?.doc.book().clone())
    }
    fn snapshot(&self, cx: &App) -> Option<Project> {
        let l = self.loaded.as_ref()?;
        let mut book = self.current_book(cx)?;
        if self.edit_mode {
            // 只保存稳定的、非 IME 组字状态的草稿，不提交工作区历史。
            let editor = self.editor.read(cx);
            let stable = if editor.composing() {
                &self.draft
            } else {
                editor.value()
            };
            let mut draft = Document::new(book);
            draft
                .replace_body(self.selected, &text::normalize_to_lf(stable))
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
    /// 关闭/换书不能依赖下一帧或异步回调。用同一会话的更高序号同步提交，
    /// 即使先前的后台任务迟到，也不能把最终快照覆盖回去。
    pub(super) fn flush_recovery(&mut self, cx: &App) -> core::Result<()> {
        let Some(l) = &self.loaded else {
            return Ok(());
        };
        let editor = self.editor.read(cx);
        let unobserved = self.edit_mode && !editor.composing() && editor.value() != self.draft;
        if !self.recovery_pending && !unobserved {
            return Ok(());
        }
        self.edit_timer = None;
        self.recovery_pending = true;
        self.save_sequence += 1;
        let snapshot = self
            .snapshot(cx)
            .ok_or_else(|| core::Error::Book("无法创建恢复快照".into()))?;
        l.recovery.save(self.save_sequence, &snapshot)?;
        self.recovery_pending = false;
        Ok(())
    }
    pub(super) fn prepare_to_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.edit_mode && self.editor.read(cx).composing() {
            self.report("请先确认输入法组字，再关闭窗口", cx);
            return false;
        }
        if let Err(e) = self.flush_recovery(cx) {
            self.report(format!("恢复存档失败，操作已取消：{e}"), cx);
            return false;
        }
        true
    }
    pub(super) fn defer_save(&mut self, cx: &mut Context<Self>) {
        // 不能等到防抖期结束才使上一个后台保存的回调失效。
        self.save_sequence += 1;
        self.recovery_pending = true;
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
        self.recovery_pending = true;
        self.save_sequence += 1;
        let Some(p) = self.snapshot(cx) else {
            self.report("自动保存失败：无法创建恢复快照", cx);
            return;
        };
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
                        v.recovery_pending = false;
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
                match core::workflow::write_new(&path, heading::export_list(&book).as_bytes()) {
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
    pub(super) fn output_dir(&self) -> Option<PathBuf> {
        let l = self.loaded.as_ref()?;
        let base = self.export_base.as_deref().or_else(|| {
            // 恢复存档不是小说所在目录；缺少来源时要求明确选择。
            if l.from_project {
                return None;
            }
            let source = l.source.as_deref()?;
            source.parent().filter(|p| p.is_dir())
        })?;
        Some(base.join(format!(
            "novel-genius-export-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        )))
    }
    pub(super) fn pick_output(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let out = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                if let Some(f) = out {
                    v.export_base = Some(f.path().to_owned());
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn export_options(&self) -> ExportOptions {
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
            // 插图相对路径以已加载源文件所在目录解析。
            image_base: self
                .loaded
                .as_ref()
                .and_then(|l| l.source.as_deref())
                .and_then(std::path::Path::parent)
                .map(std::path::Path::to_path_buf),
        }
    }
    pub(super) fn pick_converter(&mut self, cx: &mut Context<Self>) {
        self.choose(rfd::AsyncFileDialog::new(), false, cx, |v, path, cx| {
            v.converter_field
                .update(cx, |f, cx| f.set_value(path.display().to_string(), cx));
            v.report(format!("已指定 Calibre：{}", path.display()), cx);
        });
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
                v.pairs_enabled = false;
                v.review_pairs = core::review::parse_pairs(s);
                Ok(format!("导入 {} 对错字/敏感词替换", v.review_pairs.len()))
            },
            cx,
        );
    }
    /// 导入用户确认的拼音→汉字词表（无内置词典）；默认停用，须预览确认。
    pub(super) fn import_pinyin(&mut self, cx: &mut Context<Self>) {
        self.import(
            "txt",
            |v, s| {
                v.pinyin_enabled = false;
                v.pinyin_pairs = core::review::parse_pairs(s);
                Ok(format!(
                    "导入 {} 对拼音还原词（仅用户确认）",
                    v.pinyin_pairs.len()
                ))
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
        let Some(dir) = self.output_dir() else {
            self.report("请先选择输出目录", cx);
            return;
        };
        let opts = self.export_options();
        let formats = self.format.kinds();
        let converter = self.converter_path(cx);
        self.work(
            "正在制作电子书…",
            cx,
            move || {
                // 只发布已确认的书籍，不再次运行当前方案或已授权的规则。
                core::workflow::Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])?
                    .run(book)?
                    .publish(&dir, formats, converter.as_deref(), &opts)?;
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
        let inputs = match core::batch::collect_inputs(&self.batch_inputs, self.batch_recursive) {
            Ok(v) if !v.is_empty() => v,
            Ok(_) => {
                self.report("批处理未找到任何 TXT 输入", cx);
                return;
            }
            Err(e) => {
                self.report(e.to_string(), cx);
                return;
            }
        };
        let job = core::batch::BatchJob {
            inputs,
            rules: self.rules.clone(),
            out_dir,
            formats: self.format.kinds().to_vec(),
            export_epub: true,
        };
        let plan = self.plan.clone();
        let options = self.export_options();
        let pairs = self.authorized_pairs();
        let pinyin = self.authorized_pinyin();
        let retry = self
            .batch_retry_field
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(0);
        // 每次启动重置取消标志，供「取消批处理」按钮置位。
        self.batch_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel = self.batch_cancel.clone();
        self.batch_running = true;
        let control = core::batch::BatchControl {
            pinyin,
            cancel,
            retries: retry,
        };
        self.work(
            "正在批量处理…",
            cx,
            move || {
                Ok(core::batch::run_controlled(
                    &job,
                    None,
                    &plan,
                    &options,
                    pairs,
                    &control,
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
    /// 选择目录加入批处理输入（目录在运行时按 recursive 展开为 TXT）。
    pub(super) fn batch_pick_dir(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let dir = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                if let Some(dir) = dir {
                    v.batch_inputs.push(dir.path().to_owned());
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// 协作取消正在运行的批处理：当前文件处理完后不再开始新文件。
    pub(super) fn batch_cancel(&mut self, cx: &mut Context<Self>) {
        self.batch_cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.report("已请求取消批处理（当前文件完成后停止）", cx);
    }
    /// 文件拖入窗口打开：仅接受 .txt / .ngproj，其余提示不支持。
    pub(super) fn drop_open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let ok = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("ngproj"));
        if !ok {
            self.report("拖入文件须为 .txt 或 .ngproj", cx);
            return;
        }
        self.open(path, cx);
    }
    /// 在平台文件管理器中打开输出目录（macOS Finder / Windows 资源管理器）。
    pub(super) fn open_output_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        let cmd = "open";
        #[cfg(target_os = "windows")]
        let cmd = "explorer";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let cmd = "xdg-open";
        match std::process::Command::new(cmd).arg(&dir).spawn() {
            Ok(_) => self.report(format!("已打开输出目录：{}", dir.display()), cx),
            Err(e) => self.report(format!("打开目录失败：{e}"), cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_txt_encoding_is_strict_and_preserves_source_metadata() {
        let path = Path::new("示例.txt");
        let src = "第1章 開始\n中文";
        for encoding in [
            Encoding::Utf8,
            Encoding::Gb18030,
            Encoding::Big5,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let meta = EncodingMeta {
                encoding,
                has_bom: false,
            };
            let bytes = text::encode(src, meta).unwrap();
            let project = parse_txt(path, &bytes, Some(encoding)).unwrap();
            assert_eq!(project.book.to_text(), src);
            assert_eq!(project.encoding_meta().unwrap(), meta);
        }
        let bytes = b"\xEF\xBB\xBFtxt";
        assert!(parse_txt(path, bytes, Some(Encoding::Big5)).is_err());
        assert_eq!(parse_txt(path, bytes, None).unwrap().book.to_text(), "txt");
    }
}
