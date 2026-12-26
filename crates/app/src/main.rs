//! Novel-Genius 桌面应用：打开 → 校对（查找替换/格式/规则库）→ 章节管理 → 编辑 → 封面/样式 → 导出 EPUB/MOBI → 项目/批处理。
//! 复刻 txtFormat + EasyPub 的完整工作流。成书/批处理在后台线程执行。

mod editor;
mod field;

use std::path::PathBuf;

use editor::MultiEditor;
use field::Field;
use gpui::{
    div, prelude::*, px, rgb, uniform_list, App, Bounds, Context, Entity, MouseButton, Render,
    TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use novel_genius_core::{
    self as core, chapter,
    diff::{Edit, UndoStack},
    epub::{Cover, EpubVersion, ExportOptions},
    epub_style::{StyleOptions, Theme},
    kindle::KindleFormat,
    model::{OwnedBook, OwnedChapter},
    preset::{FormatOptions, Punctuation},
    project::Project,
    publication,
    rulelib::RuleLibrary,
    text,
};

const UI_FONT: &str = if cfg!(target_os = "macos") {
    "PingFang SC"
} else {
    "Microsoft YaHei"
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Epub,
    Mobi,
    Azw3,
    All,
}
impl Format {
    fn label(self) -> &'static str {
        match self {
            Format::Epub => "EPUB",
            Format::Mobi => "MOBI 双格式",
            Format::Azw3 => "AZW3",
            Format::All => "全部",
        }
    }
    fn kinds(self) -> &'static [KindleFormat] {
        match self {
            Format::Epub => &[],
            Format::Mobi => &[KindleFormat::Dual],
            Format::Azw3 => &[KindleFormat::Kf8],
            Format::All => &[KindleFormat::Dual, KindleFormat::Mobi7, KindleFormat::Kf8],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Proof,
    Rules,
    Chapters,
    Book,
    Export,
    Project,
    Batch,
}
impl Panel {
    fn label(self) -> &'static str {
        match self {
            Panel::Proof => "校对",
            Panel::Rules => "规则",
            Panel::Chapters => "章节",
            Panel::Book => "书籍",
            Panel::Export => "导出",
            Panel::Project => "项目",
            Panel::Batch => "批处理",
        }
    }
}

struct ChapterInfo {
    title: String,
    heading_start: usize,
    start: usize,
    end: usize,
    level: u8,
}
struct Loaded {
    path: PathBuf,
    text: String,
    chapters: Vec<ChapterInfo>,
    encoding: String,
}
struct ProofPreview {
    edits: Vec<Edit>,
    new_text: String,
    chapters: Vec<ChapterInfo>,
    base_len: usize,
    base_hash: u64,
}

struct AppView {
    loaded: Option<Loaded>,
    selected: usize,
    panel: Panel,
    title_field: Entity<Field>,
    author_field: Entity<Field>,
    search_field: Entity<Field>,
    replace_field: Entity<Field>,
    use_regex: bool,
    match_count: Option<usize>,
    undo: UndoStack,
    proof: Option<ProofPreview>,
    proof_trim: bool,
    proof_compact: bool,
    proof_punct: bool,
    proof_decode: bool,
    proof_split: bool,
    rules: RuleLibrary,
    rule_preview: Option<ProofPreview>,
    edit_mode: bool,
    editor: Entity<MultiEditor>,
    editor_chapter: usize,
    format: Format,
    epub_version: EpubVersion,
    theme: Theme,
    cover: Cover,
    cover_label: String,
    chapter_scroll: UniformListScrollHandle,
    content_scroll: gpui::ScrollHandle,
    status: String,
    exporting: bool,
    batch_inputs: Vec<PathBuf>,
    batch_out: Option<PathBuf>,
    batch_reports: Vec<core::batch::BatchReport>,
    batch_running: bool,
    project_label: String,
    review_terms: Vec<String>,
    review_count: Option<usize>,
    sandbox_sample: Entity<Field>,
    sandbox_out: String,
    split_line: Entity<Field>,
    rename_field: Entity<Field>,
    recent: Vec<String>,
    txt_encoding: usize,
    txt_newline: usize,
    recovery_available: bool,
}

