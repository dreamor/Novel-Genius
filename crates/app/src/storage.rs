//! 文件操作及恢复会话。只在创建文档时解析 TXT；项目往返与成书直接消费确认过的书籍。
use super::*;
use novel_genius_core::text::{Encoding, EncodingMeta, Newline};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// 恢复快照：共享书稿 + 随行配置 + 可选编辑草稿覆盖（章下标, 正文）。
type RecoverySnapshot = (
    std::sync::Arc<OwnedBook>,
    project::RecoveryParts,
    Option<(usize, String)>,
);

/// 内嵌开关以存档为准；旧存档无此字段时退回「有字体即内嵌」（NG-012 #12）。
/// 显式 Some(false) 绝不因重载时恰好有字体字节而被翻回开启。
fn embed_font_on_load(saved: Option<bool>, has_font_bytes: bool) -> bool {
    saved.unwrap_or(has_font_bytes)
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

/// 从自定义样式输入框文本解析 StyleOptions（Theme::Custom，报告 §8）。
/// 非法/空数值回退默认并钳制到合理范围，避免导出失败。
fn parse_custom_style(
    size: &str,
    line: &str,
    margin: &str,
    indent: &str,
    spacing: &str,
    font: &str,
) -> StyleOptions {
    let d = StyleOptions::default();
    let num = |s: &str, default: u32| -> u32 { s.trim().parse().unwrap_or(default) };
    let fnum = |s: &str, default: f32| -> f32 { s.trim().parse().unwrap_or(default) };
    let font = font.trim();
    StyleOptions {
        font_size_percent: num(size, d.font_size_percent).clamp(50, 400),
        line_height_percent: num(line, d.line_height_percent).clamp(100, 400),
        margin_top_px: num(margin, d.margin_top_px).min(200),
        indent_em: fnum(indent, d.indent_em).clamp(0.0, 8.0),
        paragraph_spacing_em: fnum(spacing, d.paragraph_spacing_em).clamp(0.0, 4.0),
        font_family: (!font.is_empty()).then(|| font.to_owned()),
        theme: Theme::Custom,
    }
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
    pub(super) fn choose(
        &mut self,
        dialog: rfd::AsyncFileDialog,
        save: bool,
        cx: &mut Context<Self>,
        callback: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        if !self.idle() {
            return;
        }
        self.task = TaskState::running("选择文件", None, false);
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
                // NG-030：打开新书重置整个向导会话，最终确认不得沿用上一本书。
                v.wizard_active = false;
                v.wizard_step = 0;
                v.wizard_plan_chosen = false;
                v.wizard_skip = false;
                v.wizard_confirmed = false;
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
                v.processing.term_page = 0;
                v.processing.pair_page = 0;
                v.processing.pinyin_page = 0;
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
                v.export.resource_base = p.extras.resource_base.as_ref().map(PathBuf::from);
                // 相对字体路径按项目文件目录解析（可移植项目素材随存档迁移）。
                v.export.font_bytes = p.extras.font_path.as_ref().and_then(|fp| {
                    let fp = Path::new(fp);
                    let resolved = if fp.is_relative() {
                        path.parent()
                            .map(|d| d.join(fp))
                            .unwrap_or_else(|| fp.to_path_buf())
                    } else {
                        fp.to_path_buf()
                    };
                    fs::read(resolved).ok()
                });
                // 内嵌开关以存档为准；旧存档无此字段时退回「有字体即内嵌」。
                v.export.embed_font =
                    embed_font_on_load(p.extras.embed_font, v.export.font_bytes.is_some());
                v.export.font_label = match (&v.export.font_bytes, &v.export.font_path) {
                    (Some(_), Some(path)) => Path::new(path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    (None, Some(path)) => format!("字体缺失：{path}"),
                    _ => "未选择字体".into(),
                };
                // 主题/版本/格式标签统一走核心解析（GUI/CLI/batch 同一语义）。
                v.export.theme = p.extras.theme();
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
                v.export.epub_version = p.extras.version();
                // 未记录格式时桌面默认仅 EPUB（CLI 默认双格式，各自保留入口语义）。
                v.export.format = Format::from_kinds(p.extras.kindle_formats().unwrap_or(&[]));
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
                v.export_candidate = None;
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
                // 工作位置（阅读页/滚动位置）在 refresh 恢复：refresh → select 会重置它们，
                // 必须先把存档值取出，refresh 之后再应用。
                let restored_page = p
                    .view_state
                    .as_ref()
                    .and_then(|s| s.get("reading_page"))
                    .and_then(|n| n.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(0);
                let restored_scroll = p
                    .view_state
                    .as_ref()
                    .and_then(|s| s.get("scroll_y"))
                    .and_then(|n| n.as_f64())
                    .filter(|n| n.is_finite())
                    .unwrap_or(0.0) as f32;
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
                // refresh → select 会重置阅读页与滚动位置；在此恢复存档的工作位置。
                v.reading_page = restored_page;
                if restored_scroll != 0.0 {
                    v.content_scroll
                        .set_offset(gpui::point(px(0.), px(restored_scroll)));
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
    pub(super) fn snapshot(&self, cx: &App) -> Option<Project> {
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
            book = draft.into_book();
        }
        let mut p = Project::from_book(
            book,
            self.rules.clone(),
            self.plan.clone(),
            l.meta,
            l.newline,
            l.source.as_deref(),
        );
        p.extras = self.build_extras(cx);
        p.view_state = Some(self.view_state());
        Some(p)
    }
    /// 完整工作现场：词对/拼音定义（不含执行授权）、封面、字体引用、导出配置。
    /// 正式保存与自动恢复快照共用同一构造，避免两条路径漂移。
    fn build_extras(&self, cx: &App) -> project::ProjectExtras {
        let extras = project::ProjectExtras {
            review_pairs: self.processing.review_pairs.clone(),
            pinyin_pairs: self.processing.pinyin_pairs.clone(),
            cover: match &self.export.cover {
                Cover::Image { bytes, mime } => Some(project::ProjectCover {
                    mime: mime.clone(),
                    bytes: bytes.clone(),
                }),
                Cover::Text => None,
            },
            font_path: self.export.font_path.clone(),
            resource_base: self
                .export
                .resource_base
                .as_ref()
                .map(|p| p.display().to_string()),
            audit_whitelist: self.audit.whitelist.clone(),
            theme: Some(project::theme_label(self.export.theme).to_owned()),
            epub_version: Some(match self.export.epub_version {
                EpubVersion::V3 => 3,
                _ => 2,
            }),
            custom_style: (self.export.theme == Theme::Custom)
                .then(|| self.custom_style_from_fields(cx)),
            kindle_format: Some(
                project::kindle_format_label(self.export.format.kinds()).to_owned(),
            ),
            history: self.project.history.clone(),
            // 审阅词清单、字体内嵌开关与最近整理戳随项目持久化（P1-04 / NG-009）。
            review_terms: self.processing.review_terms.clone(),
            embed_font: Some(self.export.embed_font),
            // NG-025：仅当整理记录仍对应当前书稿修订才持久化为有效标记；
            // 整理后又手工修改的书稿，重开后不得误判为「已整理」。
            // NG-047：编辑草稿未提交且与正式章不同，恢复书稿叠加了草稿，
            // 整理标记相对恢复内容已失效，同样不持久化为有效。
            last_organize: self.last_organize.as_ref().and_then(|r| {
                let current = self.loaded.as_ref()?.doc.revision();
                if self.pending_draft_differs(cx) {
                    return None;
                }
                (r.revision == current).then(|| project::OrganizeStamp {
                    fingerprint: r.fingerprint.clone(),
                    at: r.at,
                    detail: r.detail.clone(),
                })
            }),
        };
        extras
    }
    fn view_state(&self) -> serde_json::Value {
        serde_json::json!({
            "selected": self.selected,
            "collapsed": self.collapsed.iter().collect::<Vec<_>>(),
            "reading_page": self.reading_page,
            "scroll_y": f32::from(self.content_scroll.offset().y),
        })
    }
    /// 恢复快照输入（报告 §7.4）：非编辑态直接共享 Document 的 Arc 快照，
    /// 零拷贝；编辑态只克隆一次书稿合并稳定草稿，后台保存不再克隆全书。
    /// §8.3：把编辑草稿覆盖到共享书稿快照上。仅在确有草稿时克隆一次，
    /// 供后台保存任务调用，避免 UI 线程克隆整本书。
    /// NG-047：编辑态草稿（稳定值）是否与正式章正文不同（忽略结构性行尾换行）。
    fn pending_draft_differs(&self, cx: &App) -> bool {
        if !self.edit_mode {
            return false;
        }
        let editor = self.editor.read(cx);
        let stable = if editor.composing() {
            self.draft.as_str()
        } else {
            editor.value()
        };
        let Some(l) = &self.loaded else {
            return false;
        };
        let Some(ch) = l.doc.book().chapters.get(self.selected) else {
            return false;
        };
        let trim = |s: &str| s.trim_end_matches(['\n', '\r']).to_owned();
        trim(&text::normalize_to_lf(stable)) != trim(&ch.body)
    }
    fn apply_draft_overlay(
        book: std::sync::Arc<OwnedBook>,
        overlay: Option<(usize, String)>,
    ) -> std::sync::Arc<OwnedBook> {
        match overlay {
            Some((idx, body)) => {
                // NG-041：复用 Document::replace_body 的统一章节边界保护——
                // 非末章草稿补结构性换行，避免与下一章标题粘连；标题无换行时
                // 首次写正文补分隔符。克隆在后台执行，不阻塞 UI 线程。
                let mut doc = Document::new((*book).clone());
                match doc.replace_body(idx, &body) {
                    Ok(_) => std::sync::Arc::new(doc.into_book()),
                    Err(_) => book,
                }
            }
            None => book,
        }
    }
    pub(super) fn recovery_parts(&self, cx: &App) -> Option<RecoverySnapshot> {
        let l = self.loaded.as_ref()?;
        // §8.3：取 O(1) 共享快照，编辑草稿作为独立覆盖数据返回，
        // 全书克隆推迟到后台保存任务，不在 UI 线程克隆整本书。
        let book = l.doc.snapshot();
        let overlay = if self.edit_mode {
            let editor = self.editor.read(cx);
            let stable = if editor.composing() {
                &self.draft
            } else {
                editor.value()
            };
            Some((self.selected, text::normalize_to_lf(stable)))
        } else {
            None
        };
        // 恢复副本写进配置目录：相对源/资源/字体路径须固定为绝对（基于当前项目
        // 目录），否则从恢复副本打开会按配置目录解析而找错插图/字体。正式「另存为」
        // 做了路径修正，恢复路径同样需要——保证恢复后仍读到原图/原字体。
        let project_dir = Path::new(&self.project.label)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);
        let absolutize = |p: &Path| -> PathBuf {
            let joined = if p.is_absolute() {
                p.to_path_buf()
            } else {
                project_dir
                    .as_ref()
                    .map(|d| d.join(p))
                    .unwrap_or_else(|| p.to_path_buf())
            };
            // 相对参数启动（如 书包/p.ngproj）时 project_dir 仍相对，拼接后还是
            // 相对路径；须真正绝对化——存在的资源 canonicalize，否则按 CWD 补全。
            fs::canonicalize(&joined).unwrap_or_else(|_| {
                if joined.is_absolute() {
                    joined
                } else {
                    std::env::current_dir()
                        .map(|c| c.join(&joined))
                        .unwrap_or(joined)
                }
            })
        };
        // image_base() 已按项目目录解析过资源基准，直接绝对化即可（不能再拼项目
        // 目录，否则相对启动下会重复拼接成 书包/书包/…）。
        let canonical = |p: &Path| -> PathBuf {
            fs::canonicalize(p).unwrap_or_else(|_| {
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    std::env::current_dir()
                        .map(|c| c.join(p))
                        .unwrap_or_else(|_| p.to_path_buf())
                }
            })
        };
        let mut extras = self.build_extras(cx);
        if let Some(base) = self.image_base() {
            extras.resource_base = Some(canonical(&base).display().to_string());
        }
        if let Some(fp) = extras.font_path.as_deref() {
            extras.font_path = Some(absolutize(Path::new(fp)).display().to_string());
        }
        let parts = project::RecoveryParts {
            source_path: l
                .source
                .as_ref()
                .map(|p| absolutize(p).display().to_string()),
            encoding: project::encoding_label(l.meta).to_owned(),
            newline: project::newline_label(l.newline).to_owned(),
            rules: self.rules.clone(),
            plan: self.plan.clone(),
            view_state: Some(self.view_state()),
            extras,
        };
        Some((book, parts, overlay))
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
        let (book, parts, overlay) = self
            .recovery_parts(cx)
            .ok_or_else(|| core::Error::Book("无法创建恢复快照".into()))?;
        let book = Self::apply_draft_overlay(book, overlay);
        l.recovery
            .save_parts(self.project.save_sequence, &book, &parts)?;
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
        let Some((book, parts, overlay)) = self.recovery_parts(cx) else {
            self.report("自动保存失败：无法创建恢复快照", cx);
            return;
        };
        let seq = self.project.save_sequence;
        let job = cx.background_executor().spawn(async move {
            // §8.3：草稿覆盖与全书克隆都在后台执行，不阻塞 UI 线程。
            let book = Self::apply_draft_overlay(book, overlay);
            session.save_parts(seq, &book, &parts)
        });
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
    pub(super) fn save_project_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(mut p) = self.snapshot(cx) else {
            return;
        };
        // NG-065/067：跨目录另存把资源基准固定为绝对路径，与 CLI 同语义——
        // 重开副本仍用原始图片，不误用新目录同名资源。
        let target_parent = path.parent().unwrap_or(Path::new("."));
        let target_canon =
            fs::canonicalize(target_parent).unwrap_or_else(|_| target_parent.to_path_buf());
        let mut pinned_base: Option<String> = None;
        if let Some(base) = self.image_base() {
            let base_canon = fs::canonicalize(&base).unwrap_or_else(|_| base.clone());
            if target_canon != base_canon {
                p.extras.resource_base = Some(base_canon.display().to_string());
                pinned_base = Some(base_canon.display().to_string());
            }
        }
        // NG-086：字体相对**项目目录**解析（非图片资源目录），二者可能不同。
        let project_dir = Path::new(&self.project.label)
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.to_path_buf());
        if let Some(fp) = p.extras.font_path.clone() {
            if Path::new(&fp).is_relative() {
                let font_base = project_dir
                    .clone()
                    .unwrap_or_else(|| target_parent.to_path_buf());
                p.extras.font_path = Some(font_base.join(&fp).display().to_string());
            }
        }
        let new_font = p.extras.font_path.clone();
        self.work(
            "保存中…",
            cx,
            move || {
                p.save(&path)?;
                Ok((path, pinned_base, new_font))
            },
            |v, (path, pinned_base, new_font), cx| {
                v.project.label = path.display().to_string();
                v.project.dirty = false;
                v.project.last_saved = Some(SystemTime::now());
                // NG-080：同步当前工作区资源状态（不止写盘快照）——资源基准、
                // 字体路径与插图清单缓存，使后续直接导出/再保存仍用正确资源。
                if let Some(base) = pinned_base {
                    v.export.resource_base = Some(PathBuf::from(base));
                }
                if let Some(fp) = new_font {
                    v.export.font_path = Some(fp);
                }
                v.image_list.clear();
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
    /// 清理候选：全局模式保留最近 N 份；按书籍模式每本书各保留最近 N 份
    /// （报告 Phase 2：多书交替编辑时旧书存档不被新书挤掉）。
    pub(super) fn cleanup_candidates(&self) -> Vec<PathBuf> {
        cleanup_paths(
            &self.project.recoveries,
            self.project.keep,
            self.project.keep_per_book,
        )
    }
    /// 保留最近 N 份恢复存档（份数可配置，可按书籍分组），清理更旧的；需二次确认。
    pub(super) fn request_recovery_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.project.cleanup_confirm {
            self.project.cleanup_confirm = false;
            let keep = self.project.keep;
            let old = self.cleanup_candidates();
            let mut n = 0;
            for p in old {
                if fs::remove_file(&p).is_ok() {
                    n += 1;
                }
            }
            self.project.recoveries = project::recovery_infos();
            let scope = if self.project.keep_per_book {
                format!("每本书各保留最近 {keep} 份")
            } else {
                format!("保留最近 {keep} 份")
            };
            self.report(format!("已清理 {n} 份旧恢复存档（{scope}）"), cx);
        } else {
            self.project.cleanup_confirm = true;
            let scope = if self.project.keep_per_book {
                format!("每本书各保留最近 {} 份", self.project.keep)
            } else {
                format!("保留最近 {} 份", self.project.keep)
            };
            self.report(format!("再次点击确认：{scope}恢复存档，删除其余"), cx);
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
        self.task = TaskState::running("选择输出位置", None, false);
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
    /// 手动重新定位插图资源目录（报告 Phase 2）：项目迁移后素材仍可解析。
    pub(super) fn pick_resource_base(&mut self, cx: &mut Context<Self>) {
        if self.loaded.is_none() || !self.idle() {
            return;
        }
        self.task = TaskState::running("选择资源目录", None, false);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let out = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
                if let Some(f) = out {
                    v.export.resource_base = Some(f.path().to_owned());
                    // 旧清单基于旧基准，立即作废，提示重新扫描。
                    v.image_list.clear();
                    v.settings_changed(cx);
                    v.report(
                        format!(
                            "资源目录已定位：{}（请重新扫描插图清单）",
                            f.path().display()
                        ),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// 取消手动定位，恢复自动语义（源 TXT 目录优先，项目目录兜底）。
    pub(super) fn reset_resource_base(&mut self, cx: &mut Context<Self>) {
        self.export.resource_base = None;
        self.image_list.clear();
        self.settings_changed(cx);
        self.report("已恢复资源目录自动定位（请重新扫描插图清单）", cx);
    }
    /// 打包可移植项目（报告 Phase 2）：项目 + 全部可嵌入插图 + 字体复制到同一目录，
    /// 绝对/越界引用改写为包内相对路径，整目录拷贝到任何机器都能打开并成书。
    pub(super) fn package_portable(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(p) = self.snapshot(cx) else {
            return;
        };
        let base = self.image_base();
        let font_bytes = self.export.font_bytes.clone();
        self.task = TaskState::running("选择打包目录", None, false);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let out = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
                let Some(f) = out else {
                    cx.notify();
                    return;
                };
                let dest = f.path().to_owned();
                v.work(
                    "打包可移植项目…",
                    cx,
                    move || write_package(p, &dest, base.as_deref(), font_bytes.as_deref()),
                    |v, summary, cx| {
                        v.record_processing("打包可移植项目", &summary);
                        v.report(summary, cx);
                    },
                );
            });
        })
        .detach();
    }
    /// 插图基准目录：与核心 [`Project::resource_base`] 同一语义——优先存档记录的
    /// 源 TXT 目录（仍存在时），否则退回项目文件所在目录；不因另存项目而漂移。
    pub(super) fn image_base(&self) -> Option<PathBuf> {
        let l = self.loaded.as_ref()?;
        // 无任何锚点（手动基准 / 源路径 / 已保存项目）时没有资源基准。
        let has_anchor = self.export.resource_base.is_some()
            || l.source.is_some()
            || (l.from_project && !self.project.label.is_empty());
        if !has_anchor {
            return None;
        }
        // 委托核心统一解析（NG-098）：相对手动基准/源路径一律按项目文件目录解析，
        // 绝不依赖进程当前目录——桌面、CLI、批处理同一项目得到同一插图基准。
        Some(core::project::resolve_resource_base(
            Path::new(&self.project.label),
            self.export.resource_base.as_deref(),
            l.source.as_deref(),
        ))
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
        parse_custom_style(
            self.export.custom_size.read(cx).value(),
            self.export.custom_line.read(cx).value(),
            self.export.custom_margin.read(cx).value(),
            self.export.custom_indent.read(cx).value(),
            self.export.custom_spacing.read(cx).value(),
            self.export.custom_font.read(cx).value(),
        )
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
    pub(super) fn export(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(dir) = self.output_dir() else {
            self.report("请先选择输出目录", cx);
            return;
        };
        self.pending_organize_export = None;
        self.export_candidate = None;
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
                let summary = format!(
                    "完成：{}（EPUB 回读检查通过：元数据、目录、章节与段落）",
                    dir.display()
                );
                // 统一制作结果展示（Phase 2）：导出也进入结果面板，
                // 与整理结果共用输出目录/打开阅读器/回读说明入口。
                let revision = v.loaded.as_ref().map_or(0, |l| l.doc.revision());
                v.last_result = Some(workflow::OrganizeResult {
                    lines: vec![summary.clone()],
                    output: Some(dir),
                    revision,
                    committed: false,
                });
                v.record_processing("导出成书", &summary);
                v.report(summary, cx);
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
    pub(super) fn import(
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
    /// 显式迁移 EasyPub config.xml（报告 §8.2）：只覆盖映射到的排版/样式项；
    /// 分章正则不自动应用（.NET 方言，须人工确认后走分章面板）。
    pub(super) fn import_easypub(&mut self, cx: &mut Context<Self>) {
        self.choose(
            rfd::AsyncFileDialog::new().add_filter("EasyPub config", &["xml"]),
            false,
            cx,
            |v, path, cx| {
                v.work(
                    "解析 EasyPub 配置…",
                    cx,
                    move || Ok(text::decode_strict(&fs::read(path)?)?.0),
                    |v, s, cx| match core::legacy_import::easypub::parse_config(&s) {
                        Ok(cfg) => {
                            let m = core::legacy_import::easypub_map::map_config(&cfg);
                            v.apply_easypub_mapping(&m, cx);
                        }
                        Err(e) => v.report(e.to_string(), cx),
                    },
                );
            },
        );
    }
    /// 应用映射结果（与文件对话框解耦，供回归测试直接调用）。
    pub(super) fn apply_easypub_mapping(
        &mut self,
        m: &core::legacy_import::easypub_map::EasyPubMapping,
        cx: &mut Context<Self>,
    ) {
        m.apply_to_plan(&mut self.plan);
        let (lh, fs) = m.style_overrides();
        if lh.is_some() || fs.is_some() {
            // 切到自定义样式：先以当前主题样式填充各自定义项，再覆盖映射值。
            let cur = self.export_options(cx).style;
            let set = |f: &Entity<Field>, val: String, cx: &mut Context<Self>| {
                f.update(cx, |f, cx| f.set_value(val, cx));
            };
            set(
                &self.export.custom_size,
                cur.font_size_percent.to_string(),
                cx,
            );
            set(
                &self.export.custom_line,
                cur.line_height_percent.to_string(),
                cx,
            );
            set(
                &self.export.custom_margin,
                cur.margin_top_px.to_string(),
                cx,
            );
            set(&self.export.custom_indent, cur.indent_em.to_string(), cx);
            set(
                &self.export.custom_spacing,
                cur.paragraph_spacing_em.to_string(),
                cx,
            );
            set(
                &self.export.custom_font,
                cur.font_family.clone().unwrap_or_default(),
                cx,
            );
            self.export.theme = Theme::Custom;
            if let Some(n) = fs {
                set(&self.export.custom_size, n.to_string(), cx);
            }
            if let Some(n) = lh {
                set(&self.export.custom_line, n.to_string(), cx);
            }
        }
        self.settings_changed(cx);
        self.report(
            format!(
                "EasyPub 迁移：应用 {} 项；分章正则 {} 条未应用（.NET 方言须人工确认），未映射 {} 项。{}",
                m.mapped_keys.len(),
                m.split_candidates.len(),
                m.unmapped.len(),
                m.warnings.join("；")
            ),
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

/// 恢复存档清理候选（纯逻辑）：入参须新→旧排序。
/// 全局模式保留最近 keep 份；按书籍模式每本书各保留最近 keep 份，
/// 无标题的存档按文件名（不含扩展名）归组。
fn cleanup_paths(
    recoveries: &[project::RecoveryInfo],
    keep: usize,
    per_book: bool,
) -> Vec<PathBuf> {
    if per_book {
        let mut groups: std::collections::BTreeMap<String, Vec<&project::RecoveryInfo>> =
            std::collections::BTreeMap::new();
        for info in recoveries {
            let title = info.title.clone().unwrap_or_else(|| {
                info.path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
            groups.entry(title).or_default().push(info);
        }
        // 全局新→旧，分组后组内仍保持新→旧。
        groups
            .values()
            .flat_map(|g| g.iter().skip(keep).map(|i| i.path.clone()))
            .collect()
    } else {
        recoveries
            .iter()
            .skip(keep)
            .map(|i| i.path.clone())
            .collect()
    }
}

/// 可移植项目打包的纯逻辑（无 UI 依赖，可单测）：
/// - 可嵌入插图按安全相对路径复制进包；绝对路径/含 `..` 的引用复制到 assets/
///   并改写正文引用为包内相对路径（长引用优先替换，避免前缀误改写）；
/// - 字体字节写入 fonts/，存档改为包内相对引用；缺失则清除引用并注明；
/// - 清除 source_path 与手动资源基准，打开时自动定位到项目所在目录（自包含）；
/// - 生成 打包清单.txt 记录复制/改写/缺失明细。
fn write_package(
    mut p: Project,
    parent: &Path,
    base: Option<&Path>,
    font_bytes: Option<&[u8]>,
) -> core::Result<String> {
    use std::path::Component;
    fs::create_dir_all(parent)?;
    // 书名净化为合法目录/文件名。
    let name: String = p
        .book
        .title
        .chars()
        .map(|c| {
            if "\\/:*?\"<>|".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim();
    let name = if name.is_empty() { "book" } else { name };

    // NG-018：先在父目录内的临时目录完整制作，成功后整体改名发布到独立新子目录，
    // 绝不覆盖用户已有项目/素材；中途失败只清理临时目录，不在父目录留下半成品。
    let staging = tempfile::tempdir_in(parent)?;
    let dest = staging.keep(); // 取得路径所有权，禁止自动删除（随后改名发布）
    let built = (|| -> core::Result<(Vec<String>, Vec<String>, String)> {
        let inv = core::epub::image_inventory(&p.book.as_book(), base);
        let mut copied = Vec::new();
        let mut missing = Vec::new();
        let mut rewrites: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        // NG-053：已复制目标 → 来源真实路径，用于等价路径复用与冲突判定。
        let mut copied_targets: std::collections::HashMap<PathBuf, PathBuf> =
            std::collections::HashMap::new();
        for (idx, (raw, ok)) in inv.iter().enumerate() {
            if !ok {
                missing.push(raw.clone());
                continue;
            }
            let rp = Path::new(raw);
            let src = if rp.is_absolute() {
                rp.to_path_buf()
            } else {
                base.map(|b| b.join(rp)).unwrap_or_else(|| rp.to_path_buf())
            };
            let safe = rp.is_relative()
                && rp
                    .components()
                    .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
            let rel: PathBuf = if safe {
                rp.components()
                    .filter(|c| matches!(c, Component::Normal(_)))
                    .collect()
            } else {
                let fname = rp
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "image".into());
                Path::new("assets").join(format!("{idx}-{fname}"))
            };
            let target = dest.join(&rel);
            let src_key = fs::canonicalize(&src).unwrap_or_else(|_| src.clone());
            if let Some(prev_src) = copied_targets.get(&target) {
                // 同一来源的等价路径（test.png 与 ./test.png）复用已复制资源；
                // 不同来源指向同一目标才是真冲突。
                if *prev_src != src_key {
                    return Err(core::Error::Book(format!(
                        "不同来源图片指向同一包内路径，冲突：{}",
                        target.display()
                    )));
                }
            } else {
                if let Some(dir) = target.parent() {
                    fs::create_dir_all(dir)?;
                }
                // 临时目录全新，目标必不存在；防御性拒绝覆盖任何已有文件。
                if target.exists() {
                    return Err(core::Error::Book(format!(
                        "打包目标已存在，拒绝覆盖：{}",
                        target.display()
                    )));
                }
                fs::copy(&src, &target)?;
                copied_targets.insert(target.clone(), src_key);
            }
            // 包内引用一律正斜杠（Markdown/EPUB 路径语法）。
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if rel_str != *raw {
                rewrites.insert(raw.clone(), rel_str.clone());
            }
            copied.push(format!("{raw} → {rel_str}"));
        }
        // NG-019：仅改写图片引用内部路径，普通正文中相同字符串逐字保留。
        for ch in &mut p.book.chapters {
            ch.body = core::epub::rewrite_image_refs(&ch.body, &rewrites);
        }
        let mut font_note = "无字体".to_owned();
        if let Some(fp) = p.extras.font_path.clone() {
            if let Some(bytes) = font_bytes {
                let fname = Path::new(&fp)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "font.ttf".into());
                let rel = format!("fonts/{fname}");
                fs::create_dir_all(dest.join("fonts"))?;
                let ftarget = dest.join(&rel);
                if ftarget.exists() {
                    return Err(core::Error::Book(format!(
                        "打包目标已存在，拒绝覆盖：{}",
                        ftarget.display()
                    )));
                }
                fs::write(&ftarget, bytes)?;
                p.extras.font_path = Some(rel.clone());
                font_note = format!("已打包 {rel}");
            } else {
                p.extras.font_path = None;
                font_note = "字体文件缺失，未打包（嵌入已停用）".into();
            }
        }
        p.source_path = None;
        p.extras.resource_base = None;
        let proj = dest.join(format!("{name}.ngproj"));
        if proj.exists() {
            return Err(core::Error::Book(format!(
                "打包目标已存在，拒绝覆盖：{}",
                proj.display()
            )));
        }
        p.save(&proj)?;
        Ok((copied, missing, font_note))
    })();
    let (copied, missing, font_note) = match built {
        Ok(v) => v,
        Err(e) => {
            let _ = fs::remove_dir_all(&dest);
            return Err(e);
        }
    };
    // 发布到独立新子目录：{书名}-可移植项目；已存在则编号递增，绝不覆盖。
    let base_name = format!("{name}-可移植项目");
    let mut final_dir = parent.join(&base_name);
    let mut n = 2;
    while final_dir.exists() {
        final_dir = parent.join(format!("{base_name}-{n}"));
        n += 1;
    }
    if let Err(e) = fs::rename(&dest, &final_dir) {
        let _ = fs::remove_dir_all(&dest);
        return Err(core::Error::Book(format!("发布打包目录失败：{e}")));
    }
    // 清单写入发布后的目录，引用最终项目路径。
    let proj = final_dir.join(format!("{name}.ngproj"));
    let mut manifest = format!(
        "Novel-Genius 可移植项目打包清单\n项目：{}\n插图（{} 项）：\n",
        proj.display(),
        copied.len()
    );
    for line in &copied {
        manifest.push_str(&format!("  {line}\n"));
    }
    manifest.push_str(&format!("字体：{font_note}\n"));
    if !missing.is_empty() {
        manifest.push_str(&format!(
            "缺失/不可嵌入插图（{} 项，正文引用保留字面）：\n",
            missing.len()
        ));
        for m in &missing {
            manifest.push_str(&format!("  {m}\n"));
        }
    }
    fs::write(final_dir.join("打包清单.txt"), manifest)?;
    let status = if missing.is_empty() {
        "已打包"
    } else {
        "已打包（部分插图缺失）"
    };
    Ok(format!(
        "{status}到 {}：插图复制 {} 项、缺失 {} 项；字体：{font_note}；详见 打包清单.txt",
        final_dir.display(),
        copied.len(),
        missing.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NG-012 #12：显式关闭的内嵌开关在重载后保持关闭（四种组合全覆盖）。
    #[test]
    fn embed_font_on_load_respects_explicit_choice() {
        assert!(!embed_font_on_load(Some(false), true));
        assert!(!embed_font_on_load(Some(false), false));
        assert!(embed_font_on_load(Some(true), false));
        assert!(embed_font_on_load(Some(true), true));
        // 旧存档无字段：有字体即内嵌，无字体不内嵌。
        assert!(embed_font_on_load(None, true));
        assert!(!embed_font_on_load(None, false));
    }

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

    fn info(path: &str, title: Option<&str>) -> project::RecoveryInfo {
        project::RecoveryInfo {
            path: PathBuf::from(path),
            title: title.map(str::to_owned),
            modified: None,
            bytes: 0,
        }
    }

    #[test]
    fn cleanup_paths_global_and_per_book_retention() {
        // 新→旧：书A 3 份、书B 2 份、无标题 1 份。
        let list = vec![
            info("/r/a1.ngproj", Some("书A")),
            info("/r/b1.ngproj", Some("书B")),
            info("/r/a2.ngproj", Some("书A")),
            info("/r/a3.ngproj", Some("书A")),
            info("/r/b2.ngproj", Some("书B")),
            info("/r/recovery-x.ngproj", None),
        ];
        // 全局保留 2 份：只留最新的 a1、b1。
        let old = cleanup_paths(&list, 2, false);
        assert_eq!(old.len(), 4);
        assert!(!old.contains(&PathBuf::from("/r/a1.ngproj")));
        assert!(!old.contains(&PathBuf::from("/r/b1.ngproj")));
        // 按书籍各保留 2 份：书A 删 a3，书B 全留，无标题按文件名归组全留。
        let old = cleanup_paths(&list, 2, true);
        assert_eq!(old, vec![PathBuf::from("/r/a3.ngproj")]);
        // 每书保留 5 份时无可清理；全局保留 6 份（全部）时无可清理。
        assert!(cleanup_paths(&list, 5, true).is_empty());
        assert!(cleanup_paths(&list, 6, false).is_empty());
    }

    #[test]
    fn write_package_is_self_contained_and_rewrites_unsafe_refs() {
        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        // 素材：安全相对路径 pic/a.png、越界 ../up.png、绝对路径 abs.png、缺失 gone.png。
        // 基准目录取 src/base，使 ../up.png 恰好解析到 src/up.png。
        let base = src.path().join("base");
        fs::create_dir_all(base.join("pic")).unwrap();
        fs::write(base.join("pic/a.png"), b"png-a").unwrap();
        fs::write(src.path().join("up.png"), b"png-up").unwrap();
        fs::write(src.path().join("abs.png"), b"png-abs").unwrap();
        let abs = src.path().join("abs.png").display().to_string();
        let text =
            format!("第1章 起\n![A](pic/a.png)\n![U](../up.png)\n![X]({abs})\n![G](gone.png)\n");
        let book = OwnedBook::from_text(&text, "书/名:*?", None, None).unwrap();
        let mut p = Project::from_book(
            book,
            Default::default(),
            Default::default(),
            EncodingMeta {
                encoding: Encoding::Utf8,
                has_bom: false,
            },
            Newline::Lf,
            Some(Path::new("/源/书.txt")),
        );
        p.extras.font_path = Some("/旧机器/font.ttf".into());
        p.extras.resource_base = Some("/旧机器/素材".into());
        let summary = write_package(p, dest.path(), Some(&base), Some(b"font-bytes")).unwrap();
        assert!(summary.contains("缺失 1 项"), "{summary}");
        // NG-018：发布到独立新子目录，不直接落在所选目录。
        let pkg = dest.path().join("书_名___-可移植项目");
        assert!(pkg.is_dir(), "{}", pkg.display());
        // 文件名净化：非法字符替换为下划线。
        let proj = pkg.join("书_名___.ngproj");
        assert!(proj.is_file(), "{}", proj.display());
        // 安全相对路径原样保留；越界/绝对引用进 assets/ 并改写正文。
        assert_eq!(fs::read(pkg.join("pic/a.png")).unwrap(), b"png-a");
        let loaded = Project::load(&proj).unwrap();
        let body = &loaded.book.chapters[0].body;
        assert!(body.contains("![A](pic/a.png)"), "{body}");
        assert!(!body.contains("../up.png"), "{body}");
        assert!(!body.contains(&abs), "{body}");
        assert!(body.contains("![G](gone.png)"), "缺失引用保留字面：{body}");
        let assets: Vec<_> = fs::read_dir(pkg.join("assets"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(assets.len(), 2, "{assets:?}");
        for a in &assets {
            assert!(body.contains(&a.file_name().unwrap().to_string_lossy().into_owned()));
        }
        // 字体进 fonts/ 并改为包内相对引用；自包含：无源路径、无手动基准。
        assert_eq!(fs::read(pkg.join("fonts/font.ttf")).unwrap(), b"font-bytes");
        assert_eq!(loaded.extras.font_path.as_deref(), Some("fonts/font.ttf"));
        assert!(loaded.source_path.is_none());
        assert!(loaded.extras.resource_base.is_none());
        // 打包后的项目以包目录为基准可解析全部插图（除缺失项）。
        let missing = core::epub::missing_images(&loaded.book.as_book(), Some(&pkg));
        assert_eq!(missing, vec!["gone.png".to_owned()]);
        let manifest = fs::read_to_string(pkg.join("打包清单.txt")).unwrap();
        assert!(manifest.contains("gone.png"));
        assert!(manifest.contains("fonts/font.ttf"));
    }

    /// NG-012 #11：同名插图在不同目录互不覆盖——安全相对路径保留目录结构分别复制；
    /// 越界引用的同名文件按出现序号前缀进 assets/，避免文件名碰撞。
    #[test]
    fn write_package_keeps_same_name_images_in_different_dirs() {
        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let base = src.path().join("base");
        fs::create_dir_all(base.join("a")).unwrap();
        fs::create_dir_all(base.join("b")).unwrap();
        fs::create_dir_all(src.path().join("x")).unwrap();
        fs::create_dir_all(src.path().join("y")).unwrap();
        fs::write(base.join("a/pic.png"), b"png-A").unwrap();
        fs::write(base.join("b/pic.png"), b"png-B").unwrap();
        fs::write(src.path().join("x/pic.png"), b"png-X").unwrap();
        fs::write(src.path().join("y/pic.png"), b"png-Y").unwrap();
        let text =
            "第1章 起\n![A](a/pic.png)\n![B](b/pic.png)\n![X](../x/pic.png)\n![Y](../y/pic.png)\n";
        let book = OwnedBook::from_text(text, "同名书", None, None).unwrap();
        let p = Project::from_book(
            book,
            Default::default(),
            Default::default(),
            EncodingMeta {
                encoding: Encoding::Utf8,
                has_bom: false,
            },
            Newline::Lf,
            None,
        );
        write_package(p, dest.path(), Some(&base), None).unwrap();
        let pkg = dest.path().join("同名书-可移植项目");
        // 安全相对路径：目录结构保留，同名片分别落位、字节互不串扰。
        assert_eq!(fs::read(pkg.join("a/pic.png")).unwrap(), b"png-A");
        assert_eq!(fs::read(pkg.join("b/pic.png")).unwrap(), b"png-B");
        // 越界同名引用：按出现序号前缀进 assets/，不碰撞。
        assert_eq!(fs::read(pkg.join("assets/2-pic.png")).unwrap(), b"png-X");
        assert_eq!(fs::read(pkg.join("assets/3-pic.png")).unwrap(), b"png-Y");
        let proj = pkg.join("同名书.ngproj");
        let loaded = Project::load(&proj).unwrap();
        let body = &loaded.book.chapters[0].body;
        assert!(body.contains("![A](a/pic.png)"), "{body}");
        assert!(body.contains("![B](b/pic.png)"), "{body}");
        assert!(body.contains("assets/2-pic.png"), "{body}");
        assert!(body.contains("assets/3-pic.png"), "{body}");
        assert!(
            !body.contains("../x/pic.png") && !body.contains("../y/pic.png"),
            "{body}"
        );
        // 打包后以包目录为基准可解析全部插图。
        assert!(core::epub::missing_images(&loaded.book.as_book(), Some(&pkg)).is_empty());
    }

    #[test]
    fn write_package_without_font_clears_missing_font_reference() {
        let dest = tempfile::tempdir().unwrap();
        let book = OwnedBook::from_text("第1章 起\n正文\n", "书", None, None).unwrap();
        let mut p = Project::from_book(
            book,
            Default::default(),
            Default::default(),
            EncodingMeta {
                encoding: Encoding::Utf8,
                has_bom: false,
            },
            Newline::Lf,
            None,
        );
        p.extras.font_path = Some("/不存在/font.ttf".into());
        let summary = write_package(p, dest.path(), None, None).unwrap();
        assert!(summary.contains("字体文件缺失"), "{summary}");
        let pkg = dest.path().join("书-可移植项目");
        let loaded = Project::load(&pkg.join("书.ngproj")).unwrap();
        assert!(loaded.extras.font_path.is_none());
        assert!(!pkg.join("fonts").exists());
    }

    /// NG-019：打包只改写图片引用内部路径，正文中恰好相同的路径字符串逐字保留。
    #[test]
    fn write_package_rewrites_only_image_refs_not_prose() {
        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let base = src.path().join("base");
        fs::create_dir_all(&base).unwrap();
        fs::write(src.path().join("test.png"), b"png-test").unwrap();
        // 第一行是普通正文（含相同路径字符串），第二行才是图片引用。
        let text = "第1章 起\n文件路径是 ../test.png。\n![图](../test.png)\n";
        let book = OwnedBook::from_text(text, "正文保护", None, None).unwrap();
        let p = Project::from_book(
            book,
            Default::default(),
            Default::default(),
            EncodingMeta {
                encoding: Encoding::Utf8,
                has_bom: false,
            },
            Newline::Lf,
            None,
        );
        write_package(p, dest.path(), Some(&base), None).unwrap();
        let pkg = dest.path().join("正文保护-可移植项目");
        let loaded = Project::load(&pkg.join("正文保护.ngproj")).unwrap();
        let body = &loaded.book.chapters[0].body;
        assert!(
            body.contains("文件路径是 ../test.png。"),
            "普通正文被误改：{body}"
        );
        assert!(body.contains("![图](assets/0-test.png)"), "{body}");
        assert!(!body.contains("![图](../test.png)"), "{body}");
    }

    /// NG-018：打包绝不覆盖已有项目/素材；同名子目录已存在时编号递增。
    #[test]
    fn write_package_never_overwrites_existing_project() {
        let dest = tempfile::tempdir().unwrap();
        let book = OwnedBook::from_text("第1章 起\n甲\n", "书", None, None).unwrap();
        let make = || {
            Project::from_book(
                book.clone(),
                Default::default(),
                Default::default(),
                EncodingMeta {
                    encoding: Encoding::Utf8,
                    has_bom: false,
                },
                Newline::Lf,
                None,
            )
        };
        // 预先在目标子目录放一个同名项目（哨兵内容）。
        let existing = dest.path().join("书-可移植项目");
        fs::create_dir_all(&existing).unwrap();
        fs::write(existing.join("书.ngproj"), b"SENTINEL").unwrap();
        fs::write(existing.join("用户素材.txt"), b"USER DATA").unwrap();

        let summary = write_package(make(), dest.path(), None, None).unwrap();
        // 原项目与素材逐字保留。
        assert_eq!(fs::read(existing.join("书.ngproj")).unwrap(), b"SENTINEL");
        assert_eq!(
            fs::read(existing.join("用户素材.txt")).unwrap(),
            b"USER DATA"
        );
        // 新打包落在编号递增的子目录。
        let pkg2 = dest.path().join("书-可移植项目-2");
        assert!(pkg2.join("书.ngproj").is_file(), "{summary}");
        assert!(summary.contains("书-可移植项目-2"), "{summary}");
        // 再次打包继续递增，不覆盖前两次。
        write_package(make(), dest.path(), None, None).unwrap();
        assert!(dest
            .path()
            .join("书-可移植项目-3")
            .join("书.ngproj")
            .is_file());
        assert_eq!(fs::read(existing.join("书.ngproj")).unwrap(), b"SENTINEL");
    }

    /// NG-053：同一文件的等价路径（test.png 与 ./test.png）复用已复制资源，不报冲突。
    #[test]
    fn write_package_reuses_equivalent_image_paths() {
        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let base = src.path().join("base");
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("test.png"), b"png-test").unwrap();
        let text = "第1章 起\n![图一](test.png)\n![图二](./test.png)\n";
        let book = OwnedBook::from_text(text, "等价书", None, None).unwrap();
        let p = Project::from_book(
            book,
            Default::default(),
            Default::default(),
            EncodingMeta {
                encoding: Encoding::Utf8,
                has_bom: false,
            },
            Newline::Lf,
            None,
        );
        let summary = write_package(p, dest.path(), Some(&base), None).unwrap();
        assert!(!summary.contains("冲突"), "{summary}");
        let pkg = dest.path().join("等价书-可移植项目");
        assert_eq!(fs::read(pkg.join("test.png")).unwrap(), b"png-test");
        let loaded = Project::load(&pkg.join("等价书.ngproj")).unwrap();
        let body = &loaded.book.chapters[0].body;
        assert!(body.contains("![图一](test.png)"), "{body}");
        assert!(body.contains("![图二](test.png)"), "{body}");
        assert!(core::epub::missing_images(&loaded.book.as_book(), Some(&pkg)).is_empty());
    }

    #[test]
    fn parse_custom_style_clamps_and_falls_back_on_invalid_input() {
        // 正常输入按原值生成 Custom 主题样式。
        let s = parse_custom_style("120", "190", "8", "2", "0.5", " \"Kaiti SC\", serif ");
        assert_eq!(s.theme, Theme::Custom);
        assert_eq!(s.font_size_percent, 120);
        assert_eq!(s.line_height_percent, 190);
        assert_eq!(s.margin_top_px, 8);
        assert_eq!(s.indent_em, 2.0);
        assert_eq!(s.paragraph_spacing_em, 0.5);
        assert_eq!(s.font_family.as_deref(), Some("\"Kaiti SC\", serif"));
        // 非法数值回退默认并钳制；字体空白视为未设置。
        let s = parse_custom_style("abc", "", "-5", "99", "-1", "   ");
        assert_eq!(s.font_size_percent, 100);
        assert_eq!(s.line_height_percent, 160);
        assert_eq!(s.margin_top_px, 0);
        assert_eq!(s.indent_em, 8.0);
        assert_eq!(s.paragraph_spacing_em, 0.0);
        assert_eq!(s.font_family, None);
        // 上界钳制。
        let s = parse_custom_style("9999", "9999", "9999", "0", "9999", "");
        assert_eq!(s.font_size_percent, 400);
        assert_eq!(s.line_height_percent, 400);
        assert_eq!(s.margin_top_px, 200);
        assert_eq!(s.paragraph_spacing_em, 4.0);
    }
}
