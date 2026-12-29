//! 文件操作及恢复会话。只在创建文档时解析 TXT；项目往返与成书直接消费确认过的书籍。
use super::*;
use novel_genius_core::text::{Encoding, EncodingMeta, Newline};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// 删除第 i 条后修正原位编辑下标：被删条目取消编辑（返回 true），其后条目下标前移。
fn shift_edit_index(edit: &mut Option<usize>, removed: usize) -> bool {
    match *edit {
        Some(e) if e == removed => {
            *edit = None;
            true
        }
        Some(e) if e > removed => {
            *edit = Some(e - 1);
            false
        }
        _ => false,
    }
}

/// 长期白名单文件：用户主目录下 .novel-genius/audit-whitelist.txt（跨项目共用）。
fn global_whitelist_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(
        PathBuf::from(home)
            .join(".novel-genius")
            .join("audit-whitelist.txt"),
    )
}

/// 启动时加载长期白名单；文件不存在或不可读时静默返回空表。
pub(super) fn load_global_whitelist() -> Vec<String> {
    let Some(p) = global_whitelist_path() else {
        return Vec::new();
    };
    fs::read_to_string(p)
        .map(|s| {
            s.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// 保存长期白名单（每行一条命中行文本，与项目白名单同口径）。
pub(super) fn save_global_whitelist(list: &[String]) -> std::io::Result<()> {
    let p = global_whitelist_path()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "无法定位用户主目录"))?;
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(p, list.join("\n") + "\n")
}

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

/// 解码封面缩略图（缓存于视图，避免每帧重解码）。
fn decode_cover_thumb(cover: &Cover) -> Option<std::sync::Arc<gpui::RenderImage>> {
    match cover {
        Cover::Image { bytes, mime } => {
            let format = match mime.as_str() {
                "image/png" => gpui::ImageFormat::Png,
                "image/gif" => gpui::ImageFormat::Gif,
                "image/svg+xml" => gpui::ImageFormat::Svg,
                _ => gpui::ImageFormat::Jpeg,
            };
            gpui::Image::from_bytes(format, bytes.clone())
                .to_image_data(gpui::SvgRenderer::new(std::sync::Arc::new(())))
                .ok()
        }
        Cover::Text => None,
    }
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
        self.task = TaskState::Running {
            label: "选择文件".into(),
            progress: None,
            batch: false,
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let file = if save {
                dialog.save_file().await
            } else {
                dialog.pick_file().await
            };
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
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
                v.project.edit_timer = None;
                v.project.save_sequence += 1;
                v.edit_mode = false;
                v.preview = None;
                v.show_original = false;
                v.draft.clear();
                v.editor.update(cx, |e, cx| e.set_value(String::new(), cx));
                v.project.label = if project_file {
                    path.display().to_string()
                } else {
                    String::new()
                };
                v.export.txt_encoding = encoding_index(meta);
                v.export.txt_newline = match nl {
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
                v.rule_editor.open = false;
                v.rule_editor.search_text.clear();
                v.rule_editor.group_filter.clear();
                v.rule_editor.conflicts.clear();
                v.rule_editor
                    .search
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
                v.processing.review_terms = p.extras.review_terms.clone();
                v.sandbox_out.clear();
                // 恢复工作现场：封面/字体/主题/导出配置与词对定义。
                // 执行授权不随存档恢复：词对/拼音与规则一样默认停用。
                v.export.cover = match &p.extras.cover {
                    Some(c) => Cover::Image {
                        bytes: c.bytes.clone(),
                        mime: c.mime.clone(),
                    },
                    None => Cover::Text,
                };
                v.export.cover_thumb = decode_cover_thumb(&v.export.cover);
                v.export.cover_label = match &v.export.cover {
                    Cover::Image { .. } => "图片封面（项目存档）".into(),
                    Cover::Text => "文字封面".into(),
                };
                v.export.font_path = p.extras.font_path.clone();
                v.export.font_bytes = p
                    .extras
                    .font_path
                    .as_ref()
                    .and_then(|path| fs::read(path).ok());
                // 内嵌开关以存档为准；旧存档无此字段时退回「有字体即内嵌」。
                v.export.embed_font = p.extras.embed_font.unwrap_or(v.export.font_bytes.is_some());
                v.export.font_label = match (&v.export.font_bytes, &v.export.font_path) {
                    (Some(_), Some(path)) => Path::new(path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    (None, Some(path)) => format!("字体缺失：{path}"),
                    _ => "未选择字体".into(),
                };
                v.export.theme = match p.extras.theme.as_deref() {
                    Some("webnovel") => Theme::Webnovel,
                    Some("classic") => Theme::Classic,
                    Some("custom") => Theme::Custom,
                    _ => Theme::Simple,
                };
                // 恢复自定义样式参数（报告 §8）。
                if let Some(cs) = &p.extras.custom_style {
                    v.export.custom_size.update(cx, |f, cx| {
                        f.set_value(cs.font_size_percent.to_string(), cx)
                    });
                    v.export.custom_line.update(cx, |f, cx| {
                        f.set_value(cs.line_height_percent.to_string(), cx)
                    });
                    v.export
                        .custom_margin
                        .update(cx, |f, cx| f.set_value(cs.margin_top_px.to_string(), cx));
                    v.export
                        .custom_indent
                        .update(cx, |f, cx| f.set_value(cs.indent_em.to_string(), cx));
                    v.export.custom_spacing.update(cx, |f, cx| {
                        f.set_value(cs.paragraph_spacing_em.to_string(), cx)
                    });
                    v.export.custom_font.update(cx, |f, cx| {
                        f.set_value(cs.font_family.clone().unwrap_or_default(), cx)
                    });
                }
                v.export.epub_version = if p.extras.epub_version == Some(3) {
                    EpubVersion::V3
                } else {
                    EpubVersion::V2
                };
                v.export.format = match p.extras.kindle_format.as_deref() {
                    Some("mobi") => Format::Mobi,
                    Some("azw3") => Format::Azw3,
                    Some("all") => Format::All,
                    _ => Format::Epub,
                };
                v.processing.review_pairs = p.extras.review_pairs.clone();
                v.processing.pairs_enabled = false;
                v.processing.pinyin_pairs = p.extras.pinyin_pairs.clone();
                v.processing.pinyin_enabled = false;
                v.audit_plan_before = None;
                v.export.sample_chapter = None;
                v.audit.clear_results();
                v.audit_focus = None;
                v.processing.term_hits.clear();
                v.processing.term_hit_page = 0;
                v.processing.term_edit = None;
                v.processing.pair_edit = None;
                v.processing.pinyin_edit = None;
                v.audit.whitelist = p.extras.audit_whitelist.clone();
                v.last_result = None;
                // 恢复最近整理戳：绑定到加载后文档的初始修订（Document::new 从 0 起），
                // 配置指纹一致时重复执行防护跨会话生效（NG-009）。
                v.last_organize =
                    p.extras
                        .last_organize
                        .as_ref()
                        .map(|s| workflow::OrganizeRecord {
                            revision: 0,
                            fingerprint: s.fingerprint.clone(),
                            at: s.at,
                            detail: s.detail.clone(),
                        });
                v.rerun_prompt = None;
                v.export.check = None;
                v.pending_organize_export = None;
                v.chapter_additional
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
                v.collapsed.clear();
                // 恢复章节折叠状态（按稳定 ID，报告 2.5）。
                if let Some(arr) = p
                    .view_state
                    .as_ref()
                    .and_then(|s| s.get("collapsed"))
                    .and_then(|c| c.as_array())
                {
                    v.collapsed = arr.iter().filter_map(|n| n.as_u64()).collect();
                }
                // 恢复上次工作位置（视图状态）；越界时钳制到末章。
                v.selected = p
                    .view_state
                    .as_ref()
                    .and_then(|s| s.get("selected"))
                    .and_then(|n| n.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(0)
                    .min(p.book.chapters.len().saturating_sub(1));
                v.chapter_scroll = UniformListScrollHandle::new();
                v.chapter_filter.text.clear();
                v.chapter_filter.flagged_only = false;
                v.chapter_filter
                    .search
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
                v.invalidate_search();
                v.image_list.clear();
                v.reading_page = 0;
                v.project.history = p.extras.history.clone();
                v.reading_page = p
                    .view_state
                    .as_ref()
                    .and_then(|s| s.get("reading_page"))
                    .and_then(|n| n.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(0);
                v.project.dirty = false;
                v.project.last_saved = None;
                let file = path.display().to_string();
                project::push_recent(&file);
                v.project.recent = project::load_recent();
                v.loaded = Some(Loaded {
                    doc: Document::new(p.book),
                    source: p.source_path.map(PathBuf::from),
                    from_project: project_file,
                    meta,
                    newline: nl,
                    recovery: Recovery::new(),
                });
                v.refresh(cx);
                // 恢复阅读滚动位置（P1-04）：refresh 同章回选不再重置视图，
                // 此处写回存档偏移，首帧布局时自动钳制到内容高度。
                if let Some(y) = p
                    .view_state
                    .as_ref()
                    .and_then(|s| s.get("scroll_y"))
                    .and_then(|n| n.as_f64())
                {
                    v.content_scroll
                        .set_offset(gpui::point(gpui::px(0.), gpui::px(y as f32)));
                }
                let restored_recovery = project_file
                    && path
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("recovery-"));
                if restored_recovery {
                    v.report(
                        format!("{file} · 已恢复自动存档，请用「保存项目」另存为正式项目"),
                        cx,
                    );
                } else {
                    let font_warn = if v.export.font_path.is_some() && v.export.font_bytes.is_none()
                    {
                        " · 字体文件缺失，嵌入已停用"
                    } else {
                        ""
                    };
                    v.report(
                        format!(
                            "{file} · {} · {:?}{font_warn}",
                            project::encoding_label(meta),
                            nl
                        ),
                        cx,
                    );
                }
            },
        );
    }
    pub(super) fn current_book(&self, _cx: &App) -> Option<OwnedBook> {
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
        let mut p = Project::from_book(
            book,
            self.rules.clone(),
            self.plan.clone(),
            l.meta,
            l.newline,
            l.source.as_deref(),
        );
        // 完整工作现场：词对/拼音定义（不含执行授权）、封面、字体引用、导出配置。
        p.extras.review_pairs = self.processing.review_pairs.clone();
        p.extras.pinyin_pairs = self.processing.pinyin_pairs.clone();
        p.extras.cover = match &self.export.cover {
            Cover::Image { bytes, mime } => Some(project::ProjectCover {
                mime: mime.clone(),
                bytes: bytes.clone(),
            }),
            Cover::Text => None,
        };
        p.extras.font_path = self.export.font_path.clone();
        p.extras.audit_whitelist = self.audit.whitelist.clone();
        p.extras.theme = Some(
            match self.export.theme {
                Theme::Webnovel => "webnovel",
                Theme::Classic => "classic",
                Theme::Custom => "custom",
                _ => "simple",
            }
            .to_owned(),
        );
        p.extras.epub_version = Some(match self.export.epub_version {
            EpubVersion::V3 => 3,
            _ => 2,
        });
        p.extras.custom_style =
            (self.export.theme == Theme::Custom).then(|| self.custom_style_from_fields(cx));
        p.extras.kindle_format = Some(
            match self.export.format {
                Format::Mobi => "mobi",
                Format::Azw3 => "azw3",
                Format::All => "all",
                _ => "epub",
            }
            .to_owned(),
        );
        p.extras.history = self.project.history.clone();
        // 审阅词清单、字体内嵌开关与最近整理戳随项目持久化（P1-04 / NG-009）。
        p.extras.review_terms = self.processing.review_terms.clone();
        p.extras.embed_font = Some(self.export.embed_font);
        p.extras.last_organize = self.last_organize.as_ref().map(|r| project::OrganizeStamp {
            fingerprint: r.fingerprint.clone(),
            at: r.at,
            detail: r.detail.clone(),
        });
        p.view_state = Some(serde_json::json!({
            "selected": self.selected,
            "collapsed": self.collapsed.iter().collect::<Vec<_>>(),
            "reading_page": self.reading_page,
            "scroll_y": f32::from(self.content_scroll.offset().y),
        }));
        Some(p)
    }
    /// 关闭/换书不能依赖下一帧或异步回调。用同一会话的更高序号同步提交，
    /// 即使先前的后台任务迟到，也不能把最终快照覆盖回去。
    pub(super) fn flush_recovery(&mut self, cx: &App) -> core::Result<()> {
        let Some(l) = &self.loaded else {
            return Ok(());
        };
        let editor = self.editor.read(cx);
        let unobserved = self.edit_mode && !editor.composing() && editor.value() != self.draft;
        if !self.project.recovery_pending && !unobserved {
            return Ok(());
        }
        self.project.edit_timer = None;
        self.project.recovery_pending = true;
        self.project.save_sequence += 1;
        let snapshot = self
            .snapshot(cx)
            .ok_or_else(|| core::Error::Book("无法创建恢复快照".into()))?;
        l.recovery.save(self.project.save_sequence, &snapshot)?;
        self.project.recovery_pending = false;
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
        self.project.save_sequence += 1;
        self.project.recovery_pending = true;
        let timer = cx.background_executor().timer(Duration::from_millis(800));
        self.project.edit_timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |v, cx| v.save_recovery(cx));
        }));
    }
    pub(super) fn settings_changed(&mut self, cx: &mut Context<Self>) {
        if self.loaded.is_some() {
            self.project.dirty = true;
            self.defer_save(cx);
        }
        cx.notify();
    }
    pub(super) fn save_recovery(&mut self, cx: &mut Context<Self>) {
        self.project.edit_timer = None;
        let Some(l) = &self.loaded else {
            return;
        };
        let session = l.recovery.clone();
        self.project.recovery_pending = true;
        self.project.save_sequence += 1;
        let Some(p) = self.snapshot(cx) else {
            self.report("自动保存失败：无法创建恢复快照", cx);
            return;
        };
        let seq = self.project.save_sequence;
        let job = cx
            .background_executor()
            .spawn(async move { session.save(seq, &p) });
        cx.spawn(async move |this, cx| {
            let saved = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.project.save_sequence == seq {
                    if let Err(e) = saved {
                        v.report(format!("自动保存失败：{e}"), cx);
                    } else {
                        v.project.recovery_pending = false;
                        v.project.recoveries = project::recovery_infos();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    /// Cmd/Ctrl+S：已有正式项目路径时直接覆盖保存（原子写）；
    /// 尚未保存过或当前是自动恢复存档时走「另存为」。
    pub(super) fn save_project(&mut self, cx: &mut Context<Self>) {
        let label = self.project.label.clone();
        let path = Path::new(&label);
        let is_formal = !label.is_empty()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("ngproj"))
            && !path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("recovery-"));
        if is_formal {
            self.save_project_to(PathBuf::from(label), cx);
        } else {
            self.save_project_as(cx);
        }
    }
    /// Cmd/Ctrl+Shift+S：始终弹出另存为。
    pub(super) fn save_project_as(&mut self, cx: &mut Context<Self>) {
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
                v.save_project_to(path, cx);
            },
        );
    }
    fn save_project_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(p) = self.snapshot(cx) else {
            return;
        };
        self.work(
            "保存中…",
            cx,
            move || {
                p.save(&path)?;
                Ok(path)
            },
            |v, path, cx| {
                v.project.label = path.display().to_string();
                v.project.dirty = false;
                v.project.last_saved = Some(SystemTime::now());
                v.report(format!("已保存 {}", path.display()), cx);
            },
        );
    }
    /// 请求删除恢复存档：首次点击标记确认，再次点击才真正删除。
    /// 只接受恢复文件名，绝不删除正式项目。
    pub(super) fn request_delete_recovery(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.project.delete_confirm.as_ref() == Some(&path) {
            self.project.delete_confirm = None;
            let name_ok = path.file_name().is_some_and(|n| {
                let n = n.to_string_lossy();
                n == "recovery.ngproj" || (n.starts_with("recovery-") && n.ends_with(".ngproj"))
            });
            if name_ok {
                match fs::remove_file(&path) {
                    Ok(()) => {
                        self.project.recoveries = project::recovery_infos();
                        self.report(format!("已删除恢复存档 {}", path.display()), cx);
                    }
                    Err(e) => self.report(format!("删除失败：{e}"), cx),
                }
            }
        } else {
            self.project.delete_confirm = Some(path);
            self.report("再次点击「确认删除」才会删除（可能含未保存书稿）", cx);
        }
        cx.notify();
    }
    /// 保留最近 N 份恢复存档（份数可配置），清理更旧的；同样需要二次确认。
    pub(super) fn request_recovery_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.project.cleanup_confirm {
            self.project.cleanup_confirm = false;
            let keep = self.project.keep;
            let old: Vec<PathBuf> = self
                .project
                .recoveries
                .iter()
                .skip(keep)
                .map(|i| i.path.clone())
                .collect();
            let mut n = 0;
            for p in old {
                if fs::remove_file(&p).is_ok() {
                    n += 1;
                }
            }
            self.project.recoveries = project::recovery_infos();
            self.report(format!("已清理 {n} 份旧恢复存档（保留最近 {keep} 份）"), cx);
        } else {
            self.project.cleanup_confirm = true;
            self.report(
                format!(
                    "再次点击确认：保留最近 {} 份恢复存档，删除其余",
                    self.project.keep
                ),
                cx,
            );
        }
        cx.notify();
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
                let snapshot = l.doc.snapshot();
                let meta = output_encoding(v.export.txt_encoding);
                let nl = match v.export.txt_newline {
                    0 => Newline::Lf,
                    2 => Newline::Cr,
                    _ => Newline::CrLf,
                };
                v.work(
                    "导出 TXT…",
                    cx,
                    move || {
                        let content = text::restore_newline(&snapshot.to_text(), nl);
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
                        v.export.cover_thumb = decode_cover_thumb(&cover);
                        v.export.cover = cover;
                        v.export.cover_label = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        v.settings_changed(cx);
                        v.report("已载入图片封面", cx);
                    },
                );
            },
        );
    }
    pub(super) fn output_dir(&self) -> Option<PathBuf> {
        let l = self.loaded.as_ref()?;
        let base = self.export.base.as_deref().or_else(|| {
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
        self.task = TaskState::Running {
            label: "选择输出位置".into(),
            progress: None,
            batch: false,
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let out = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
                if let Some(f) = out {
                    v.export.base = Some(f.path().to_owned());
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// 插图基准目录：与核心 [`Project::resource_base`] 同一语义——优先存档记录的
    /// 源 TXT 目录（仍存在时），否则退回项目文件所在目录；不因另存项目而漂移。
    pub(super) fn image_base(&self) -> Option<PathBuf> {
        let l = self.loaded.as_ref()?;
        if let Some(source) = l.source.as_deref() {
            // 相对源路径先按项目目录解析，避免进程工作目录漂移误判资源基准（NG-005）。
            let resolved = if source.is_relative() && !self.project.label.is_empty() {
                Path::new(&self.project.label)
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|dir| dir.join(source))
                    .unwrap_or_else(|| source.to_path_buf())
            } else {
                source.to_path_buf()
            };
            if let Some(dir) = resolved
                .parent()
                .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
            {
                return Some(dir.to_path_buf());
            }
        }
        if l.from_project && !self.project.label.is_empty() {
            return Some(
                Path::new(&self.project.label)
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from(".")),
            );
        }
        None
    }
    pub(super) fn export_options(&self, cx: &App) -> ExportOptions {
        let mut style = match self.export.theme {
            Theme::Webnovel => StyleOptions::webnovel(),
            Theme::Classic => StyleOptions::classic(),
            Theme::Custom => self.custom_style_from_fields(cx),
            _ => StyleOptions::simple(),
        };
        style.theme = self.export.theme;
        ExportOptions {
            version: self.export.epub_version,
            cover: self.export.cover.clone(),
            style,
            include_ncx: true,
            // 原始字体字节；导出时按全书用字自动子集化（单本/批处理逐文件裁剪）。
            embed_font: if self.export.embed_font {
                self.export.font_bytes.clone()
            } else {
                None
            },
            // 插图相对路径以资源基准目录解析（源 TXT 目录优先，项目目录兜底）。
            image_base: self.image_base(),
        }
    }
    /// 从自定义样式输入框解析 StyleOptions（Theme::Custom，报告 §8）。
    /// 非法数值回退默认，避免导出失败。
    pub(super) fn custom_style_from_fields(&self, cx: &App) -> StyleOptions {
        let d = StyleOptions::default();
        let num = |f: &Entity<Field>, default: u32| -> u32 {
            f.read(cx).value().trim().parse().unwrap_or(default)
        };
        let fnum = |f: &Entity<Field>, default: f32| -> f32 {
            f.read(cx).value().trim().parse().unwrap_or(default)
        };
        let font = self.export.custom_font.read(cx).value().trim().to_owned();
        StyleOptions {
            font_size_percent: num(&self.export.custom_size, d.font_size_percent).clamp(50, 400),
            line_height_percent: num(&self.export.custom_line, d.line_height_percent)
                .clamp(100, 400),
            margin_top_px: num(&self.export.custom_margin, d.margin_top_px).min(200),
            indent_em: fnum(&self.export.custom_indent, d.indent_em).clamp(0.0, 8.0),
            paragraph_spacing_em: fnum(&self.export.custom_spacing, d.paragraph_spacing_em)
                .clamp(0.0, 4.0),
            font_family: (!font.is_empty()).then_some(font),
            theme: Theme::Custom,
        }
    }
    pub(super) fn pick_converter(&mut self, cx: &mut Context<Self>) {
        self.choose(rfd::AsyncFileDialog::new(), false, cx, |v, path, cx| {
            v.export
                .converter_field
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
                        v.export.font_label = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        v.export.font_path = Some(path.display().to_string());
                        v.export.font_bytes = Some(bytes);
                        v.export.embed_font = true;
                        v.settings_changed(cx);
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
                v.processing.pairs_enabled = false;
                v.processing.pair_edit = None;
                v.processing.review_pairs = core::review::parse_pairs(s);
                Ok(format!(
                    "导入 {} 对错字/敏感词替换",
                    v.processing.review_pairs.len()
                ))
            },
            cx,
        );
    }
    /// 导入用户确认的拼音→汉字词表（无内置词典）；默认停用，须预览确认。
    pub(super) fn import_pinyin(&mut self, cx: &mut Context<Self>) {
        self.import(
            "txt",
            |v, s| {
                v.processing.pinyin_enabled = false;
                v.processing.pinyin_edit = None;
                v.processing.pinyin_pairs = core::review::parse_pairs(s);
                Ok(format!(
                    "导入 {} 对拼音还原词（仅用户确认）",
                    v.processing.pinyin_pairs.len()
                ))
            },
            cx,
        );
    }
    /// 手工新增/原位编辑单个审阅词（报告 §4.4 / §6.2 词典维护）。
    pub(super) fn add_review_term(&mut self, cx: &mut Context<Self>) {
        let t = self
            .processing
            .term_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if t.is_empty() {
            self.report("请输入要新增的审阅词", cx);
            return;
        }
        let edit = self.processing.term_edit;
        if self
            .processing
            .review_terms
            .iter()
            .enumerate()
            .any(|(j, x)| x == &t && Some(j) != edit)
        {
            self.report("词典中已有该审阅词", cx);
            return;
        }
        match edit {
            Some(i) if i < self.processing.review_terms.len() => {
                self.processing.review_terms[i] = t.clone();
            }
            _ => self.processing.review_terms.push(t.clone()),
        }
        self.processing.review_count = None;
        self.processing.term_hits.clear();
        self.processing.term_hit_page = 0;
        self.processing.term_edit = None;
        self.settings_changed(cx);
        self.processing
            .term_input
            .update(cx, |f, cx| f.set_value(String::new(), cx));
        self.report(
            if edit.is_some() {
                format!("已更新审阅词「{t}」")
            } else {
                format!("已添加审阅词「{t}」")
            },
            cx,
        );
    }
    pub(super) fn delete_review_term(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.processing.review_terms.len() {
            self.processing.review_terms.remove(i);
            self.processing.review_count = None;
            self.processing.term_hits.clear();
            self.processing.term_hit_page = 0;
            self.processing.term_page = self
                .processing
                .term_page
                .min(self.processing.review_terms.len().saturating_sub(1) / 8);
            if shift_edit_index(&mut self.processing.term_edit, i) {
                self.processing
                    .term_input
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
            }
            self.settings_changed(cx);
        }
    }
    /// 进入原位编辑：把第 i 条载入输入框，保存时覆盖（报告 §6.2）。
    pub(super) fn edit_review_term(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(t) = self.processing.review_terms.get(i).cloned() else {
            return;
        };
        self.processing.term_edit = Some(i);
        self.processing
            .term_input
            .update(cx, |f, cx| f.set_value(t, cx));
        cx.notify();
    }
    /// 手工新增/原位编辑替换对（错=正），解析同导入格式。
    pub(super) fn add_review_pair(&mut self, cx: &mut Context<Self>) {
        let s = self.processing.pair_input.read(cx).value().to_owned();
        let pairs = core::review::parse_pairs(&s);
        if pairs.is_empty() {
            self.report("请按「错=正」格式输入替换对", cx);
            return;
        }
        let edit = self.processing.pair_edit;
        if let Some(i) = edit {
            // 原位编辑只接受一对，且不得与其他条目重键。
            if pairs.len() != 1 {
                self.report("编辑时请输入一对「错=正」", cx);
                return;
            }
            let (a, b) = pairs.into_iter().next().expect("已检查 len==1");
            if self
                .processing
                .review_pairs
                .iter()
                .enumerate()
                .any(|(j, (x, _))| *x == a && j != i)
            {
                self.report("已有同错词的替换对", cx);
                return;
            }
            if i < self.processing.review_pairs.len() {
                self.processing.review_pairs[i] = (a, b);
            }
            self.processing.pair_edit = None;
            self.processing.pairs_enabled = false;
            self.processing
                .pair_input
                .update(cx, |f, cx| f.set_value(String::new(), cx));
            self.settings_changed(cx);
            self.report("已更新替换对（授权已重置，须重新启用）", cx);
            return;
        }
        let mut n = 0;
        for (a, b) in pairs {
            if !self.processing.review_pairs.iter().any(|(x, _)| *x == a) {
                self.processing.review_pairs.push((a, b));
                n += 1;
            }
        }
        // P0-04：词表内容变化即收回整表授权。
        if n > 0 {
            self.processing.pairs_enabled = false;
        }
        self.processing
            .pair_input
            .update(cx, |f, cx| f.set_value(String::new(), cx));
        self.settings_changed(cx);
        self.report(format!("已添加 {n} 对替换（授权已重置，须重新启用）"), cx);
    }
    pub(super) fn delete_review_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.processing.review_pairs.len() {
            self.processing.review_pairs.remove(i);
            self.processing.pairs_enabled = false;
            self.processing.pair_page = self
                .processing
                .pair_page
                .min(self.processing.review_pairs.len().saturating_sub(1) / 8);
            if shift_edit_index(&mut self.processing.pair_edit, i) {
                self.processing
                    .pair_input
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
            }
            self.settings_changed(cx);
        }
    }
    /// 进入原位编辑：把第 i 对载入输入框（制表符分隔，导入格式兼容）。
    pub(super) fn edit_review_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((a, b)) = self.processing.review_pairs.get(i).cloned() else {
            return;
        };
        self.processing.pair_edit = Some(i);
        self.processing
            .pair_input
            .update(cx, |f, cx| f.set_value(format!("{a}\t{b}"), cx));
        cx.notify();
    }
    /// 手工新增/原位编辑拼音词（拼音=汉字）。
    pub(super) fn add_pinyin_pair(&mut self, cx: &mut Context<Self>) {
        let s = self.processing.pinyin_input.read(cx).value().to_owned();
        let pairs = core::review::parse_pairs(&s);
        if pairs.is_empty() {
            self.report("请按「dēng=灯」格式输入拼音词", cx);
            return;
        }
        let edit = self.processing.pinyin_edit;
        if let Some(i) = edit {
            if pairs.len() != 1 {
                self.report("编辑时请输入一对「拼音=汉字」", cx);
                return;
            }
            let (a, b) = pairs.into_iter().next().expect("已检查 len==1");
            if self
                .processing
                .pinyin_pairs
                .iter()
                .enumerate()
                .any(|(j, (x, _))| *x == a && j != i)
            {
                self.report("已有同拼音的词条", cx);
                return;
            }
            if i < self.processing.pinyin_pairs.len() {
                self.processing.pinyin_pairs[i] = (a, b);
            }
            self.processing.pinyin_edit = None;
            self.processing.pinyin_enabled = false;
            self.processing
                .pinyin_input
                .update(cx, |f, cx| f.set_value(String::new(), cx));
            self.settings_changed(cx);
            self.report("已更新拼音词（授权已重置，须重新启用）", cx);
            return;
        }
        let mut n = 0;
        for (a, b) in pairs {
            if !self.processing.pinyin_pairs.iter().any(|(x, _)| *x == a) {
                self.processing.pinyin_pairs.push((a, b));
                n += 1;
            }
        }
        // P0-04：词表内容变化即收回整表授权。
        if n > 0 {
            self.processing.pinyin_enabled = false;
        }
        self.processing
            .pinyin_input
            .update(cx, |f, cx| f.set_value(String::new(), cx));
        self.settings_changed(cx);
        self.report(format!("已添加 {n} 对拼音词（授权已重置，须重新启用）"), cx);
    }
    pub(super) fn delete_pinyin_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.processing.pinyin_pairs.len() {
            self.processing.pinyin_pairs.remove(i);
            self.processing.pinyin_enabled = false;
            self.processing.pinyin_page = self
                .processing
                .pinyin_page
                .min(self.processing.pinyin_pairs.len().saturating_sub(1) / 8);
            if shift_edit_index(&mut self.processing.pinyin_edit, i) {
                self.processing
                    .pinyin_input
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
            }
            self.settings_changed(cx);
        }
    }
    /// 进入原位编辑：把第 i 对拼音词载入输入框。
    pub(super) fn edit_pinyin_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((a, b)) = self.processing.pinyin_pairs.get(i).cloned() else {
            return;
        };
        self.processing.pinyin_edit = Some(i);
        self.processing
            .pinyin_input
            .update(cx, |f, cx| f.set_value(format!("{a}\t{b}"), cx));
        cx.notify();
    }
    /// 取消全部词典原位编辑并清空输入框。
    pub(super) fn cancel_dict_edit(&mut self, cx: &mut Context<Self>) {
        self.processing.term_edit = None;
        self.processing.pair_edit = None;
        self.processing.pinyin_edit = None;
        for f in [
            &self.processing.term_input,
            &self.processing.pair_input,
            &self.processing.pinyin_input,
        ] {
            f.update(cx, |f, cx| f.set_value(String::new(), cx));
        }
        cx.notify();
    }
    /// 导出审阅词典（每行一词，可直接再导入；报告 §6.2 词典可迁移）。
    pub(super) fn export_review_terms(&mut self, cx: &mut Context<Self>) {
        let terms = self.processing.review_terms.clone();
        if terms.is_empty() {
            self.report("审阅词典为空，无可导出内容", cx);
            return;
        }
        let n = terms.len();
        let content = terms.join("\n") + "\n";
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .set_file_name("review-terms.txt"),
            true,
            cx,
            move |v, path, cx| match fs::write(&path, &content) {
                Ok(()) => v.report(format!("已导出 {n} 条审阅词"), cx),
                Err(e) => v.report(format!("导出失败：{e}"), cx),
            },
        );
    }
    /// 导出替换对（制表符分隔，parse_pairs 可直接读回）。
    pub(super) fn export_review_pairs(&mut self, cx: &mut Context<Self>) {
        let pairs = self.processing.review_pairs.clone();
        if pairs.is_empty() {
            self.report("替换对为空，无可导出内容", cx);
            return;
        }
        let n = pairs.len();
        let content = pairs
            .iter()
            .map(|(a, b)| format!("{a}\t{b}"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .set_file_name("review-pairs.txt"),
            true,
            cx,
            move |v, path, cx| match fs::write(&path, &content) {
                Ok(()) => v.report(format!("已导出 {n} 对替换"), cx),
                Err(e) => v.report(format!("导出失败：{e}"), cx),
            },
        );
    }
    /// 导出拼音词表（制表符分隔，parse_pairs 可直接读回）。
    pub(super) fn export_pinyin_pairs(&mut self, cx: &mut Context<Self>) {
        let pairs = self.processing.pinyin_pairs.clone();
        if pairs.is_empty() {
            self.report("拼音词表为空，无可导出内容", cx);
            return;
        }
        let n = pairs.len();
        let content = pairs
            .iter()
            .map(|(a, b)| format!("{a}\t{b}"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .set_file_name("pinyin-pairs.txt"),
            true,
            cx,
            move |v, path, cx| match fs::write(&path, &content) {
                Ok(()) => v.report(format!("已导出 {n} 对拼音词"), cx),
                Err(e) => v.report(format!("导出失败：{e}"), cx),
            },
        );
    }
    pub(super) fn export(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(dir) = self.output_dir() else {
            self.report("请先选择输出目录", cx);
            return;
        };
        self.pending_organize_export = None;
        self.preflight_export(dir, cx);
    }
    /// 只发布当前已确认书稿到指定目录，不重复执行任何整理（导出页与
    /// 「仅导出当前书稿」共用）。
    pub(super) fn export_to(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(l) = &self.loaded else {
            return;
        };
        if l.doc.book().title.is_empty() {
            self.report("请填写书名", cx);
            return;
        }
        let snapshot = l.doc.snapshot();
        let opts = self.export_options(cx);
        let formats = self.export.format.kinds();
        let converter = self.converter_path(cx);
        self.work(
            "正在制作电子书…",
            cx,
            move || {
                // 只发布已确认的书籍，不再次运行当前方案或已授权的规则。
                core::service::export_confirmed(
                    &snapshot,
                    &dir,
                    formats,
                    converter.as_deref(),
                    &opts,
                )?;
                // 独立回读检查（报告 §6.4）：发布内部已校验，这里再对成品
                // 逐项回读并把结果明确报给界面，失败即任务失败。
                let epub = dir.join("book.epub");
                core::verify::epub(&epub, &snapshot, &opts)?;
                Ok(dir)
            },
            |v, dir, cx| {
                v.export.last_epub = Some(dir.join("book.epub"));
                v.report(
                    format!(
                        "完成：{}（EPUB 回读检查通过：元数据、目录、章节与段落）",
                        dir.display()
                    ),
                    cx,
                );
            },
        );
    }
    /// 用系统默认阅读器打开 EPUB（报告 §6.4：导出后直接阅读成品）。
    pub(super) fn open_epub(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        let mut cmd = std::process::Command::new("open");
        #[cfg(target_os = "windows")]
        let mut cmd = {
            let mut c = std::process::Command::new("cmd");
            c.args(["/C", "start", ""]);
            c
        };
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(&path);
        match cmd.spawn() {
            Ok(_) => self.report(format!("已用系统阅读器打开：{}", path.display()), cx),
            Err(e) => self.report(format!("打开阅读器失败：{e}"), cx),
        }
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
                v.processing.review_terms = core::legacy_import::parse_review_list(s);
                v.processing.review_count = None;
                v.processing.term_hits.clear();
                v.processing.term_hit_page = 0;
                v.processing.term_edit = None;
                Ok(format!("导入 {} 个审阅词", v.processing.review_terms.len()))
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
        self.task = TaskState::Running {
            label: "选择输入文件".into(),
            progress: None,
            batch: false,
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let files = rfd::AsyncFileDialog::new()
                .add_filter("TXT", &["txt"])
                .pick_files()
                .await;
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
                if let Some(files) = files {
                    v.batch.inputs = files.into_iter().map(|f| f.path().to_owned()).collect();
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn batch_pick_out(&mut self, cx: &mut Context<Self>) {
        self.task = TaskState::Running {
            label: "选择输出目录".into(),
            progress: None,
            batch: false,
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let out = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
                if let Some(f) = out {
                    v.batch.out = Some(f.path().to_owned());
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// 移除一项批处理输入（Phase 2：输入清单可见可管理）。
    pub(super) fn batch_remove_input(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.batch.inputs.len() {
            self.batch.inputs.remove(i);
            cx.notify();
        }
    }
    pub(super) fn batch_run(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        self.batch.confirm_run = false;
        let Some(out_dir) = self.batch.out.clone() else {
            return;
        };
        // 排除本次输出目录及其子目录，防止递归扫描把上一轮产物当作新输入。
        let inputs = match core::batch::collect_inputs_with_output(
            &self.batch.inputs,
            self.batch.recursive,
            &out_dir,
        ) {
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
        let total = inputs.len();
        // 会话持久化所需（报告 §10）：展开后的输入/输出/递归。
        let session_inputs = inputs.clone();
        let session_out = out_dir.clone();
        let session_recursive = self.batch.recursive;
        // 续跑优先用会话保存的执行配置；新跑则快照当前界面配置（P1-05）。
        let resume_books = std::mem::take(&mut self.batch.resume_books);
        let config = match self.batch.resume_config.take() {
            Some(cfg) => cfg,
            None => {
                let mut options = self.export_options(cx);
                // 字体字节不随会话落盘：只留「启用内嵌」标记，续跑按 font_path 重载。
                if options.embed_font.is_some() {
                    options.embed_font = Some(Vec::new());
                }
                core::batch::BatchConfig {
                    plan: self.plan.clone(),
                    rules: self.rules.clone(),
                    pairs: self.authorized_pairs(),
                    pinyin: self.authorized_pinyin(),
                    formats: self.export.format.kinds().to_vec(),
                    export_epub: true,
                    retries: self
                        .batch
                        .retry_field
                        .read(cx)
                        .value()
                        .trim()
                        .parse::<usize>()
                        .unwrap_or(0),
                    options,
                    converter: self.converter_path(cx),
                    font_path: self.export.font_path.as_ref().map(PathBuf::from),
                }
            }
        };
        let plan = config.plan.clone();
        let pairs = config.pairs.clone();
        let pinyin = config.pinyin.clone();
        let retry = config.retries;
        let mut options = config.options.clone();
        if options
            .embed_font
            .as_ref()
            .is_some_and(|bytes| bytes.is_empty())
        {
            options.embed_font = config.font_path.as_ref().and_then(|p| fs::read(p).ok());
        }
        // 与单本导出一致：使用用户指定的 Calibre 路径（留空自动探测）。
        let converter = config.converter.clone().or_else(|| self.converter_path(cx));
        let job = core::batch::BatchJob {
            inputs,
            rules: config.rules.clone(),
            out_dir,
            formats: config.formats.clone(),
            export_epub: true,
        };
        // 启动即落盘一次会话：中途被杀进程也能按配置与进度续跑。
        let _ = core::batch::save_session(&core::batch::BatchSession {
            inputs: session_inputs.clone(),
            out_dir: session_out.clone(),
            recursive: session_recursive,
            reports: Vec::new(),
            config: Some(config.clone()),
            books: resume_books.clone(),
            finished: false,
        });
        // 逐书持久化钩子：每本书状态变化即把进度写盘，而不是整批结束才写。
        let books_slot = self.batch.books_slot.clone();
        let persist = {
            let inputs = session_inputs.clone();
            let out = session_out.clone();
            let config = config.clone();
            std::sync::Arc::new(move |books: &[core::batch::BookProgress]| {
                *books_slot.lock().unwrap() = books.to_vec();
                let reports = books
                    .iter()
                    .filter_map(|b| {
                        let ok = match b.stage {
                            core::batch::BookStage::Done => true,
                            core::batch::BookStage::Failed | core::batch::BookStage::Cancelled => {
                                false
                            }
                            _ => return None,
                        };
                        Some(core::batch::BatchReport {
                            file: b.file.clone(),
                            ok,
                            message: b.message.clone(),
                            chapters: b.chapters,
                        })
                    })
                    .collect();
                let _ = core::batch::save_session(&core::batch::BatchSession {
                    inputs: inputs.clone(),
                    out_dir: out.clone(),
                    recursive: session_recursive,
                    reports,
                    config: Some(config.clone()),
                    books: books.to_vec(),
                    finished: false,
                });
            })
        };
        let hooks = core::batch::BatchHooks {
            resume: resume_books,
            persist: Some(persist),
        };
        // 每次启动重置取消标志，供「取消批处理」按钮置位。
        self.batch.cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel = self.batch.cancel.clone();
        let cancel_flag = cancel.clone();
        // 进度共享给后台回调；UI 定时刷新，运行中始终可见进度与取消入口。
        let progress_state = self.batch.progress.clone();
        *progress_state.lock().unwrap() = (0, total, String::new());
        let control = core::batch::BatchControl {
            pinyin,
            cancel,
            retries: retry,
        };
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let Ok(keep) = this.update(cx, |v, cx| {
                if v.batch_running() {
                    // 取消中保持 Cancelling 阶段，不被进度定时器覆盖（报告 §2.6）。
                    if !v.batch_cancelling() {
                        let (i, total, _) = v.batch.progress.lock().unwrap().clone();
                        v.task = TaskState::Running {
                            label: "批处理".into(),
                            progress: Some((i + 1, total)),
                            batch: true,
                        };
                    }
                    cx.notify();
                    true
                } else {
                    false
                }
            }) else {
                break;
            };
            if !keep {
                break;
            }
        })
        .detach();
        self.work(
            "正在批量处理…",
            cx,
            move || {
                Ok(core::batch::run_controlled_with_hooks(
                    &job,
                    converter.as_deref(),
                    &plan,
                    &options,
                    pairs,
                    &control,
                    &hooks,
                    move |i, total, file| {
                        *progress_state.lock().unwrap() = (i, total, file.to_owned());
                    },
                ))
            },
            move |v, reports, cx| {
                let n = reports.iter().filter(|r| r.ok).count();
                let cancelled = cancel_flag.load(std::sync::atomic::Ordering::Relaxed);
                v.report(
                    if cancelled {
                        format!("批处理已取消：成功 {n}/{}", reports.len())
                    } else {
                        format!("批处理成功 {n}/{}", reports.len())
                    },
                    cx,
                );
                v.batch.reports = reports.clone();
                let books = v.batch.books_slot.lock().unwrap().clone();
                v.batch.finished = !cancelled;
                // 持久化会话：关闭后可查看结果并按保存的配置续跑（报告 §10 / P1-05）。
                let _ = core::batch::save_session(&core::batch::BatchSession {
                    inputs: session_inputs,
                    out_dir: session_out,
                    recursive: session_recursive,
                    reports,
                    config: Some(config),
                    books,
                    finished: !cancelled,
                });
            },
        );
        // 批处理标记交由统一任务状态派生（报告 §2.6）；定时器随后刷新进度。
        self.task = TaskState::Running {
            label: "批处理".into(),
            progress: Some((1, total)),
            batch: true,
        };
    }
    /// 续跑上次批处理中失败/取消的文件（报告 §10 断点续跑）。
    pub(super) fn batch_resume(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(session) = core::batch::load_session() else {
            self.report("没有可续跑的批处理会话", cx);
            return;
        };
        // 旧会话无逐书进度：退回只重跑失败文件；新会话全量输入，Done 由核心跳过。
        let (inputs, books) = if session.books.is_empty() {
            let failed: Vec<PathBuf> = session
                .reports
                .iter()
                .filter(|r| !r.ok)
                .map(|r| PathBuf::from(&r.file))
                .collect();
            (failed, Vec::new())
        } else {
            (session.inputs.clone(), session.books.clone())
        };
        let resumable = !books.is_empty()
            && books
                .iter()
                .any(|b| !matches!(b.stage, core::batch::BookStage::Done))
            || books.is_empty() && !inputs.is_empty();
        if !resumable {
            self.report("上次批处理已全部完成，没有可续跑的文件", cx);
            return;
        }
        self.batch.inputs = inputs;
        self.batch.out = Some(session.out_dir);
        self.batch.recursive = session.recursive;
        self.batch.resume_books = books;
        self.batch.resume_config = session.config;
        if self.batch.resume_config.is_none() {
            self.report("旧会话未保存执行配置，按当前配置续跑", cx);
        }
        self.batch_run(cx);
    }
    /// 选择目录加入批处理输入（目录在运行时按 recursive 展开为 TXT）。
    pub(super) fn batch_pick_dir(&mut self, cx: &mut Context<Self>) {
        self.task = TaskState::Running {
            label: "选择目录".into(),
            progress: None,
            batch: false,
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let dir = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
                if let Some(dir) = dir {
                    v.batch.inputs.push(dir.path().to_owned());
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// 协作取消正在运行的批处理：当前文件处理完后不再开始新文件。
    pub(super) fn batch_cancel(&mut self, cx: &mut Context<Self>) {
        self.batch
            .cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.task = TaskState::Cancelling;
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