fn hash_text(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn build_chapters(text: &str) -> Vec<ChapterInfo> {
    let Ok(book) = chapter::split(text, "书", None, None) else {
        return Vec::new();
    };
    let mut v = Vec::new();
    let mut cur = 0usize;
    for c in &book.chapters {
        let h = c.heading.map(|x| x.len()).unwrap_or(0);
        let hs = cur;
        let s = cur + h;
        let e = s + c.body.len();
        v.push(ChapterInfo {
            title: c.title.clone(),
            heading_start: hs,
            start: s,
            end: e,
            level: core::model::detect_level(&c.title),
        });
        cur = e;
    }
    v
}

fn owned_from_loaded(l: &Loaded) -> OwnedBook {
    OwnedBook {
        title: "书".into(),
        author: None,
        chapters: l
            .chapters
            .iter()
            .map(|c| OwnedChapter {
                title: c.title.clone(),
                heading: if c.heading_start < c.start {
                    Some(l.text[c.heading_start..c.start].to_owned())
                } else {
                    None
                },
                body: l.text[c.start..c.end].to_owned(),
                level: core::model::detect_level(&c.title),
            })
            .collect(),
    }
}

impl AppView {
    fn new(window: &Window, cx: &mut Context<Self>) -> Self {
        let title_field = cx.new(|cx| Field::new(String::new(), "书名", cx));
        let author_field =
            cx.new(|cx| Field::new(String::new(), "作者（未填可能显示 Unknown）", cx));
        let search_field = cx.new(|cx| Field::new(String::new(), "查找内容", cx));
        let replace_field = cx.new(|cx| Field::new(String::new(), "替换为", cx));
        let editor = cx.new(|cx| MultiEditor::new(String::new(), cx));
        let sandbox_sample = cx.new(|cx| Field::new("甲你好乙".into(), "沙盒样本", cx));
        let split_line = cx.new(|cx| Field::new("1".into(), "拆分行号", cx));
        let rename_field = cx.new(|cx| Field::new(String::new(), "新章标题", cx));
        let mut view = Self {
            loaded: None,
            selected: 0,
            panel: Panel::Proof,
            title_field,
            author_field,
            search_field,
            replace_field,
            use_regex: false,
            match_count: None,
            undo: UndoStack::new(),
            proof: None,
            proof_trim: true,
            proof_compact: true,
            proof_punct: false,
            proof_decode: true,
            proof_split: false,
            rules: RuleLibrary::with_builtin(),
            rule_preview: None,
            edit_mode: false,
            editor,
            editor_chapter: 0,
            format: Format::Mobi,
            epub_version: EpubVersion::V2,
            theme: Theme::Simple,
            cover: Cover::Text,
            cover_label: "文字封面".into(),
            chapter_scroll: UniformListScrollHandle::new(),
            content_scroll: gpui::ScrollHandle::new(),
            status: "尚未打开小说。点「打开」或命令行传入 .txt。".into(),
            exporting: false,
            batch_inputs: Vec::new(),
            batch_out: None,
            batch_reports: Vec::new(),
            batch_running: false,
            project_label: String::new(),
            review_terms: Vec::new(),
            review_count: None,
            sandbox_sample,
            sandbox_out: String::new(),
            split_line,
            rename_field,
            recent: core::project::load_recent(),
            txt_encoding: 0,
            txt_newline: 1,
            recovery_available: core::project::recovery_path().is_some_and(|p| p.exists()),
        };
        // 编辑器内容变化 → 写回当前章节正文
        let ed = view.editor.clone();
        cx.observe(&ed, |this, ed, cx| {
            if !this.edit_mode {
                return;
            }
            let val = ed.read(cx).value().to_owned();
            if let Some(l) = &mut this.loaded {
                if this.editor_chapter < l.chapters.len() {
                    let c = &l.chapters[this.editor_chapter];
                    let (hs, s, e) = (c.heading_start, c.start, c.end);
                    let heading = l.text[hs..s].to_owned();
                    let mut new_text = String::new();
                    // 重建全文：替换该章 body
                    let mut cur = 0usize;
                    for (i, ch) in l.chapters.iter().enumerate() {
                        new_text.push_str(&l.text[ch.heading_start..ch.start]);
                        if i == this.editor_chapter {
                            new_text.push_str(&val);
                        } else {
                            new_text.push_str(&l.text[ch.start..ch.end]);
                        }
                        cur = ch.end;
                    }
                    let _ = (heading, e, cur);
                    l.text = new_text;
                    l.chapters = build_chapters(&l.text);
                }
            }
            cx.notify();
        })
        .detach();
        if let Some(path) = std::env::args().skip(1).find(|a| !a.starts_with('-')) {
            view.open(PathBuf::from(path), cx);
        }
        let _ = window;
        view
    }

    fn active(&self) -> Option<(&str, &[ChapterInfo])> {
        if let Some(p) = &self.proof {
            return Some((&p.new_text, &p.chapters));
        }
        if let Some(p) = &self.rule_preview {
            return Some((&p.new_text, &p.chapters));
        }
        self.loaded
            .as_ref()
            .map(|l| (l.text.as_str(), l.chapters.as_slice()))
    }

    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match load_book(&path) {
            Ok((loaded, t, a)) => {
                self.title_field.update(cx, |f, cx| f.set_value(t, cx));
                self.author_field
                    .update(cx, |f, cx| f.set_value(a.unwrap_or_default(), cx));
                self.status = format!(
                    "{}｜{}｜{} 章",
                    path.display(),
                    loaded.encoding,
                    loaded.chapters.len()
                );
                self.selected = 0;
                self.undo = UndoStack::new();
                self.match_count = None;
                self.proof = None;
                self.rule_preview = None;
                self.edit_mode = false;
                self.loaded = Some(loaded);
                core::project::push_recent(&path.display().to_string());
                self.recent = core::project::load_recent();
                self.autosave(cx);
            }
            Err(e) => self.status = format!("打开失败：{e}"),
        }
        cx.notify();
    }

    fn open_dialog(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("文本文件", &["txt"])
                .pick_file()
                .await
            {
                let p = f.path().to_path_buf();
                let _ = this.update(cx, |this, cx| this.open(p, cx));
            }
        })
        .detach();
    }

    fn rebuild_chapters(&mut self) {
        if let Some(l) = &mut self.loaded {
            l.chapters = build_chapters(&l.text);
            if self.selected >= l.chapters.len() {
                self.selected = l.chapters.len().saturating_sub(1);
            }
        }
    }

    fn apply_text_edits(&mut self, edits: Vec<Edit>, label: &str, cx: &mut Context<Self>) {
        let Some(text) = self.loaded.as_ref().map(|l| l.text.clone()) else {
            return;
        };
        if edits.is_empty() {
            self.status = "无匹配。".into();
            cx.notify();
            return;
        }
        let n = edits.len();
        match self.undo.apply_stages(&text, [edits]) {
            Ok(new) => {
                if let Some(l) = &mut self.loaded {
                    l.text = new;
                }
                self.proof = None;
                self.rule_preview = None;
                self.edit_mode = false;
                self.rebuild_chapters();
                self.status = format!("{label} {n} 处。");
                self.autosave(cx);
            }
            Err(e) => self.status = format!("应用失败：{e}"),
        }
        cx.notify();
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let s = self.search_field.read(cx).value().to_string();
        if s.is_empty() {
            self.match_count = None;
            cx.notify();
            return;
        }
        let pat = if self.use_regex { s } else { regex::escape(&s) };
        match regex::Regex::new(&pat) {
            Ok(re) => self.match_count = Some(re.find_iter(&l.text).count()),
            Err(e) => {
                self.match_count = None;
                self.status = format!("正则错误：{e}");
            }
        }
        cx.notify();
    }

    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.loaded.as_ref().map(|l| l.text.clone()) else {
            return;
        };
        let s = self.search_field.read(cx).value().to_string();
        let r = self.replace_field.read(cx).value().to_string();
        if s.is_empty() {
            return;
        }
        let pat = if self.use_regex { s } else { regex::escape(&s) };
        match compute_replace_edits(&text, &pat, &r, self.use_regex) {
            Ok(edits) => self.apply_text_edits(edits, "已替换", cx),
            Err(e) => {
                self.status = format!("正则错误：{e}");
                cx.notify();
            }
        }
    }

    fn undo_edit(&mut self, cx: &mut Context<Self>) {
        let Some(cur) = self.loaded.as_ref().map(|l| l.text.clone()) else {
            return;
        };
        match self.undo.undo(&cur) {
            Some(Ok(p)) => {
                if let Some(l) = &mut self.loaded {
                    l.text = p;
                }
                self.proof = None;
                self.rule_preview = None;
                self.rebuild_chapters();
                self.status = "已撤销。".into();
            }
            Some(Err(e)) => self.status = format!("撤销失败：{e}"),
            None => self.status = "没有可撤销的操作。".into(),
        }
        cx.notify();
    }
    fn redo_edit(&mut self, cx: &mut Context<Self>) {
        let Some(cur) = self.loaded.as_ref().map(|l| l.text.clone()) else {
            return;
        };
        match self.undo.redo(&cur) {
            Some(Ok(n)) => {
                if let Some(l) = &mut self.loaded {
                    l.text = n;
                }
                self.proof = None;
                self.rule_preview = None;
                self.rebuild_chapters();
                self.status = "已重做。".into();
            }
            Some(Err(e)) => self.status = format!("重做失败：{e}"),
            None => self.status = "没有可重做的操作。".into(),
        }
        cx.notify();
    }

    fn format_options(&self) -> FormatOptions<'static> {
        FormatOptions {
            trim_trailing: self.proof_trim,
            compact_han: self.proof_compact,
            punctuation: if self.proof_punct {
                Punctuation::Chinese
            } else {
                Punctuation::Keep
            },
            decode_han: self.proof_decode,
            split_sentences: self.proof_split,
            ..Default::default()
        }
    }

    fn proof_preview(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        match self.format_options().preview(&l.text) {
            Ok(p) => {
                let new_text = p.text().to_string();
                let chapters = build_chapters(&new_text);
                self.proof = Some(ProofPreview {
                    edits: p.edits().to_vec(),
                    new_text,
                    chapters,
                    base_len: l.text.len(),
                    base_hash: hash_text(&l.text),
                });
                self.rule_preview = None;
                self.status = format!("格式预览：{} 处改动。", p.edits().len());
            }
            Err(e) => self.status = format!("预览失败：{e}"),
        }
        cx.notify();
    }
    fn proof_apply(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.proof else {
            return;
        };
        let Some(text) = self.loaded.as_ref().map(|l| l.text.clone()) else {
            return;
        };
        if text.len() != p.base_len || hash_text(&text) != p.base_hash {
            self.status = "文本已变化，请重新预览。".into();
            self.proof = None;
            cx.notify();
            return;
        }
        let edits = p.edits.clone();
        self.apply_text_edits(edits, "已应用格式改动", cx);
    }
    fn proof_discard(&mut self, cx: &mut Context<Self>) {
        self.proof = None;
        self.status = "已放弃预览。".into();
        cx.notify();
    }

    // ---- 规则库 ----
    fn load_custreg(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("txtFormat 规则", &["txt"])
                .pick_file()
                .await
            {
                let bytes = std::fs::read(f.path());
                let _ = this.update(cx, |this, cx| {
                    match bytes {
                        Ok(b) => {
                            let (s, _) = text::decode_strict_with_meta(&b).unwrap_or_else(|_| {
                                (
                                    String::new(),
                                    text::EncodingMeta {
                                        encoding: text::Encoding::Utf8,
                                        has_bom: false,
                                    },
                                )
                            });
                            match this.rules.add_custreg(&s) {
                                Ok(n) => this.status = format!("已导入 {n} 条自定义规则。"),
                                Err(e) => this.status = format!("导入失败：{e}"),
                            }
                        }
                        Err(e) => this.status = format!("读取失败：{e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn load_remove(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("广告词典", &["txt"])
                .pick_file()
                .await
            {
                let bytes = std::fs::read(f.path());
                let _ = this.update(cx, |this, cx| {
                    match bytes {
                        Ok(b) => {
                            let (s, _) = text::decode_strict_with_meta(&b).unwrap_or_else(|_| {
                                (
                                    String::new(),
                                    text::EncodingMeta {
                                        encoding: text::Encoding::Utf8,
                                        has_bom: false,
                                    },
                                )
                            });
                            let n = this.rules.add_remove(&s);
                            this.status = format!("已导入 {n} 条字面词条。");
                        }
                        Err(e) => this.status = format!("读取失败：{e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn rule_preview(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let (pipe, errs) = self.rules.to_pipeline();
        if !errs.is_empty() {
            self.status = format!("规则编译失败：{}", errs.join("；"));
            cx.notify();
            return;
        }
        match pipe.preview(&l.text) {
            Ok(p) => {
                let new_text = p.text().to_string();
                let chapters = build_chapters(&new_text);
                // 规则预览的编辑相对原文：用 pipeline 候选收集相对原文的编辑较繁；这里用 diff 计算
                let edits = diff_edits(&l.text, &new_text);
                self.rule_preview = Some(ProofPreview {
                    edits,
                    new_text,
                    chapters,
                    base_len: l.text.len(),
                    base_hash: hash_text(&l.text),
                });
                self.proof = None;
                self.status = format!(
                    "规则预览：{} 处改动（{} 条规则）。",
                    p.stats().candidates,
                    pipe.rules_len()
                );
            }
            Err(e) => self.status = format!("规则预览失败：{e}"),
        }
        cx.notify();
    }
    fn rule_apply(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.rule_preview else {
            return;
        };
        let Some(text) = self.loaded.as_ref().map(|l| l.text.clone()) else {
            return;
        };
        if text.len() != p.base_len || hash_text(&text) != p.base_hash {
            self.status = "文本已变化，请重新预览。".into();
            self.rule_preview = None;
            cx.notify();
            return;
        }
        let edits = p.edits.clone();
        self.apply_text_edits(edits, "已应用规则改动", cx);
    }
    fn rule_discard(&mut self, cx: &mut Context<Self>) {
        self.rule_preview = None;
        self.status = "已放弃规则预览。".into();
        cx.notify();
    }

    // ---- 章节管理 ----
    fn chapter_op(
        &mut self,
        op: impl FnOnce(&mut OwnedBook) -> core::Result<()>,
        cx: &mut Context<Self>,
    ) {
        let Some(l) = &self.loaded else {
            return;
        };
        let mut ob = owned_from_loaded(l);
        match op(&mut ob) {
            Ok(()) => {
                let new_text = ob.to_text();
                if let Some(l) = &mut self.loaded {
                    l.text = new_text;
                    l.chapters = build_chapters(&l.text);
                    if self.selected >= l.chapters.len() {
                        self.selected = l.chapters.len().saturating_sub(1);
                    }
                }
                self.proof = None;
                self.rule_preview = None;
                self.status = "章节已更新。".into();
                self.autosave(cx);
            }
            Err(e) => self.status = format!("章节操作失败：{e}"),
        }
        cx.notify();
    }
    fn resplit_length(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        match OwnedBook::split_by_length(&l.text, "书", None, 3000) {
            Ok(ob) => {
                let t = ob.to_text();
                if let Some(l) = &mut self.loaded {
                    l.text = t;
                    l.chapters = build_chapters(&l.text);
                }
                self.selected = 0;
                self.status = "已按长度均分。".into();
            }
            Err(e) => self.status = format!("均分失败：{e}"),
        }
        cx.notify();
    }

    // ---- 编辑模式 ----
    fn toggle_edit(&mut self, cx: &mut Context<Self>) {
        if self.edit_mode {
            self.edit_mode = false;
            self.status = "已退出编辑。".into();
        } else if let Some(l) = &self.loaded {
            if self.selected < l.chapters.len() {
                let c = &l.chapters[self.selected];
                let body = l.text[c.start..c.end].to_owned();
                self.editor_chapter = self.selected;
                self.editor.update(cx, |e, cx| e.set_value(body, cx));
                self.edit_mode = true;
                self.proof = None;
                self.rule_preview = None;
                self.status = "编辑模式：修改当前章正文。".into();
            }
        }
        cx.notify();
    }

    // ---- 封面 ----
    fn pick_cover(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("图片", &["jpg", "jpeg", "png", "gif", "svg"])
                .pick_file()
                .await
            {
                let path = f.path().to_path_buf();
                let bytes = std::fs::read(&path);
                let _ = this.update(cx, |this, cx| {
                    match bytes {
                        Ok(b) => {
                            let ext = path
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("")
                                .to_lowercase();
                            let mime = match ext.as_str() {
                                "png" => "image/png",
                                "gif" => "image/gif",
                                "svg" => "image/svg+xml",
                                _ => "image/jpeg",
                            };
                            this.cover = Cover::Image {
                                bytes: b,
                                mime: mime.into(),
                            };
                            this.cover_label = format!(
                                "图片：{}",
                                path.file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default()
                            );
                            this.status = "已选择图片封面。".into();
                        }
                        Err(e) => this.status = format!("读取封面失败：{e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn export_options(&self) -> ExportOptions {
        let style = match self.theme {
            Theme::Simple => StyleOptions::simple(),
            Theme::Webnovel => StyleOptions::webnovel(),
            Theme::Classic => StyleOptions::classic(),
            Theme::Custom => StyleOptions::simple(),
        };
        ExportOptions {
            version: self.epub_version,
            cover: self.cover.clone(),
            style,
            include_ncx: true,
        }
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            self.status = "请先打开小说。".into();
            cx.notify();
            return;
        };
        if self.exporting {
            return;
        }
        let title = self.title_field.read(cx).value().trim().to_string();
        let author = self.author_field.read(cx).value().trim().to_string();
        if title.is_empty() {
            self.status = "书名不能为空。".into();
            cx.notify();
            return;
        }
        let text = l.text.clone();
        let base = l
            .path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let out_dir = base.join(format!("novel-genius-export-{stamp}"));
        let kinds = self.format.kinds().to_vec();
        let opts = self.export_options();
        let author_opt = if author.is_empty() {
            None
        } else {
            Some(author)
        };
        self.exporting = true;
        self.status = format!("正在生成 {} …", self.format.label());
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let book = chapter::split(&text, &title, author_opt.as_deref(), None)?;
            publication::export_with_options(&book, &out_dir, &kinds, None, &opts)?;
            Ok::<PathBuf, core::Error>(out_dir)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                this.status = match r {
                    Ok(d) => format!("完成：{}", d.display()),
                    Err(e) => format!("成书失败：{e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    // ---- 项目 ----
    fn save_project(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let title = self.title_field.read(cx).value().trim().to_string();
        let author = self.author_field.read(cx).value().trim().to_string();
        let text = l.text.clone();
        let rules = self.rules.clone();
        let source = l.path.clone();
        let encoding = l.encoding.clone();
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("Novel-Genius 项目", &["ngproj"])
                .save_file()
                .await
            {
                let path = f.path().to_path_buf();
                let _ = this.update(cx, |this, cx| {
                    let meta = text::EncodingMeta {
                        encoding: text::Encoding::Utf8,
                        has_bom: false,
                    };
                    let _ = encoding;
                    match Project::from_source_text(
                        &text,
                        &title,
                        if author.is_empty() {
                            None
                        } else {
                            Some(&author)
                        },
                        rules.clone(),
                        meta,
                        Some(&source),
                    ) {
                        Ok(p) => match p.save(&path) {
                            Ok(()) => {
                                this.project_label = path.display().to_string();
                                this.status = format!("项目已保存：{}", path.display());
                            }
                            Err(e) => this.status = format!("保存失败：{e}"),
                        },
                        Err(e) => this.status = format!("构造项目失败：{e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn load_project(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("Novel-Genius 项目", &["ngproj"])
                .pick_file()
                .await
            {
                let path = f.path().to_path_buf();
                let _ = this.update(cx, |this, cx| {
                    match Project::load(&path) {
                        Ok(p) => {
                            let text = p.book.to_text();
                            let chapters = build_chapters(&text);
                            this.title_field
                                .update(cx, |f, cx| f.set_value(p.book.title.clone(), cx));
                            this.author_field.update(cx, |f, cx| {
                                f.set_value(p.book.author.clone().unwrap_or_default(), cx)
                            });
                            this.rules = p.rules.clone();
                            this.loaded = Some(Loaded {
                                path: path.clone(),
                                text,
                                chapters,
                                encoding: p.encoding.clone(),
                            });
                            this.selected = 0;
                            this.undo = UndoStack::new();
                            this.proof = None;
                            this.rule_preview = None;
                            this.project_label = path.display().to_string();
                            this.status = format!("项目已加载：{}", path.display());
                        }
                        Err(e) => this.status = format!("加载失败：{e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ---- 批处理 ----
    fn batch_pick_inputs(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(files) = rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .pick_files()
                .await
            {
                let paths: Vec<PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
                let _ = this.update(cx, |this, cx| {
                    this.status = format!("已选 {} 个输入文件。", paths.len());
                    this.batch_inputs = paths;
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn batch_pick_out(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new().pick_folder().await {
                let p = f.path().to_path_buf();
                let _ = this.update(cx, |this, cx| {
                    this.batch_out = Some(p);
                    this.status = "已选输出目录。".into();
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn batch_run(&mut self, cx: &mut Context<Self>) {
        if self.batch_running {
            return;
        }
        let Some(out) = self.batch_out.clone() else {
            self.status = "请先选择输出目录。".into();
            cx.notify();
            return;
        };
        if self.batch_inputs.is_empty() {
            self.status = "请先选择输入文件。".into();
            cx.notify();
            return;
        }
        let job = core::batch::BatchJob {
            inputs: self.batch_inputs.clone(),
            rules: self.rules.clone(),
            out_dir: out,
            formats: self.format.kinds().to_vec(),
            export_epub: true,
        };
        self.batch_running = true;
        self.status = "批处理运行中…".into();
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { core::batch::run(&job, None, |_, _, _| {}) });
        cx.spawn(async move |this, cx| {
            let reports = task.await;
            let _ = this.update(cx, |this, cx| {
                this.batch_running = false;
                let ok = reports.iter().filter(|r| r.ok).count();
                this.status = format!("批处理完成：{ok}/{} 成功。", reports.len());
                this.batch_reports = reports;
                cx.notify();
            });
        })
        .detach();
    }

    // ---- 审阅词典（错字/敏感词，仅高亮计数） ----
    fn import_review(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("词典", &["txt"])
                .pick_file()
                .await
            {
                if let Ok(b) = std::fs::read(f.path()) {
                    let (s, _) = text::decode_strict_with_meta(&b).unwrap_or_else(|_| {
                        (
                            String::new(),
                            text::EncodingMeta {
                                encoding: text::Encoding::Utf8,
                                has_bom: false,
                            },
                        )
                    });
                    let _ = this.update(cx, |this, cx| {
                        this.review_terms = core::legacy_import::parse_review_list(&s);
                        this.status = format!("已导入 {} 条审阅词。", this.review_terms.len());
                        this.review_scan(cx);
                    });
                }
            }
        })
        .detach();
    }
    fn review_scan(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let n: usize = self
            .review_terms
            .iter()
            .map(|t| l.text.matches(t.as_str()).count())
            .sum();
        self.review_count = Some(n);
        self.status = format!("审阅命中 {n} 处（仅提示，不自动替换）。");
        cx.notify();
    }

    // ---- 规则沙盒 / 规则库 JSON ----
    fn sandbox_run(&mut self, cx: &mut Context<Self>) {
        let sample = self.sandbox_sample.read(cx).value().to_string();
        let pat = self.search_field.read(cx).value().to_string();
        let repl = self.replace_field.read(cx).value().to_string();
        if pat.is_empty() {
            self.sandbox_out = "（请先在「校对」页填写查找/替换）".into();
            cx.notify();
            return;
        }
        let entry = core::rulelib::RuleEntry {
            name: "sandbox".into(),
            pattern: if self.use_regex {
                pat
            } else {
                regex::escape(&pat)
            },
            replacement: Some(repl),
            enabled: true,
            legacy: false,
        };
        self.sandbox_out = match core::rulelib::RuleLibrary::sandbox(&entry, &sample) {
            Ok(s) => s,
            Err(e) => format!("错误：{e}"),
        };
        cx.notify();
    }
    fn export_rules(&mut self, cx: &mut Context<Self>) {
        let json = match self.rules.to_json() {
            Ok(j) => j,
            Err(e) => {
                self.status = format!("{e}");
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("规则库", &["json"])
                .save_file()
                .await
            {
                let r = std::fs::write(f.path(), json);
                let _ = this.update(cx, |this, cx| {
                    this.status = match r {
                        Ok(()) => format!("规则库已导出：{}", f.path().display()),
                        Err(e) => format!("导出失败：{e}"),
                    };
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn import_rules(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("规则库", &["json"])
                .pick_file()
                .await
            {
                let r = std::fs::read_to_string(f.path())
                    .map_err(|e| e.to_string())
                    .and_then(|s| RuleLibrary::from_json(&s).map_err(|e| e.to_string()));
                let _ = this.update(cx, |this, cx| {
                    match r {
                        Ok(lib) => {
                            this.rules = lib;
                            this.status = "规则库已导入。".into();
                        }
                        Err(e) => this.status = format!("导入失败：{e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ---- 导出 TXT ----
    fn export_txt(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let text = l.text.clone();
        let enc = match self.txt_encoding {
            1 => text::Encoding::Utf8Bom,
            2 => text::Encoding::Gb18030,
            3 => text::Encoding::Utf16Le,
            _ => text::Encoding::Utf8,
        };
        let meta = text::EncodingMeta {
            encoding: enc,
            has_bom: matches!(self.txt_encoding, 1 | 3),
        };
        let nl = if self.txt_newline == 0 {
            text::Newline::Lf
        } else {
            text::Newline::CrLf
        };
        cx.spawn(async move |this, cx| {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .save_file()
                .await
            {
                let r = publication::export_txt(&text, f.path(), meta, nl);
                let _ = this.update(cx, |this, cx| {
                    this.status = match r {
                        Ok(()) => format!("TXT 已导出：{}", f.path().display()),
                        Err(e) => format!("导出失败：{e}"),
                    };
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ---- 章节拆分/改名/重编号 ----
    fn split_chapter(&mut self, cx: &mut Context<Self>) {
        let line_no: usize = self.split_line.read(cx).value().trim().parse().unwrap_or(0);
        let i = self.selected;
        let Some(l) = &self.loaded else {
            return;
        };
        if i >= l.chapters.len() || line_no == 0 {
            self.status = "拆分行号须≥1。".into();
            cx.notify();
            return;
        }
        let c = &l.chapters[i];
        let body = &l.text[c.start..c.end];
        let mut offset = 0usize;
        for (n, line) in body.split_inclusive('\n').enumerate() {
            if n + 1 == line_no {
                break;
            }
            offset += line.len();
        }
        if offset == 0 || offset >= body.len() {
            self.status = "拆分行号超出本章正文。".into();
            cx.notify();
            return;
        }
        self.chapter_op(move |b| b.split_at(i, offset), cx);
    }
    fn rename_chapter(&mut self, cx: &mut Context<Self>) {
        let t = self.rename_field.read(cx).value().trim().to_string();
        if t.is_empty() {
            self.status = "新标题不能为空。".into();
            cx.notify();
            return;
        }
        let i = self.selected;
        self.chapter_op(move |b| b.rename(i, &t), cx);
    }
    fn renumber(&mut self, cx: &mut Context<Self>) {
        self.chapter_op(
            |b| {
                b.renumber("第", "章");
                Ok(())
            },
            cx,
        );
    }

    // ---- 自动保存 / 恢复 / 最近 ----
    fn autosave(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let Some(rp) = core::project::recovery_path() else {
            return;
        };
        let title = self.title_field.read(cx).value().trim().to_string();
        let author = self.author_field.read(cx).value().trim().to_string();
        let text = l.text.clone();
        let rules = self.rules.clone();
        let source = l.path.clone();
        cx.background_executor()
            .spawn(async move {
                let meta = text::EncodingMeta {
                    encoding: text::Encoding::Utf8,
                    has_bom: false,
                };
                if let Ok(p) = Project::from_source_text(
                    &text,
                    &title,
                    if author.is_empty() {
                        None
                    } else {
                        Some(&author)
                    },
                    rules,
                    meta,
                    Some(&source),
                ) {
                    let _ = p.save(&rp);
                }
            })
            .detach();
    }
    fn recover(&mut self, cx: &mut Context<Self>) {
        let Some(rp) = core::project::recovery_path() else {
            return;
        };
        match Project::load(&rp) {
            Ok(p) => {
                let text = p.book.to_text();
                let chapters = build_chapters(&text);
                self.title_field
                    .update(cx, |f, cx| f.set_value(p.book.title.clone(), cx));
                self.author_field.update(cx, |f, cx| {
                    f.set_value(p.book.author.clone().unwrap_or_default(), cx)
                });
                self.rules = p.rules.clone();
                self.loaded = Some(Loaded {
                    path: rp.clone(),
                    text,
                    chapters,
                    encoding: p.encoding.clone(),
                });
                self.selected = 0;
                self.undo = UndoStack::new();
                self.proof = None;
                self.rule_preview = None;
                self.recovery_available = false;
                self.status = "已恢复自动保存的现场。".into();
            }
            Err(e) => self.status = format!("恢复失败：{e}"),
        }
        cx.notify();
    }

    fn content_lines(&self) -> Vec<String> {
        match self.active() {
            Some((t, c)) if self.selected < c.len() => {
                let ch = &c[self.selected];
                t[ch.start..ch.end].lines().map(|s| s.to_string()).collect()
            }
            _ => Vec::new(),
        }
    }
}

fn load_book(path: &PathBuf) -> Result<(Loaded, String, Option<String>), String> {
    let raw = std::fs::read(path).map_err(|e| e.to_string())?;
    let (decoded, meta) = text::decode_strict_with_meta(&raw).map_err(|e| e.to_string())?;
    let text = if decoded.contains('\r') {
        text::normalize_to_lf(&decoded)
    } else {
        decoded
    };
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("小说")
        .to_string();
    let (title, author) = publication::suggest_metadata(&stem, &text);
    let chapters = build_chapters(&text);
    Ok((
        Loaded {
            path: path.clone(),
            text,
            chapters,
            encoding: format!("{:?}", meta.encoding),
        },
        title,
        author,
    ))
}

fn compute_replace_edits(
    text: &str,
    pat: &str,
    replace: &str,
    use_regex: bool,
) -> Result<Vec<Edit>, String> {
    let re = regex::Regex::new(pat).map_err(|e| e.to_string())?;
    let mut edits = Vec::new();
    for cap in re.captures_iter(text) {
        let m = cap.get(0).unwrap();
        let new = if use_regex {
            let mut s = String::new();
            cap.expand(replace, &mut s);
            s
        } else {
            replace.to_string()
        };
        if text[m.start()..m.end()] != new {
            edits.push(Edit::new(m.start(), m.end(), new));
        }
    }
    Ok(edits)
}

/// 由原文/结果文本计算最小编辑（按公共前后缀裁剪），用于规则预览应用。
fn diff_edits(old: &str, new: &str) -> Vec<Edit> {
    if old == new {
        return Vec::new();
    }
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    let mut prefix = 0;
    while prefix < ob.len() && prefix < nb.len() && ob[prefix] == nb[prefix] {
        prefix += 1;
    }
    // 回退到字符边界
    while prefix > 0 && !old.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let mut suf = 0;
    while suf < ob.len() - prefix
        && suf < nb.len() - prefix
        && ob[ob.len() - 1 - suf] == nb[nb.len() - 1 - suf]
    {
        suf += 1;
    }
    while suf > 0 && !old.is_char_boundary(old.len() - suf) {
        suf -= 1;
    }
    let end_old = old.len() - suf;
    let end_new = new.len() - suf;
    vec![Edit::new(prefix, end_old, new[prefix..end_new].to_owned())]
}

fn button(label: &str, enabled: bool) -> gpui::Div {
    div()
        .px_3()
        .py_1()
        .rounded_md()
        .text_size(px(12.))
        .cursor_pointer()
        .bg(if enabled {
            rgb(0x167769)
        } else {
            rgb(0xc4cfcb)
        })
        .text_color(rgb(0xffffff))
        .child(label.to_string())
}
fn toggle(label: &str, on: bool) -> gpui::Div {
    div()
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .text_size(px(12.))
        .bg(if on { rgb(0x167769) } else { rgb(0xeef2f0) })
        .text_color(if on { rgb(0xffffff) } else { rgb(0x2c3a36) })
        .child(label.to_string())
}
fn heading(t: &str) -> gpui::Div {
    div()
        .mt_2()
        .text_size(px(14.))
        .text_color(rgb(0x18342f))
        .child(t.to_string())
}
fn note(t: &str) -> gpui::Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(0x5a6b66))
        .child(t.to_string())
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chapter_count = self.active().map(|(_, c)| c.len()).unwrap_or(0);
        let lines = self.content_lines();
        let status = self.status.clone();
        let exporting = self.exporting;
        let format = self.format;
        let has_book = self.loaded.is_some();
        let author_missing = self.author_field.read(cx).value().trim().is_empty();
        let use_regex = self.use_regex;
        let match_count = self.match_count;
        let can_undo = self.undo.can_undo();
        let can_redo = self.undo.can_redo();
        let proof_active = self.proof.is_some() || self.rule_preview.is_some();
        let panel = self.panel;
        let edit_mode = self.edit_mode;
        let selected = self.selected;
        // 编辑器宽度跟随正文栏
        let content_w = (window.bounds().size.width - px(240.) - px(320.)).max(px(200.));
        self.editor
            .update(cx, |e, _| e.wrap_width = content_w - px(48.));

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xf4f6f5))
            .font_family(UI_FONT)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .bg(rgb(0x18342f))
                    .child(
                        div()
                            .text_size(px(16.))
                            .text_color(rgb(0xffffff))
                            .child("Novel-Genius"),
                    )
                    .child(button("打开", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _w, cx| this.open_dialog(cx)),
                    ))
                    .child(
                        button(
                            if edit_mode {
                                "退出编辑"
                            } else {
                                "编辑本章"
                            },
                            has_book,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _w, cx| this.toggle_edit(cx)),
                        ),
                    )
                    .when(proof_active, |d| {
                        d.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0xb4690e))
                                .text_size(px(12.))
                                .text_color(rgb(0xffffff))
                                .child("预览中"),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(0xbfd4cd))
                            .child(status),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .overflow_hidden()
                    // 左：章节
                    .child(
                        div()
                            .w(px(240.))
                            .flex()
                            .flex_col()
                            .bg(rgb(0xffffff))
                            .border_r_1()
                            .border_color(rgb(0xdadfdc))
                            .child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .text_size(px(13.))
                                    .text_color(rgb(0x5a6b66))
                                    .child(format!("章节（{chapter_count}）")),
                            )
                            .child(
                                uniform_list(
                                    "chapters",
                                    chapter_count,
                                    cx.processor(
                                        move |this, range: std::ops::Range<usize>, _w, cx| {
                                            let mut items = Vec::new();
                                            if let Some((_, chapters)) = this.active() {
                                                for i in range {
                                                    let active = i == selected;
                                                    let title = chapters[i].title.clone();
                                                    let indent =
                                                        px(12.0
                                                            + (chapters[i].level as f32) * 14.0);
                                                    items.push(
                                                        div()
                                                            .id(i)
                                                            .h(px(30.))
                                                            .flex()
                                                            .items_center()
                                                            .pl(indent)
                                                            .pr_3()
                                                            .text_size(px(13.))
                                                            .whitespace_nowrap()
                                                            .text_ellipsis()
                                                            .bg(if active {
                                                                rgb(0xe3efe9)
                                                            } else {
                                                                rgb(0xffffff)
                                                            })
                                                            .text_color(if active {
                                                                rgb(0x167769)
                                                            } else {
                                                                rgb(0x2c3a36)
                                                            })
                                                            .cursor_pointer()
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(
                                                                    move |this, _, _w, cx| {
                                                                        this.selected = i;
                                                                        this.content_scroll
                                                                            .scroll_to_top_of_item(
                                                                                0,
                                                                            );
                                                                        if this.edit_mode {
                                                                            this.edit_mode = false;
                                                                        }
                                                                        cx.notify();
                                                                    },
                                                                ),
                                                            )
                                                            .child(title),
                                                    );
                                                }
                                            }
                                            items
                                        },
                                    ),
                                )
                                .track_scroll(&self.chapter_scroll)
                                .flex_1(),
                            ),
                    )
                    // 中：正文 / 编辑器
                    .child({
                        let base = div().id("content").flex_1().bg(if proof_active {
                            rgb(0xfdf9f0)
                        } else {
                            rgb(0xfbfcfb)
                        });
                        if edit_mode {
                            base.px_6().py_3().child(self.editor.clone())
                        } else {
                            base.overflow_y_scroll()
                                .track_scroll(&self.content_scroll)
                                .px_6()
                                .py_3()
                                .flex()
                                .flex_col()
                                .children(lines.into_iter().map(|line| {
                                    div()
                                        .min_h(px(26.))
                                        .py_1()
                                        .text_size(px(15.))
                                        .text_color(rgb(0x22302c))
                                        .child(line)
                                }))
                        }
                    })
                    // 右：标签页
                    .child(
                        div()
                            .id("side")
                            .w(px(320.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .p_3()
                            .bg(rgb(0xffffff))
                            .border_l_1()
                            .border_color(rgb(0xdadfdc))
                            .child(
                                div().flex().flex_wrap().gap_1().children(
                                    [
                                        Panel::Proof,
                                        Panel::Rules,
                                        Panel::Chapters,
                                        Panel::Book,
                                        Panel::Export,
                                        Panel::Project,
                                        Panel::Batch,
                                    ]
                                    .into_iter()
                                    .map(|p| {
                                        let active = p == panel;
                                        div()
                                            .id(p.label())
                                            .px_2()
                                            .py_1()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .text_size(px(12.))
                                            .bg(if active { rgb(0x18342f) } else { rgb(0xeef2f0) })
                                            .text_color(if active {
                                                rgb(0xffffff)
                                            } else {
                                                rgb(0x2c3a36)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _w, cx| {
                                                    this.panel = p;
                                                    cx.notify();
                                                }),
                                            )
                                            .child(p.label())
                                    }),
                                ),
                            )
                            .child(self.render_panel(
                                cx,
                                has_book,
                                author_missing,
                                use_regex,
                                match_count,
                                can_undo,
                                can_redo,
                                format,
                                exporting,
                            )),
                    ),
            )
    }
}

impl AppView {
    #[allow(clippy::too_many_arguments)]
    fn render_panel(
        &mut self,
        cx: &mut Context<Self>,
        has_book: bool,
        author_missing: bool,
        use_regex: bool,
        match_count: Option<usize>,
        can_undo: bool,
        can_redo: bool,
        format: Format,
        exporting: bool,
    ) -> gpui::Div {
        let mut col = div().flex().flex_col().gap_2();
        match self.panel {
            Panel::Proof => {
                col = col
                    .child(heading("查找替换"))
                    .child(self.search_field.clone())
                    .child(self.replace_field.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(toggle("正则", use_regex).id("regex").on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| {
                                    this.use_regex = !this.use_regex;
                                    cx.notify();
                                }),
                            ))
                            .child(note(
                                &match_count
                                    .map(|n| format!("命中 {n} 处"))
                                    .unwrap_or_default(),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button("查找", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.find(cx)),
                            ))
                            .child(button("全部替换", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.replace_all(cx)),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button("撤销", can_undo).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.undo_edit(cx)),
                            ))
                            .child(button("重做", can_redo).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.redo_edit(cx)),
                            )),
                    )
                    .child(heading("格式整理"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                toggle("去行尾空白", self.proof_trim)
                                    .id("pt")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| {
                                            this.proof_trim = !this.proof_trim;
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                toggle("压缩汉字空格", self.proof_compact)
                                    .id("pc")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| {
                                            this.proof_compact = !this.proof_compact;
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                toggle("标点转中文", self.proof_punct)
                                    .id("pp")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| {
                                            this.proof_punct = !this.proof_punct;
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                toggle("解码汉字实体", self.proof_decode)
                                    .id("pd")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| {
                                            this.proof_decode = !this.proof_decode;
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(toggle("句号分段", self.proof_split).id("ps").on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| {
                                    this.proof_split = !this.proof_split;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                button("预览", has_book && self.proof.is_none()).on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _w, cx| this.proof_preview(cx)),
                                ),
                            )
                            .child(button("应用", self.proof.is_some()).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.proof_apply(cx)),
                            ))
                            .child(button("放弃", self.proof.is_some()).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.proof_discard(cx)),
                            )),
                    );
            }
            Panel::Rules => {
                let n_rules = self.rules.rules.iter().filter(|r| r.enabled).count();
                let n_lit = self.rules.literals.len();
                col = col.child(heading("规则库校对"))
                    .child(note(&format!("启用规则 {n_rules} 条，字面词条 {n_lit} 条")))
                    .child(div().flex().gap_2()
                        .child(button("导入 custreg", true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.load_custreg(cx))))
                        .child(button("导入 remove", true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.load_remove(cx)))))
                    .child(div().flex().gap_2()
                        .child(button("预览", has_book && self.rule_preview.is_none()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.rule_preview(cx))))
                        .child(button("应用", self.rule_preview.is_some()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.rule_apply(cx))))
                        .child(button("放弃", self.rule_preview.is_some()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.rule_discard(cx)))))
                    .child(note("内置预设默认不启用；导入的 custreg/remove 默认启用。预览经流水线，应用可撤销。"))
                    .child(heading("内置预设开关"))
                    .child(div().flex().flex_col().gap_1().children(self.rules.rules.iter().enumerate().take(40).map(|(i, r)| {
                        let enabled = r.enabled;
                        let name = r.name.clone();
                        toggle(&name, enabled).id(i).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _w, cx| { if let Some(e) = this.rules.rules.get_mut(i) { e.enabled = !e.enabled; } cx.notify(); }))
                    })))
                    .child(heading("规则沙盒"))
                    .child(self.sandbox_sample.clone())
                    .child(button("试跑（用校对页的查找/替换）", true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.sandbox_run(cx))))
                    .child(note(&self.sandbox_out))
                    .child(heading("规则库 JSON"))
                    .child(div().flex().gap_2()
                        .child(button("导出 JSON", true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.export_rules(cx))))
                        .child(button("导入 JSON", true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.import_rules(cx)))))
                    .child(heading("错字/敏感词审阅"))
                    .child(div().flex().gap_2()
                        .child(button("导入审阅词典", true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.import_review(cx))))
                        .child(button("扫描", has_book).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _w, cx| this.review_scan(cx)))))
                    .child(note(&self.review_count.map(|n| format!("命中 {n} 处（仅提示）")).unwrap_or_else(|| "未扫描".into())));
            }
            Panel::Chapters => {
                let warns = self
                    .loaded
                    .as_ref()
                    .map(|l| owned_from_loaded(l).warnings())
                    .unwrap_or_default();
                col = col
                    .child(heading("章节管理"))
                    .child(note(&format!("当前选中第 {} 章", self.selected + 1)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(button("与下章合并", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| {
                                    let i = this.selected;
                                    this.chapter_op(move |b| b.merge_with_next(i), cx);
                                }),
                            ))
                            .child(button("删除本章", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| {
                                    let i = this.selected;
                                    this.chapter_op(move |b| b.remove(i), cx);
                                }),
                            ))
                            .child(button("上移", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| {
                                    let i = this.selected;
                                    if i > 0 {
                                        this.chapter_op(move |b| b.move_chapter(i, i - 1), cx);
                                    }
                                }),
                            ))
                            .child(button("下移", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| {
                                    let i = this.selected;
                                    this.chapter_op(move |b| b.move_chapter(i, i + 1), cx);
                                }),
                            ))
                            .child(button("按长度均分", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.resplit_length(cx)),
                            )),
                    )
                    .child(heading("拆分 / 改名 / 重编号"))
                    .child(note("在本章第 N 行处拆分"))
                    .child(self.split_line.clone())
                    .child(button("拆分本章", has_book).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _w, cx| this.split_chapter(cx)),
                    ))
                    .child(self.rename_field.clone())
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button("改名", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.rename_chapter(cx)),
                            ))
                            .child(button("批量重编号", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.renumber(cx)),
                            )),
                    )
                    .child(heading("校验告警"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(warns.into_iter().take(30).map(|w| note(&w))),
                    );
            }
            Panel::Book => {
                let stats = self
                    .loaded
                    .as_ref()
                    .map(|l| {
                        let chars = l.text.chars().count();
                        let cjk = l
                            .text
                            .chars()
                            .filter(|c| matches!(c, '\u{4e00}'..='\u{9fff}'))
                            .count();
                        let lines = l.text.lines().count();
                        format!(
                            "字数 {chars}｜汉字 {cjk}｜行 {lines}｜章 {}",
                            l.chapters.len()
                        )
                    })
                    .unwrap_or_else(|| "未打开".into());
                col = col
                    .child(heading("书籍信息"))
                    .child(note(&stats))
                    .child(note("书名"))
                    .child(self.title_field.clone())
                    .child(note("作者"))
                    .child(self.author_field.clone())
                    .when(has_book && author_missing, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(0xb4690e))
                                .child("未填作者，Kindle 可能显示 Unknown。"),
                        )
                    })
                    .child(heading("封面"))
                    .child(note(&self.cover_label))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button("文字封面", true).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| {
                                    this.cover = Cover::Text;
                                    this.cover_label = "文字封面".into();
                                    cx.notify();
                                }),
                            ))
                            .child(button("选图片", true).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.pick_cover(cx)),
                            )),
                    )
                    .child(heading("排版样式"))
                    .child(
                        div().flex().flex_wrap().gap_1().children(
                            [Theme::Simple, Theme::Webnovel, Theme::Classic]
                                .into_iter()
                                .map(|t| {
                                    let active = self.theme == t;
                                    let label = match t {
                                        Theme::Simple => "简洁",
                                        Theme::Webnovel => "网文护眼",
                                        Theme::Classic => "古籍",
                                        Theme::Custom => "自定义",
                                    };
                                    toggle(label, active).id(label).on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _w, cx| {
                                            this.theme = t;
                                            cx.notify();
                                        }),
                                    )
                                }),
                        ),
                    );
            }
            Panel::Export => {
                col = col
                    .child(heading("导出"))
                    .child(note("EPUB 版本"))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                toggle("EPUB2", self.epub_version == EpubVersion::V2)
                                    .id("v2")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| {
                                            this.epub_version = EpubVersion::V2;
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                toggle("EPUB3", self.epub_version == EpubVersion::V3)
                                    .id("v3")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| {
                                            this.epub_version = EpubVersion::V3;
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    )
                    .child(note("输出格式"))
                    .child(
                        div().flex().flex_wrap().gap_2().children(
                            [Format::Epub, Format::Mobi, Format::Azw3, Format::All]
                                .into_iter()
                                .map(|f| {
                                    let active = f == format;
                                    div()
                                        .id(f.label())
                                        .px_3()
                                        .py_1()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .text_size(px(12.))
                                        .bg(if active { rgb(0x167769) } else { rgb(0xeef2f0) })
                                        .text_color(if active {
                                            rgb(0xffffff)
                                        } else {
                                            rgb(0x2c3a36)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _w, cx| {
                                                this.format = f;
                                                cx.notify();
                                            }),
                                        )
                                        .child(f.label())
                                }),
                        ),
                    )
                    .child({
                        let btn = div()
                            .mt_2()
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .text_size(px(14.))
                            .flex()
                            .justify_center()
                            .bg(if exporting || !has_book {
                                rgb(0x9db8b0)
                            } else {
                                rgb(0x167769)
                            })
                            .text_color(rgb(0xffffff))
                            .cursor_pointer()
                            .child(if exporting {
                                "生成中…"
                            } else {
                                "制作电子书"
                            });
                        if !exporting && has_book {
                            btn.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.export(cx)),
                            )
                        } else {
                            btn
                        }
                    })
                    .child(note(
                        "输出到源文件旁新目录，不覆盖原书。MOBI 需本机 Calibre。",
                    ))
                    .child(heading("导出 TXT"))
                    .child(note("编码"))
                    .child(
                        div().flex().flex_wrap().gap_1().children(
                            ["UTF-8", "UTF-8 BOM", "GB18030", "UTF-16LE"]
                                .into_iter()
                                .enumerate()
                                .map(|(i, label)| {
                                    let active = self.txt_encoding == i;
                                    toggle(label, active).id(label).on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _w, cx| {
                                            this.txt_encoding = i;
                                            cx.notify();
                                        }),
                                    )
                                }),
                        ),
                    )
                    .child(note("换行"))
                    .child(div().flex().gap_1().children(
                        ["LF", "CRLF"].into_iter().enumerate().map(|(i, label)| {
                            let active = self.txt_newline == i;
                            toggle(label, active).id(label).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _w, cx| {
                                    this.txt_newline = i;
                                    cx.notify();
                                }),
                            )
                        }),
                    ))
                    .child(button("导出 TXT", has_book).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _w, cx| this.export_txt(cx)),
                    ));
            }
            Panel::Project => {
                col = col
                    .child(heading("项目存档"))
                    .child(note(if self.project_label.is_empty() {
                        "尚未保存/加载项目"
                    } else {
                        &self.project_label
                    }))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button("保存项目", has_book).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.save_project(cx)),
                            ))
                            .child(button("加载项目", true).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.load_project(cx)),
                            )),
                    )
                    .child(note(
                        ".ngproj 保存正文、章节、元数据与规则库，重开恢复现场。",
                    ))
                    .when(self.recovery_available, |d| {
                        d.child(button("恢复自动保存", true).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _w, cx| this.recover(cx)),
                        ))
                    })
                    .child(heading("最近打开"))
                    .child(div().flex().flex_col().gap_1().children(
                        self.recent.iter().take(8).map(|p| {
                            let path = p.clone();
                            let label = std::path::Path::new(p)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| p.clone());
                            div()
                                .id(label.clone())
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .bg(rgb(0xeef2f0))
                                .text_color(rgb(0x2c3a36))
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _w, cx| {
                                        this.open(std::path::PathBuf::from(path.clone()), cx)
                                    }),
                                )
                                .child(label)
                        }),
                    ));
            }
            Panel::Batch => {
                col = col
                    .child(heading("批处理"))
                    .child(note(&format!("输入 {} 个文件", self.batch_inputs.len())))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button("选输入文件", true).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.batch_pick_inputs(cx)),
                            ))
                            .child(button("选输出目录", true).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _w, cx| this.batch_pick_out(cx)),
                            )),
                    )
                    .child(
                        button(
                            if self.batch_running {
                                "运行中…"
                            } else {
                                "运行批处理"
                            },
                            !self.batch_running,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _w, cx| this.batch_run(cx)),
                        ),
                    )
                    .child(note("套用当前规则库与输出格式，逐文件校对+成书。"))
                    .child(div().flex().flex_col().gap_1().children(
                        self.batch_reports.iter().take(30).map(|r| {
                            note(&format!(
                                "{} {}：{}",
                                if r.ok { "✓" } else { "✗" },
                                r.file,
                                r.message
                            ))
                        }),
                    ));
            }
        }
        col
    }
}

fn main() {
    application().run(|cx: &mut App| {
        field::bind_keys(cx);
        editor::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1360.), px(880.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Novel-Genius".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                focus: true,
                show: true,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| AppView::new(window, cx)),
        )
        .expect("打开窗口失败");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_and_diff_edits() {
        let t = "甲你好乙你好";
        let e = compute_replace_edits(t, &regex::escape("你好"), "您好", false).unwrap();
        assert_eq!(e.len(), 2);
        let d = diff_edits("abcXdef", "abcYdef");
        assert_eq!(d.len(), 1);
        let mut u = UndoStack::new();
        assert_eq!(u.apply_stages("abcXdef", [d]).unwrap(), "abcYdef");
    }
}
