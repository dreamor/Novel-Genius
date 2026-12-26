//! Novel-Genius 桌面应用（M2 原型）：打开 TXT → 章节导航 → 查找替换 / 校对整理预览（带撤销）→ 元数据 → EPUB/MOBI 成书。
//! 正文只读浏览 + 查找替换 + 校对预览；自由光标编辑在后续里程碑接入。成书在后台线程执行。

mod field;

use std::path::PathBuf;

use field::Field;
use gpui::{
    div, prelude::*, px, rgb, uniform_list, App, Bounds, Context, Entity, MouseButton, Render,
    TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use novel_genius_core::{
    chapter,
    diff::{Edit, UndoStack},
    kindle::KindleFormat,
    preset::{FormatOptions, Punctuation},
    publication, text,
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

struct ChapterInfo {
    title: String,
    start: usize,
    end: usize,
}

struct Loaded {
    path: PathBuf,
    text: String,
    chapters: Vec<ChapterInfo>,
    encoding: String,
}

/// 校对预览：保存编辑、结果文本与结果章节，以及基线指纹用于过期检测。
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
    format: Format,
    chapter_scroll: UniformListScrollHandle,
    content_scroll: gpui::ScrollHandle,
    status: String,
    exporting: bool,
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
        let s = cur + h;
        let e = s + c.body.len();
        v.push(ChapterInfo {
            title: c.title.clone(),
            start: s,
            end: e,
        });
        cur = e;
    }
    v
}

impl AppView {
    fn new(window: &Window, cx: &mut Context<Self>) -> Self {
        let title_field = cx.new(|cx| Field::new(String::new(), "书名", cx));
        let author_field =
            cx.new(|cx| Field::new(String::new(), "作者（未填可能显示 Unknown）", cx));
        let search_field = cx.new(|cx| Field::new(String::new(), "查找内容", cx));
        let replace_field = cx.new(|cx| Field::new(String::new(), "替换为", cx));
        let mut view = Self {
            loaded: None,
            selected: 0,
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
            format: Format::Mobi,
            chapter_scroll: UniformListScrollHandle::new(),
            content_scroll: gpui::ScrollHandle::new(),
            status: "尚未打开小说。点「打开」或命令行传入 .txt 路径。".into(),
            exporting: false,
        };
        if let Some(path) = std::env::args().skip(1).find(|a| !a.starts_with('-')) {
            view.open(PathBuf::from(path), cx);
        }
        let _ = window;
        view
    }

