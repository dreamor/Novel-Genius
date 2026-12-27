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
    div, prelude::*, px, rgb, uniform_list, App, Bounds, Context, Entity, Render, ScrollStrategy,
    TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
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
    path: PathBuf,
    source: Option<PathBuf>,
    meta: text::EncodingMeta,
    newline: text::Newline,
    recovery: Recovery,
}
struct AppView {
    loaded: Option<Loaded>,
    selected: usize,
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
    audit_findings: Vec<(String, usize, Vec<String>)>,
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
    txt_encoding: usize,
    txt_newline: usize,
    project_label: String,
    recent: Vec<String>,
    recoveries: Vec<PathBuf>,
    save_sequence: u64,
    edit_timer: Option<gpui::Task<()>>,
    batch_inputs: Vec<PathBuf>,
    batch_out: Option<PathBuf>,
    batch_reports: Vec<core::batch::BatchReport>,
    batch_running: bool,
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
            collapsed: std::collections::BTreeSet::new(),
            panel: Panel::Proof,
            busy: false,
            status: "打开 TXT 或加载项目开始整理".into(),
            chapter_scroll: UniformListScrollHandle::new(),
            content_scroll: gpui::ScrollHandle::new(),
            preview: None,
            show_original: false,
            plan: Plan::standard(),
            rules: RuleLibrary::with_builtin(),
            use_regex: false,
            match_count: None,
            review_terms: Vec::new(),
            review_count: None,
            review_pairs: Vec::new(),
            audit_findings: Vec::new(),
            sandbox_out: String::new(),
            reset_volume: false,
            issues: Vec::new(),
            chapter_chars: Vec::new(),
            flagged: std::collections::BTreeSet::new(),
            stats: String::new(),
            issue_page: 0,
            rule_page: 0,
            literal_page: 0,
            format: Format::Mobi,
            epub_version: EpubVersion::V2,
            theme: Theme::Simple,
            cover: Cover::Text,
            cover_label: "文字封面".into(),
            embed_font: false,
            font_bytes: None,
            font_label: "未选择字体".into(),
            txt_encoding: 0,
            txt_newline: 0,
            project_label: String::new(),
            recent: project::load_recent(),
            recoveries: project::recoveries(),
            save_sequence: 0,
            edit_timer: None,
            batch_inputs: Vec::new(),
            batch_out: None,
            batch_reports: Vec::new(),
            batch_running: false,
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
        if !view.recoveries.is_empty() {
            view.status = "发现自动保存的项目，请在「项目」页选择恢复".into();
        }
        if let Some(path) = std::env::args_os().nth(1) {
            view.open(path.into(), cx);
        }
        view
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
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let book = l.doc.book();
        let issues = heading::analyze(book);
        let mut chapter_chars = Vec::with_capacity(book.chapters.len());
        let (mut chars, mut han, mut lines) = (0usize, 0usize, 0usize);
        for c in &book.chapters {
            chapter_chars.push(c.body.chars().filter(|ch| !ch.is_whitespace()).count());
            for s in [c.heading.as_deref().unwrap_or_default(), &c.body] {
                lines += s.lines().count();
                for ch in s.chars() {
                    chars += 1;
                    han += usize::from(matches!(ch, '\u{4e00}'..='\u{9fff}'));
                }
            }
        }
        use heading::IssueKind::*;
        let mut flagged: std::collections::BTreeSet<usize> = issues
            .iter()
            .filter(|i| {
                matches!(
                    i.kind,
                    DuplicateNumber
                        | DuplicateTitle
                        | OutOfOrder
                        | MissingNumber
                        | Empty
                        | TooShort
                        | TooLong
                        | NonStandard
                )
            })
            .map(|i| i.index)
            .collect();
        for group in heading::duplicate_exact(book) {
            flagged.extend(group);
        }
        self.issues = issues;
        self.issue_page = 0;
        self.chapter_chars = chapter_chars;
        self.flagged = flagged;
        self.match_count = None;
        self.review_count = None;
        self.stats = format!(
            "{} 章 · {lines} 行 · {chars} 字符 · {han} 汉字",
            book.chapters.len()
        );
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

fn action(
    cx: &Context<AppView>,
    label: &'static str,
    enabled: bool,
    f: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> impl IntoElement {
    let b = div()
        .id(label)
        .px_3()
        .py_1()
        .rounded_md()
        .flex_shrink_0()
        .text_size(px(13.))
        .text_color(rgb(0xffffff))
        .bg(rgb(if enabled { 0x167769 } else { 0x829893 }))
        .child(label);
    if enabled {
        b.cursor_pointer()
            .hover(|s| s.bg(rgb(0x135f55)))
            .on_click(cx.listener(move |v, _, _, cx| f(v, cx)))
    } else {
        b
    }
}

impl AppView {
    fn tools(&self, cx: &mut Context<Self>) -> gpui::Div {
        let base = div()
            .w(px(326.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .gap_2()
            .p_3()
            .bg(rgb(0xffffff))
            .border_l_1()
            .border_color(rgb(0xdadfdc))
            .text_size(px(13.));
        if self.busy {
            return base.child("处理中，请稍候…");
        }
        if self.edit_mode {
            return base
                .child("章内编辑 · 不会重新分章")
                .child("结束输入法组字后确认。章内撤销仅操作草稿，完成后全章记为一次修改。")
                .child(action(cx, "完成编辑", true, Self::finish_edit))
                .child(action(cx, "放弃草稿", true, Self::cancel_edit));
        }
        if self.preview.is_some() {
            return base.child(self.preview_panel(cx));
        }
        base.child(
            div()
                .id("tools_scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(div().flex().flex_wrap().gap_1().flex_shrink_0().children(
                            Panel::ALL.into_iter().map(|p| {
                                let active = p == self.panel;
                                div()
                                    .id(p.label())
                                    .rounded_md()
                                    .px_2()
                                    .py_1()
                                    .bg(rgb(if active { 0x18342f } else { 0xeef2f0 }))
                                    .text_color(rgb(if active { 0xffffff } else { 0x21362e }))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.panel = p;
                                        cx.notify();
                                    }))
                                    .child(p.label())
                            }),
                        ))
                        .child(self.render_panel(cx)),
                ),
        )
    }
    fn chapters(&self, cx: &mut Context<Self>) -> gpui::Div {
        let total = self.active().map_or(0, |b| b.chapters.len());
        let count = self.visible().len();
        div()
            .w(px(246.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(rgb(0xffffff))
            .border_r_1()
            .border_color(rgb(0xdadfdc))
            .child(
                div()
                    .p_3()
                    .text_size(px(13.))
                    .child(format!("章节 · {total}")),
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
                                let changed = view
                                    .preview
                                    .as_ref()
                                    .is_some_and(|p| p.changed.binary_search(&i).is_ok());
                                let flagged = view.flagged.contains(&i);
                                let chars = view.chapter_chars.get(i).copied().unwrap_or(0);
                                let locked = view.edit_mode || view.busy;
                                let mut row = div()
                                    .id(("chapter", i))
                                    .h(px(31.))
                                    .w_full()
                                    .pl(px(9. + 12. * f32::from(c.level)))
                                    .pr_2()
                                    .flex()
                                    .items_center()
                                    .bg(rgb(if i == view.selected {
                                        0xdcece5
                                    } else {
                                        0xffffff
                                    }))
                                    .text_color(rgb(if changed { 0x975412 } else { 0x274338 }))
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
                                            .text_color(rgb(0x7b8f88))
                                            .child(format!("{chars}")),
                                    );
                                rows.push(if locked {
                                    row
                                } else {
                                    row.cursor_pointer()
                                        .on_click(cx.listener(move |v, _, _, cx| v.select(i, cx)))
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
impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = (window.bounds().size.width - px(620.)).max(px(140.));
        let idle = self.idle();
        let chapter = self.active().and_then(|b| b.chapters.get(self.selected));
        let mut center = div().id("content").flex_1().min_w_0().px_6().py_3().bg(rgb(
            if self.preview.is_some() && !self.show_original {
                0xfffaf0
            } else {
                0xf8faf9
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
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(18.))
                                .py_3()
                                .flex_shrink_0()
                                .child(c.title.clone()),
                        )
                        .children(c.body.lines().map(|line| {
                            div()
                                .flex_shrink_0()
                                .min_h(px(26.))
                                .line_height(px(26.))
                                .text_size(px(15.))
                                .child(line.to_owned())
                        })),
                );
        } else {
            center = center.child("点击「打开」选择 TXT 或项目文件");
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xf4f6f5))
            .text_color(rgb(0x22302c))
            .font_family(UI_FONT)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .bg(rgb(0x18342f))
                    .child(
                        div()
                            .text_size(px(16.))
                            .text_color(rgb(0xffffff))
                            .child("Novel-Genius"),
                    )
                    .child(action(cx, "打开", idle, Self::open_dialog))
                    .child(action(
                        cx,
                        "编辑本章",
                        idle && self.loaded.is_some(),
                        Self::begin_edit,
                    ))
                    .child(action(
                        cx,
                        "一键排版预览",
                        idle && self.loaded.is_some(),
                        Self::auto_preview,
                    ))
                    .child(action(
                        cx,
                        "一键自动整理",
                        idle && self.loaded.is_some(),
                        Self::auto_organize,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(0xe0f0eb))
                            .child(self.status.clone()),
                    ),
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
    }
}
fn main() {
    application().run(|cx: &mut App| {
        field::bind_keys(cx);
        editor::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1280.), px(820.)), cx);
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
            |_, cx| cx.new(AppView::new),
        )
        .expect("打开窗口失败");
        cx.activate(true);
    });
}
