//! 桌面工作区：唯一已确认文档、只读预览与章内草稿互相隔离。
#![windows_subsystem = "windows"]

mod editor;
mod field;
mod panels;
mod storage;
mod workflow;

use editor::MultiEditor;
use field::Field;
use gpui::{
    div, prelude::*, px, rgb, uniform_list, App, Bounds, Context, Entity, FontWeight, Render,
    ScrollStrategy, TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use novel_genius_core::{
    self as core,
    automation::Plan,
    convert::Variant,
    document::Document,
    epub::{Cover, EpubVersion, ExportOptions},
    epub_style::{StyleOptions, Theme},
    heading::{self, NumberStyle},
    kindle::KindleFormat,
    model::OwnedBook,
    preset::Punctuation,
    project::{self, Project, Recovery},
    publication,
    rulelib::RuleLibrary,
    text,
};
use std::path::PathBuf;
use workflow::Preview;

const UI_FONT: &str = if cfg!(target_os = "macos") {
    "PingFang SC"
} else {
    "Microsoft YaHei"
};

const CANVAS: u32 = 0xf4f6f5;
const SURFACE: u32 = 0xffffff;
const TEXT: u32 = 0x202a26;
const MUTED: u32 = 0x5c6963;
const BORDER: u32 = 0xdce2de;
const ACCENT: u32 = 0x126b5b;
const ACCENT_HOVER: u32 = 0x0d5649;
const SELECTED: u32 = 0xe4f0eb;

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
            Self::Epub => "EPUB",
            Self::Mobi => "MOBI 双格式",
            Self::Azw3 => "AZW3",
            Self::All => "全部",
        }
    }
    fn kinds(self) -> &'static [KindleFormat] {
        match self {
            Self::Epub => &[],
            Self::Mobi => &[KindleFormat::Dual],
            Self::Azw3 => &[KindleFormat::Kf8],
            Self::All => &[KindleFormat::Dual, KindleFormat::Mobi7, KindleFormat::Kf8],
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
    const ALL: [Panel; 7] = [
        Self::Proof,
        Self::Rules,
        Self::Chapters,
        Self::Book,
        Self::Export,
        Self::Project,
        Self::Batch,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Proof => "校对",
            Self::Rules => "规则",
            Self::Chapters => "章节",
            Self::Book => "书籍",
            Self::Export => "导出",
            Self::Project => "项目",
            Self::Batch => "批处理",
        }
    }
}