    /// 当前展示的文本与章节：校对预览激活时用预览结果，否则用已加载文本。
    fn active(&self) -> Option<(&str, &[ChapterInfo])> {
        if let Some(p) = &self.proof {
            return Some((&p.new_text, &p.chapters));
        }
        self.loaded
            .as_ref()
            .map(|l| (l.text.as_str(), l.chapters.as_slice()))
    }

    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match load_book(&path) {
            Ok((loaded, suggested_title, suggested_author)) => {
                self.title_field
                    .update(cx, |f, cx| f.set_value(suggested_title, cx));
                self.author_field.update(cx, |f, cx| {
                    f.set_value(suggested_author.unwrap_or_default(), cx)
                });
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
                self.loaded = Some(loaded);
            }
            Err(e) => self.status = format!("打开失败：{e}"),
        }
        cx.notify();
    }

    fn open_dialog(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let file = rfd::AsyncFileDialog::new()
                .add_filter("文本文件", &["txt"])
                .pick_file()
                .await;
            if let Some(file) = file {
                let path = file.path().to_path_buf();
                let _ = this.update(cx, |this, cx| this.open(path, cx));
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

    fn find(&mut self, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else {
            return;
        };
        let search = self.search_field.read(cx).value().to_string();
        if search.is_empty() {
            self.match_count = None;
            cx.notify();
            return;
        }
        let pat = if self.use_regex {
            search
        } else {
            regex::escape(&search)
        };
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
        let search = self.search_field.read(cx).value().to_string();
        let replace = self.replace_field.read(cx).value().to_string();
        if search.is_empty() {
            return;
        }
        let pat = if self.use_regex {
            search
        } else {
            regex::escape(&search)
        };
        let edits = match compute_replace_edits(&text, &pat, &replace, self.use_regex) {
            Ok(e) => e,
            Err(e) => {
                self.status = format!("正则错误：{e}");
                cx.notify();
                return;
            }
        };
        if edits.is_empty() {
            self.status = "无匹配。".into();
            cx.notify();
            return;
        }
        let n = edits.len();
        match self.undo.apply_stages(&text, [edits]) {
            Ok(new_text) => {
                if let Some(l) = &mut self.loaded {
                    l.text = new_text;
                }
                self.proof = None;
                self.rebuild_chapters();
                self.match_count = Some(0);
                self.status = format!("已替换 {n} 处。");
            }
            Err(e) => self.status = format!("替换失败：{e}"),
        }
        cx.notify();
    }

    fn undo_edit(&mut self, cx: &mut Context<Self>) {
        let Some(cur) = self.loaded.as_ref().map(|l| l.text.clone()) else {
            return;
        };
        match self.undo.undo(&cur) {
            Some(Ok(prev)) => {
                if let Some(l) = &mut self.loaded {
                    l.text = prev;
                }
                self.proof = None;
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
            Some(Ok(next)) => {
                if let Some(l) = &mut self.loaded {
                    l.text = next;
                }
                self.proof = None;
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
        let opts = self.format_options();
        match opts.preview(&l.text) {
            Ok(p) => {
                let count = p.edits().len();
                let new_text = p.text().to_string();
                let chapters = build_chapters(&new_text);
                self.proof = Some(ProofPreview {
                    edits: p.edits().to_vec(),
                    new_text,
                    chapters,
                    base_len: l.text.len(),
                    base_hash: hash_text(&l.text),
                });
                if self.selected >= self.proof.as_ref().unwrap().chapters.len() {
                    self.selected = 0;
                }
                self.status = format!("校对预览：{count} 处改动（应用后生效，可放弃）。");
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
        let n = edits.len();
        match self.undo.apply_stages(&text, [edits]) {
            Ok(new_text) => {
                if let Some(l) = &mut self.loaded {
                    l.text = new_text;
                }
                self.proof = None;
                self.rebuild_chapters();
                self.status = format!("已应用 {n} 处校对改动。");
            }
            Err(e) => self.status = format!("应用失败：{e}"),
        }
        cx.notify();
    }

    fn proof_discard(&mut self, cx: &mut Context<Self>) {
        self.proof = None;
        self.status = "已放弃校对预览。".into();
        cx.notify();
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let Some(loaded) = &self.loaded else {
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
        let text = loaded.text.clone();
        let base = loaded
            .path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let out_dir = base.join(format!("novel-genius-export-{stamp}"));
        let kinds = self.format.kinds();
        let author_opt = if author.is_empty() {
            None
        } else {
            Some(author)
        };
        self.exporting = true;
        self.status = format!(
            "正在生成 {} …（MOBI 转换可能需要数十秒）",
            self.format.label()
        );
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let book = chapter::split(&text, &title, author_opt.as_deref(), None)?;
            publication::export(&book, &out_dir, kinds, None)?;
            Ok::<PathBuf, novel_genius_core::Error>(out_dir)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                this.status = match result {
                    Ok(dir) => format!("完成：{}", dir.display()),
                    Err(e) => format!("成书失败：{e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn content_lines(&self) -> Vec<String> {
        match self.active() {
            Some((text, chapters)) if self.selected < chapters.len() => {
                let c = &chapters[self.selected];
                text[c.start..c.end]
                    .lines()
                    .map(|s| s.to_string())
                    .collect()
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

/// 计算查找替换的编辑区间（相对原文）。`pat` 已是正则（字面模式调用前先 escape）。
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

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let proof_active = self.proof.is_some();
        let proof_count = self.proof.as_ref().map(|p| p.edits.len()).unwrap_or(0);
        let (p_trim, p_compact, p_punct, p_decode, p_split) = (
            self.proof_trim,
            self.proof_compact,
            self.proof_punct,
            self.proof_decode,
            self.proof_split,
        );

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
                    .when(proof_active, |d| {
                        d.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0xb4690e))
                                .text_size(px(12.))
                                .text_color(rgb(0xffffff))
                                .child(format!("校对预览中：{proof_count} 处")),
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
                    // 左：章节列表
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
                                    cx.processor(|this, range: std::ops::Range<usize>, _w, cx| {
                                        let mut items = Vec::new();
                                        if let Some((_, chapters)) = this.active() {
                                            for i in range {
                                                let active = i == this.selected;
                                                let title = chapters[i].title.clone();
                                                items.push(
                                                    div()
                                                        .id(i)
                                                        .h(px(30.))
                                                        .flex()
                                                        .items_center()
                                                        .px_3()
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
                                                            cx.listener(move |this, _, _w, cx| {
                                                                this.selected = i;
                                                                this.content_scroll
                                                                    .scroll_to_top_of_item(0);
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .child(title),
                                                );
                                            }
                                        }
                                        items
                                    }),
                                )
                                .track_scroll(&self.chapter_scroll)
                                .flex_1(),
                            ),
                    )
                    // 中：正文浏览
                    .child(
                        div()
                            .id("content")
                            .flex_1()
                            .overflow_y_scroll()
                            .track_scroll(&self.content_scroll)
                            .bg(if proof_active {
                                rgb(0xfdf9f0)
                            } else {
                                rgb(0xfbfcfb)
                            })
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
                            })),
                    )
                    // 右：查找替换 + 校对整理 + 元数据 + 成书
                    .child(
                        div()
                            .id("side")
                            .w(px(300.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .p_4()
                            .bg(rgb(0xffffff))
                            .border_l_1()
                            .border_color(rgb(0xdadfdc))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .text_color(rgb(0x18342f))
                                    .child("查找替换"),
                            )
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
                                    .child(
                                        div().text_size(px(12.)).text_color(rgb(0x5a6b66)).child(
                                            match_count
                                                .map(|n| format!("命中 {n} 处"))
                                                .unwrap_or_default(),
                                        ),
                                    ),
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
                            .child(
                                div()
                                    .mt_2()
                                    .text_size(px(14.))
                                    .text_color(rgb(0x18342f))
                                    .child("校对整理"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(toggle("去行尾空白", p_trim).id("pt").on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| {
                                            this.proof_trim = !this.proof_trim;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        toggle("压缩汉字空格", p_compact).id("pc").on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _w, cx| {
                                                this.proof_compact = !this.proof_compact;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(toggle("标点转中文", p_punct).id("pp").on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| {
                                            this.proof_punct = !this.proof_punct;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(toggle("解码汉字实体", p_decode).id("pd").on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| {
                                            this.proof_decode = !this.proof_decode;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(toggle("句号分段", p_split).id("ps").on_mouse_down(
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
                                        button("预览改动", has_book && !proof_active)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _w, cx| {
                                                    this.proof_preview(cx)
                                                }),
                                            ),
                                    )
                                    .child(button("应用", proof_active).on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| this.proof_apply(cx)),
                                    ))
                                    .child(button("放弃", proof_active).on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _w, cx| this.proof_discard(cx)),
                                    )),
                            )
                            .child(
                                div()
                                    .mt_2()
                                    .text_size(px(14.))
                                    .text_color(rgb(0x18342f))
                                    .child("书籍信息"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0x5a6b66))
                                    .child("书名"),
                            )
                            .child(self.title_field.clone())
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0x5a6b66))
                                    .child("作者"),
                            )
                            .child(self.author_field.clone())
                            .when(has_book && author_missing, |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(0xb4690e))
                                        .child("未填作者，Kindle 可能显示 Unknown。"),
                                )
                            })
                            .child(
                                div()
                                    .mt_2()
                                    .text_size(px(14.))
                                    .text_color(rgb(0x18342f))
                                    .child("输出格式"),
                            )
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
                                                .bg(if active {
                                                    rgb(0x167769)
                                                } else {
                                                    rgb(0xeef2f0)
                                                })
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
                            .child(
                                div()
                                    .mt_1()
                                    .text_size(px(12.))
                                    .text_color(rgb(0x5a6b66))
                                    .child("输出到源文件旁的新目录，不覆盖原书。"),
                            ),
                    ),
            )
    }
}

fn main() {
    application().run(|cx: &mut App| {
        field::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1280.), px(860.)), cx);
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
    fn literal_replace_edits_and_undo() {
        let text = "甲说：你好，世界。乙说：你好，朋友。";
        let edits = compute_replace_edits(text, &regex::escape("你好"), "您好", false).unwrap();
        assert_eq!(edits.len(), 2);
        let mut undo = UndoStack::new();
        let new = undo.apply_stages(text, [edits]).unwrap();
        assert_eq!(new, "甲说：您好，世界。乙说：您好，朋友。");
        assert_eq!(undo.undo(&new).unwrap().unwrap(), text);
        assert_eq!(undo.redo(text).unwrap().unwrap(), new);
    }

    #[test]
    fn regex_replace_expands_captures() {
        let text = "第1章 起\n第2章 承";
        let edits = compute_replace_edits(text, r"第(\d+)章", "Chapter $1", true).unwrap();
        let mut undo = UndoStack::new();
        assert_eq!(
            undo.apply_stages(text, [edits]).unwrap(),
            "Chapter 1 起\nChapter 2 承"
        );
    }

    #[test]
    fn literal_dollar_is_not_expanded() {
        let text = "价格 X 元";
        let edits = compute_replace_edits(text, &regex::escape("X"), "$1", false).unwrap();
        let mut undo = UndoStack::new();
        assert_eq!(undo.apply_stages(text, [edits]).unwrap(), "价格 $1 元");
    }

    #[test]
    fn no_match_and_invalid_regex() {
        assert!(
            compute_replace_edits("abc", &regex::escape("zzz"), "x", false)
                .unwrap()
                .is_empty()
        );
        assert!(compute_replace_edits("abc", "[", "x", true).is_err());
    }

    #[test]
    fn proof_preview_apply_undo_and_stale_detection() {
        let text = "第1章 起  \n甲 乙\n";
        let opts = FormatOptions {
            trim_trailing: true,
            compact_han: true,
            ..Default::default()
        };
        let p = opts.preview(text).unwrap();
        let edits = p.edits().to_vec();
        let base_hash = hash_text(text);
        assert!(!edits.is_empty());
        let mut undo = UndoStack::new();
        let new = undo.apply_stages(text, [edits.clone()]).unwrap();
        assert_eq!(new, "第1章 起\n甲乙\n");
        assert_eq!(undo.undo(&new).unwrap().unwrap(), text);
        // 基线变化后应判定过期
        assert_ne!(hash_text(&new), base_hash);
    }
}