struct Loaded {
    doc: Document,
    source: Option<PathBuf>,
    from_project: bool,
    meta: text::EncodingMeta,
    newline: text::Newline,
    recovery: Recovery,
}
struct AppView {
    loaded: Option<Loaded>,
    selected: usize,
    /// 多选集合（Cmd 切换、Shift 范围）；用于「删除选中」。文档变化后清空。
    selected_set: std::collections::BTreeSet<usize>,
    /// 折叠的卷（level0）章节下标；其下属章/节在目录树中隐藏。
    collapsed: std::collections::BTreeSet<usize>,
    panel: Panel,
    busy: bool,
    status: String,
    chapter_scroll: UniformListScrollHandle,
    content_scroll: gpui::ScrollHandle,
    edit_mode: bool,
    editor: Entity<MultiEditor>,
    draft: String,
    preview: Option<Preview>,
    show_original: bool,
    plan: Plan,
    rules: RuleLibrary,
    title_field: Entity<Field>,
    author_field: Entity<Field>,
    search_field: Entity<Field>,
    replace_field: Entity<Field>,
    use_regex: bool,
    match_count: Option<usize>,
    review_terms: Vec<String>,
    review_count: Option<usize>,
    review_pairs: Vec<(String, String)>,
    pairs_enabled: bool,
    /// 用户导入的拼音→汉字确认词表（无内置词典）；默认停用，预览确认后提交。
    pinyin_pairs: Vec<(String, String)>,
    pinyin_enabled: bool,
    export_base: Option<PathBuf>,
    /// 用户指定的 Calibre ebook-convert 路径；留空时自动探测。
    converter_field: Entity<Field>,
    audit_findings: Vec<(String, usize, Vec<String>)>,
    /// 审核项对应的修复建议（检测→修复闭环）。
    audit_fixes: Vec<core::review::AuditFix>,
    sandbox_sample: Entity<Field>,
    sandbox_out: String,
    split_line: Entity<Field>,
    split_size: Entity<Field>,
    rename_field: Entity<Field>,
    renumber_start: Entity<Field>,
    reset_volume: bool,
    chapter_pattern: Entity<Field>,
    chapter_additional: Entity<Field>,
    issues: Vec<heading::Issue>,
    chapter_chars: Vec<usize>,
    flagged: std::collections::BTreeSet<usize>,
    stats: String,
    /// 最近一次自动整理/成书的分项报告与输出目录（供结果面板）。
    last_result: Option<(Vec<String>, Option<PathBuf>)>,
    /// 统计后台任务序号：每次 refresh 递增，过期任务回传时丢弃，避免阻塞 UI。
    stats_sequence: u64,
    issue_page: usize,
    rule_page: usize,
    literal_page: usize,
    format: Format,
    epub_version: EpubVersion,
    theme: Theme,
    cover: Cover,
    cover_label: String,
    embed_font: bool,
    font_bytes: Option<Vec<u8>>,
    font_label: String,
    input_encoding: Option<text::Encoding>,
    txt_encoding: usize,
    txt_newline: usize,
    project_label: String,
    recent: Vec<String>,
    recoveries: Vec<PathBuf>,
    save_sequence: u64,
    // 防抖中、写盘中或上次写入失败；只有最新快照真正落盘后才清除。
    recovery_pending: bool,
    edit_timer: Option<gpui::Task<()>>,
    batch_inputs: Vec<PathBuf>,
    batch_out: Option<PathBuf>,
    batch_reports: Vec<core::batch::BatchReport>,
    batch_running: bool,
    /// 批处理目录输入是否递归子目录。
    batch_recursive: bool,
    /// 批处理协作取消标志：置 true 后不再开始新文件。
    batch_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    batch_retry_field: Entity<Field>,
    /// 平台「打开方式」(Finder Open With) 投递的文件 URL 队列；render 时排空打开。
    pending_open: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl AppView {
    fn new(cx: &mut Context<Self>) -> Self {
        let mut field = |value: &str, hint| cx.new(|cx| Field::new(value.to_owned(), hint, cx));
        let mut view = Self {
            title_field: field("", "书名"),
            author_field: field("", "作者（可选）"),
            search_field: field("", "查找内容"),
            replace_field: field("", "替换为（留空为删除）"),
            sandbox_sample: field("甲你好乙", "沙盒样本"),
            split_line: field("2", "拆分行号"),
            split_size: field("3000", "每章字数"),
            rename_field: field("", "新章标题"),
            renumber_start: field("1", "起始章号"),
            chapter_pattern: field("", "自定义行首正则（可选）"),
            chapter_additional: field("", "附加分章正则（可选，如 ^\\s*(简介|后记)）"),
            editor: cx.new(|cx| MultiEditor::new(String::new(), cx)),
            draft: String::new(),
            edit_mode: false,
            loaded: None,
            selected: 0,
            selected_set: std::collections::BTreeSet::new(),
            collapsed: std::collections::BTreeSet::new(),
            panel: Panel::Proof,
            busy: false,
            status: "打开 TXT 或加载项目开始整理".into(),
            chapter_scroll: UniformListScrollHandle::new(),
            content_scroll: gpui::ScrollHandle::new(),
            preview: None,
            show_original: false,
            plan: core::automation::auto_plan(),
            rules: RuleLibrary::with_builtin(),
            use_regex: false,
            match_count: None,
            review_terms: Vec::new(),
            review_count: None,
            review_pairs: Vec::new(),
            pairs_enabled: false,
            pinyin_pairs: Vec::new(),
            pinyin_enabled: false,
            export_base: None,
            converter_field: cx
                .new(|cx| Field::new(String::new(), "Calibre 转换器路径（可选）", cx)),
            audit_findings: Vec::new(),
            audit_fixes: Vec::new(),
            sandbox_out: String::new(),
            reset_volume: false,
            issues: Vec::new(),
            chapter_chars: Vec::new(),
            flagged: std::collections::BTreeSet::new(),
            stats: String::new(),
            last_result: None,
            stats_sequence: 0,
            issue_page: 0,
            rule_page: 0,
            literal_page: 0,
            format: Format::Epub,
            epub_version: EpubVersion::V2,
            theme: Theme::Simple,
            cover: Cover::Text,
            cover_label: "文字封面".into(),
            embed_font: false,
            font_bytes: None,
            font_label: "未选择字体".into(),
            input_encoding: None,
            txt_encoding: 0,
            txt_newline: 0,
            project_label: String::new(),
            recent: project::load_recent(),
            recoveries: project::recoveries(),
            save_sequence: 0,
            recovery_pending: false,
            edit_timer: None,
            batch_inputs: Vec::new(),
            batch_out: None,
            batch_reports: Vec::new(),
            batch_running: false,
            batch_recursive: false,
            batch_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            batch_retry_field: cx.new(|cx| Field::new("0".to_owned(), "失败重试次数", cx)),
            pending_open: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        };
        // 编辑器光标、选区和输入法组字都会通知。只对已上屏的内容变化安排恢复存档。
        cx.observe(&view.editor, |this, editor, cx| {
            if !this.edit_mode {
                return;
            }
            let editor = editor.read(cx);
            if editor.composing() || editor.value() == this.draft {
                return;
            }
            this.draft = editor.value().to_owned();
            this.defer_save(cx);
        })
        .detach();
        // 每次仅处理发出通知的字段，另一字段可能还在 IME 组字。
        for (field, title) in [(&view.title_field, true), (&view.author_field, false)] {
            cx.observe(field, move |this, field, cx| {
                let Some(l) = &mut this.loaded else {
                    return;
                };
                let book = l.doc.book();
                let original = if title {
                    book.title.as_str()
                } else {
                    book.author.as_deref().unwrap_or_default()
                };
                let Some(value) = field.read(cx).committed_change(original) else {
                    return;
                };
                let changed = if title {
                    let author = book.author.clone();
                    l.doc.replace_metadata(value, author.as_deref())
                } else {
                    let name = book.title.clone();
                    l.doc
                        .replace_metadata(&name, (!value.is_empty()).then_some(value))
                };
                if changed {
                    this.settings_changed(cx);
                }
            })
            .detach();
        }
        // macOS 的退出应用不保证先请求关闭窗口；退出回调已不可取消。
        cx.on_app_quit(|this, cx| {
            if let Err(e) = this.flush_recovery(cx) {
                eprintln!("退出时写入恢复存档失败：{e}");
            }
            std::future::ready(())
        })
        .detach();
        if !view.recoveries.is_empty() {
            view.status = "发现自动保存的项目，请在「项目」页选择恢复".into();
        }
        if let Some(path) = std::env::args_os().nth(1) {
            view.open(path.into(), cx);
        }
        view
    }
    /// 用户显式指定的转换器路径；留空时由核心自动探测。
    pub(crate) fn converter_path(&self, cx: &App) -> Option<PathBuf> {
        let raw = self.converter_field.read(cx).value().trim();
        (!raw.is_empty()).then(|| PathBuf::from(raw))
    }
    pub(crate) fn converter_status(&self, cx: &App) -> String {
        match self.converter_path(cx) {
            Some(p) => match core::kindle::calibre::locate(Some(&p)) {
                Some(found) => format!("已指定 Calibre：{}", found.display()),
                None => format!("指定的 Calibre 路径不存在：{}", p.display()),
            },
            None => match core::kindle::calibre::locate(None) {
                Some(found) => format!("自动找到 Calibre：{}", found.display()),
                None => "未找到 Calibre；MOBI/AZW3 需安装 Calibre 或点「选择程序」".into(),
            },
        }
    }
    fn idle(&self) -> bool {
        !self.busy && !self.edit_mode && self.preview.is_none()
    }
    fn active(&self) -> Option<&OwnedBook> {
        if let Some(p) = &self.preview {
            if !self.show_original {
                return Some(&p.next);
            }
        }
        self.loaded.as_ref().map(|l| l.doc.book())
    }
    /// 目录树可见项（书章节下标）：折叠的卷隐藏其下属章/节，直到下一个卷。
    fn visible(&self) -> Vec<usize> {
        let Some(book) = self.active() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut hiding = false;
        for (i, c) in book.chapters.iter().enumerate() {
            if c.level == 0 {
                hiding = self.collapsed.contains(&i);
                out.push(i);
            } else if !hiding {
                out.push(i);
            }
        }
        out
    }
    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.edit_mode {
            return;
        }
        let n = self.active().map_or(0, |b| b.chapters.len());
        self.selected = i.min(n.saturating_sub(1));
        self.content_scroll = gpui::ScrollHandle::new();
        // 选中项若被折叠的卷隐藏（如告警跳转），展开其所属卷。
        if let Some(book) = self.active() {
            if book
                .chapters
                .get(self.selected)
                .is_some_and(|c| c.level > 0)
            {
                if let Some(vol) = (0..self.selected)
                    .rev()
                    .find(|&j| book.chapters[j].level == 0)
                {
                    self.collapsed.remove(&vol);
                }
            }
        }
        let visible = self.visible();
        if let Some(pos) = visible.iter().position(|&x| x == self.selected) {
            self.chapter_scroll
                .scroll_to_item(pos, ScrollStrategy::Center);
        }
        cx.notify();
    }
    fn report(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.status = msg.into();
        cx.notify();
    }
    /// 目录点击：单击单选；Cmd（platform）切换多选成员；Shift 按可见顺序选范围。
    fn select_with(&mut self, i: usize, mods: gpui::Modifiers, cx: &mut Context<Self>) {
        if self.edit_mode {
            return;
        }
        let anchor = self.selected;
        if mods.shift {
            let visible = self.visible();
            let a = visible.iter().position(|&x| x == anchor);
            let b = visible.iter().position(|&x| x == i);
            self.selected_set = match (a, b) {
                (Some(a), Some(b)) => {
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    visible[lo..=hi].iter().copied().collect()
                }
                _ => std::iter::once(i).collect(),
            };
            self.select(i, cx);
        } else if mods.platform {
            self.select(i, cx);
            if !self.selected_set.remove(&i) {
                self.selected_set.insert(i);
            }
        } else {
            self.select(i, cx);
            self.selected_set.clear();
            self.selected_set.insert(i);
        }
        cx.notify();
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        // 只同步已提交的元数据。预览的简繁转换不能反向写入正式文档。
        if let Some(l) = &self.loaded {
            let doc = l.doc.book();
            self.title_field
                .update(cx, |f, cx| f.sync_value(&doc.title, cx));
            self.author_field.update(cx, |f, cx| {
                f.sync_value(doc.author.as_deref().unwrap_or_default(), cx)
            });
        }
        let Some(book) = self.active() else {
            return;
        };
        // 先克隆快照，结束对 self 的借用，再重置计数并后台计算。
        let snapshot = book.clone();
        self.issue_page = 0;
        self.match_count = None;
        self.review_count = None;
        self.audit_findings.clear();
        self.audit_fixes.clear();
        // 文档变化后章节下标可能位移，清空多选避免误删。
        self.selected_set.clear();
        // 全书统计扫描移入后台：序号守卫丢弃过期结果，不置 busy，
        // 导航/编辑不被 O(全书字符) 的统计阻塞。标题/作者字段已在上面同步。
        self.stats_sequence += 1;
        let seq = self.stats_sequence;
        let task = cx
            .background_executor()
            .spawn(async move { workflow::compute_stats(&snapshot) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |v, cx| {
                if v.stats_sequence == seq {
                    v.issues = result.issues;
                    v.chapter_chars = result.chapter_chars;
                    v.flagged = result.flagged;
                    v.stats = result.stats;
                    cx.notify();
                }
            });
        })
        .detach();
        self.select(self.selected, cx);
    }

    /// 所有长操作在后台执行。工作期间隐藏可变操作，保持调用快照和原文的对应关系。
    fn work<T: Send + 'static>(
        &mut self,
        label: &str,
        cx: &mut Context<Self>,
        job: impl FnOnce() -> core::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.report(label, cx);
        let task = cx.background_executor().spawn(async move { job() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.batch_running = false;
                match result {
                    Ok(value) => done(this, value, cx),
                    Err(e) => this.report(e.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// 把平台「打开方式」投递的 URL/路径转成本地路径：剥离 file://  scheme 与主机，
/// 百分号解码；非 URL 直接当路径。仅接受 .txt/.ngproj 由调用方校验。
fn url_to_path(raw: &str) -> Option<PathBuf> {
    let s = raw.trim();
    let path_str = if let Some(rest) = s.strip_prefix("file://") {
        // file:///path 或 file://localhost/path
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        rest.to_owned()
    } else if s.contains("://") {
        return None; // 非 file scheme 不支持
    } else {
        s.to_owned()
    };
    let decoded = percent_decode(&path_str);
    if decoded.is_empty() {
        None
    } else {
        Some(PathBuf::from(decoded))
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn action(
    cx: &Context<AppView>,
    label: &'static str,
    enabled: bool,
    f: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> impl IntoElement {
    let f = std::sync::Arc::new(f);
    let key_f = f.clone();
    let b = div()
        .id(label)
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded_md()
        .border_2()
        .border_color(rgb(if enabled { ACCENT } else { 0xb8c2bd }))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(0xffffff))
        .bg(rgb(if enabled { ACCENT } else { 0x82938c }))
        .child(label);
    if enabled {
        b.cursor_pointer()
            .hover(|s| s.bg(rgb(ACCENT_HOVER)).border_color(rgb(ACCENT_HOVER)))
            .focusable()
            .focus_visible(|s| s.border_color(rgb(0x8a5a14)))
            .on_key_down(cx.listener(move |v, event, _, cx| {
                if activates(event) {
                    key_f(v, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |v, _, _, cx| f(v, cx)))
    } else {
        b
    }
}

fn secondary_action(
    cx: &Context<AppView>,
    label: &'static str,
    enabled: bool,
    f: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> impl IntoElement {
    let f = std::sync::Arc::new(f);
    let key_f = f.clone();
    let b = div()
        .id(label)
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded_md()
        .border_2()
        .border_color(rgb(if enabled { BORDER } else { 0xe9eeeb }))
        .bg(rgb(if enabled { SURFACE } else { CANVAS }))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if enabled { TEXT } else { 0x84908a }))
        .child(label);
    if enabled {
        b.cursor_pointer()
            .hover(|s| s.bg(rgb(0xf0f4f2)).border_color(rgb(0xb9c9c2)))
            .focusable()
            .focus_visible(|s| s.border_color(rgb(0x8a5a14)))
            .on_key_down(cx.listener(move |v, event, _, cx| {
                if activates(event) {
                    key_f(v, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |v, _, _, cx| f(v, cx)))
    } else {
        b
    }
}

fn brand_mark(size: f32) -> gpui::Img {
    static IMAGE: std::sync::OnceLock<std::sync::Arc<gpui::RenderImage>> =
        std::sync::OnceLock::new();
    let image = IMAGE
        .get_or_init(|| {
            gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../resources/novel-genius-ui.png").to_vec(),
            )
            .to_image_data(gpui::SvgRenderer::new(std::sync::Arc::new(())))
            .expect("embedded brand mark must be a valid PNG")
        })
        .clone();
    gpui::img(image).w(px(size)).h(px(size)).flex_shrink_0()
}

fn activates(event: &gpui::KeyDownEvent) -> bool {
    !event.is_held
        && !event.keystroke.modifiers.modified()
        && matches!(event.keystroke.key.as_str(), "enter" | "space")
}

#[cfg(test)]
mod ui_tests {
    #[test]
    fn activation_keys_require_an_unmodified_initial_key_press() {
        let event = |source: &'static str, is_held| gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(source).expect("valid keystroke"),
            is_held,
            prefer_character_input: false,
        };
        for source in ["enter", "space"] {
            assert!(super::activates(&event(source, false)));
            assert!(!super::activates(&event(source, true)));
        }
        for source in ["a", "shift-enter", "ctrl-enter", "alt-space"] {
            assert!(!super::activates(&event(source, false)));
        }
    }
}

impl AppView {
    fn set_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.panel = panel;
        cx.notify();
        cx.stop_propagation();
    }

    fn key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        let command = if cfg!(target_os = "macos") {
            modifiers.platform && !modifiers.control
        } else {
            modifiers.control && !modifiers.platform
        };
        if event.is_held || !command || modifiers.alt || modifiers.function {
            return;
        }
        let handled = match (event.keystroke.key.as_str(), modifiers.shift) {
            ("o", false) if self.idle() => {
                self.open_dialog(cx);
                true
            }
            ("enter", false) if self.idle() && self.loaded.is_some() => {
                self.auto_organize(cx);
                true
            }
            ("enter", true) if self.idle() && self.loaded.is_some() => {
                self.auto_export(cx);
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    fn tools(&self, cx: &mut Context<Self>) -> gpui::Div {
        let base = div()
            .w(px(340.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .gap_3()
            .p_4()
            .bg(rgb(0xffffff))
            .border_l_1()
            .border_color(rgb(BORDER))
            .text_size(px(13.));
        if self.busy {
            return base
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("正在处理"),
                )
                .child(div().text_color(rgb(MUTED)).child("请稍候…"));
        }
        if self.edit_mode {
            return base
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("章内编辑"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(MUTED))
                        .child("章内撤销仅操作草稿，完成后全章记为一次修改。"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(action(cx, "完成编辑", true, Self::finish_edit))
                        .child(secondary_action(cx, "放弃草稿", true, Self::cancel_edit)),
                );
        }
        if self.preview.is_some() {
            return base.child(self.preview_panel(cx));
        }
        base.child(
            div()
                .flex_shrink_0()
                .pb_3()
                .border_b_1()
                .border_color(rgb(BORDER))
                .child(
                    div()
                        .grid()
                        .grid_cols(4)
                        .gap_2()
                        .children(Panel::ALL.into_iter().map(|p| {
                            let active = p == self.panel;
                            div()
                                .id(p.label())
                                .h(px(32.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(if active { 0xbad2c8 } else { 0xe5eae7 }))
                                .bg(rgb(if active { SELECTED } else { SURFACE }))
                                .text_size(px(12.))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if active { ACCENT } else { MUTED }))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(0xf0f4f2)))
                                .focusable()
                                .focus_visible(|s| s.border_color(rgb(0x8a5a14)))
                                .on_key_down(cx.listener(move |v, event, _, cx| {
                                    if activates(event) {
                                        v.set_panel(p, cx);
                                    }
                                }))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.set_panel(p, cx);
                                }))
                                .child(p.label())
                        })),
                ),
        )
        .child(self.render_panel(cx))
    }
    fn chapters(&self, cx: &mut Context<Self>) -> gpui::Div {
        let total = self.active().map_or(0, |b| b.chapters.len());
        let count = self.visible().len();
        div()
            .w(px(232.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(rgb(0xffffff))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .h(px(60.))
                    .px_4()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("章节目录"),
                    )
                    .child(
                        div()
                            .min_w(px(28.))
                            .h(px(22.))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(rgb(CANVAS))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(total.to_string()),
                    ),
            )
            .child(
                uniform_list(
                    "chapters",
                    count,
                    cx.processor(|view, range: std::ops::Range<usize>, _, cx| {
                        let mut rows = Vec::new();
                        let visible = view.visible();
                        if let Some(book) = view.active() {
                            for r in range {
                                let Some(&i) = visible.get(r) else {
                                    continue;
                                };
                                let Some(c) = book.chapters.get(i) else {
                                    continue;
                                };
                                let changed =
                                    view.preview.as_ref().is_some_and(|p| p.changed_at(i));
                                let flagged = view.flagged.contains(&i);
                                let chars = view.chapter_chars.get(i).copied().unwrap_or(0);
                                let locked = view.edit_mode || view.busy;
                                let mut row = div()
                                    .id(("chapter", i))
                                    .h(px(30.))
                                    .w_full()
                                    .px_2()
                                    .pl(px(7. + 12. * f32::from(c.level)))
                                    .pr_2()
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(if i == view.selected {
                                        SELECTED
                                    } else if view.selected_set.contains(&i) {
                                        0xf0f5f2
                                    } else {
                                        SURFACE
                                    }))
                                    .text_color(rgb(if changed { 0x8d5416 } else { TEXT }))
                                    .text_size(px(13.));
                                // 卷行带折叠标记；点击标记折叠/展开下属章/节（阻止冒泡到选中）。
                                if c.level == 0 && !locked {
                                    let collapsed = view.collapsed.contains(&i);
                                    row = row.child(
                                        div()
                                            .id(("collapse", i))
                                            .flex_shrink_0()
                                            .mr_1()
                                            .cursor_pointer()
                                            .child(if collapsed { "▸" } else { "▾" })
                                            .on_click(cx.listener(move |v, _, _, cx| {
                                                if !v.collapsed.remove(&i) {
                                                    v.collapsed.insert(i);
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            })),
                                    );
                                }
                                row = row
                                    .child(div().truncate().flex_1().min_w_0().child(format!(
                                        "{}{}{}",
                                        if changed { "● " } else { "" },
                                        if flagged { "??? " } else { "" },
                                        c.title
                                    )))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .pl_2()
                                            .text_size(px(11.))
                                            .text_color(rgb(0x6a7871))
                                            .child(format!("{chars}")),
                                    );
                                rows.push(if locked {
                                    row
                                } else {
                                    let mut clickable = row.cursor_pointer().on_click(cx.listener(
                                        move |v, ev: &gpui::ClickEvent, _, cx| {
                                            v.select_with(i, ev.modifiers(), cx)
                                        },
                                    ));
                                    // 仅章/节（level≥1）可拖拽重排；卷不动。落点生成结构预览。
                                    if c.level >= 1 {
                                        let title = c.title.clone();
                                        clickable = clickable
                                            .on_drag(ChapterDrag(i), move |_, _, _, cx| {
                                                cx.new(|_| DragGhost {
                                                    label: title.clone(),
                                                })
                                            })
                                            .on_drop(cx.listener(
                                                move |v, drag: &ChapterDrag, _, cx| {
                                                    let from = drag.0;
                                                    if from != i {
                                                        v.chapter_op(
                                                            |b| b.move_chapter(from, i),
                                                            cx,
                                                        );
                                                    }
                                                },
                                            ));
                                    }
                                    clickable
                                });
                            }
                        }
                        rows
                    }),
                )
                .track_scroll(&self.chapter_scroll)
                .flex_1(),
            )
    }
}
/// 拖拽重排的章节载荷（源下标）。
struct ChapterDrag(usize);

/// 拖拽时跟随指针的幽灵标签。
struct DragGhost {
    label: String,
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(0x167769))
            .text_color(rgb(0xffffff))
            .text_size(px(13.))
            .child(self.label.clone())
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 排空平台「打开方式」投递的文件（Finder Open With），延迟到下一 tick 打开，
        // 避免在渲染期间改动文档状态。
        let pending: Vec<String> = self.pending_open.lock().unwrap().drain(..).collect();
        if let Some(path) = pending.first().and_then(|u| url_to_path(u)) {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |v, cx| v.drop_open(path, cx));
            })
            .detach();
        }
        let width = (window.bounds().size.width - px(636.)).max(px(140.));
        let idle = self.idle();
        let chapter = self.active().and_then(|b| b.chapters.get(self.selected));
        let current_file = self
            .loaded
            .as_ref()
            .and_then(|loaded| loaded.source.as_ref())
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .or_else(|| (!self.project_label.is_empty()).then(|| self.project_label.clone()))
            .unwrap_or_else(|| "未打开小说".into());
        let mut center = div().id("content").flex_1().min_w_0().px_8().py_5().bg(rgb(
            if self.preview.is_some() && !self.show_original {
                0xfffcf5
            } else {
                SURFACE
            },
        ));
        if self.edit_mode {
            self.editor.update(cx, |e, _| e.wrap_width = width);
            center = center.child(self.editor.clone());
        } else if let Some(c) = chapter {
            center = center
                .overflow_y_scroll()
                .track_scroll(&self.content_scroll)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT))
                                .pb_3()
                                .mb_2()
                                .border_b_1()
                                .border_color(rgb(0xe8ece9))
                                .flex_shrink_0()
                                .child(c.title.clone()),
                        )
                        .children(c.body.lines().map(|line| {
                            div()
                                .flex_shrink_0()
                                .min_h(px(28.))
                                .line_height(px(28.))
                                .text_size(px(15.))
                                .text_color(rgb(0x29332f))
                                .child(line.to_owned())
                        })),
                );
        } else {
            center = center.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(brand_mark(64.))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("打开小说，开始整理"),
                    )
                    .child(secondary_action(cx, "选择小说", idle, Self::open_dialog)),
            );
        }
        div()
            .id("root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .text_color(rgb(TEXT))
            .font_family(UI_FONT)
            .capture_key_down(cx.listener(Self::key_down))
            .on_drop(cx.listener(|v, paths: &gpui::ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    v.drop_open(path.clone(), cx);
                }
            }))
            .child(
                div()
                    .h(px(64.))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .bg(rgb(SURFACE))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(brand_mark(32.))
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Novel Genius"),
                    )
                    .child(div().w(px(1.)).h(px(22.)).bg(rgb(BORDER)).mx_1())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(current_file),
                    )
                    .child(secondary_action(cx, "打开小说", idle, Self::open_dialog))
                    .child(action(
                        cx,
                        "自动整理",
                        idle && self.loaded.is_some(),
                        Self::auto_organize,
                    ))
                    .child(secondary_action(
                        cx,
                        "整理并导出",
                        idle && self.loaded.is_some(),
                        Self::auto_export,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .overflow_hidden()
                    .child(self.chapters(cx))
                    .child(center)
                    .child(self.tools(cx)),
            )
            .child(
                div()
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .flex_shrink_0()
                    .bg(rgb(SURFACE))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .w(px(6.))
                            .h(px(6.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(if self.busy { 0xb07824 } else { ACCENT })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(self.status.clone()),
                    ),
            )
    }
}
fn main() {
    // macOS「打开方式」/Finder 投递文件 URL：入共享队列，由视图 render 排空打开。
    let open_queue: std::sync::Arc<std::sync::Mutex<Vec<String>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let app = application();
    let queue = open_queue.clone();
    app.on_open_urls(move |urls| {
        if let Ok(mut q) = queue.lock() {
            q.extend(urls);
        }
    });
    app.run(move |cx: &mut App| {
        field::bind_keys(cx);
        editor::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1280.), px(820.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(1040.), px(720.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Novel Genius".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                focus: true,
                show: true,
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(AppView::new);
                let weak = view.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    weak.update(cx, AppView::prepare_to_close).unwrap_or(true)
                });
                // 注入平台「打开方式」共享队列（在 App 层注册回调）。
                view.update(cx, |v, _| v.pending_open = open_queue.clone());
                view
            },
        )
        .expect("打开窗口失败");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::{percent_decode, url_to_path};
    use std::path::PathBuf;

    #[test]
    fn url_to_path_handles_file_urls_and_plain_paths() {
        assert_eq!(
            url_to_path("file:///Users/a/书.txt"),
            Some(PathBuf::from("/Users/a/书.txt"))
        );
        assert_eq!(
            url_to_path("file://localhost/Users/a/b.txt"),
            Some(PathBuf::from("/Users/a/b.txt"))
        );
        // 百分号编码（空格 %20）。
        assert_eq!(
            url_to_path("file:///Users/a/my%20book.txt"),
            Some(PathBuf::from("/Users/a/my book.txt"))
        );
        assert_eq!(
            url_to_path("/ plain /书.txt"),
            Some(PathBuf::from("/ plain /书.txt"))
        );
        // 非 file scheme 不支持。
        assert_eq!(url_to_path("https://example.com/x.txt"), None);
        assert_eq!(url_to_path("file://"), None);
    }

    #[test]
    fn percent_decode_keeps_invalid_sequences() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }
}
