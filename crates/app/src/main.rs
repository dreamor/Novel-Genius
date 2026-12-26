//! Novel-Genius 桌面应用（M2 原型）：打开 TXT → 章节导航 → 元数据确认 → EPUB/MOBI 成书。
//! 正文只读浏览；校对/编辑在后续里程碑接入。成书在后台线程执行，不阻塞 UI。

mod field;

use std::path::PathBuf;

use field::Field;
use gpui::{
    div, prelude::*, px, rgb, uniform_list, App, Bounds, Context, Entity, MouseButton, Render,
    TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use novel_genius_core::{chapter, kindle::KindleFormat, publication, text};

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

struct AppView {
    loaded: Option<Loaded>,
    selected: usize,
    title_field: Entity<Field>,
    author_field: Entity<Field>,
    format: Format,
    chapter_scroll: UniformListScrollHandle,
    content_scroll: UniformListScrollHandle,
    status: String,
    exporting: bool,
    _subs: Vec<gpui::Subscription>,
}

impl AppView {
    fn new(window: &Window, cx: &mut Context<Self>) -> Self {
        let title_field = cx.new(|cx| Field::new(String::new(), "书名", cx));
        let author_field =
            cx.new(|cx| Field::new(String::new(), "作者（未填可能显示 Unknown）", cx));
        let mut view = Self {
            loaded: None,
            selected: 0,
            title_field,
            author_field,
            format: Format::Mobi,
            chapter_scroll: UniformListScrollHandle::new(),
            content_scroll: UniformListScrollHandle::new(),
            status: "尚未打开小说。用命令行传入 .txt 路径，或稍后接入文件选择。".into(),
            exporting: false,
            _subs: Vec::new(),
        };
        if let Some(path) = std::env::args().skip(1).find(|a| !a.starts_with('-')) {
            view.open(PathBuf::from(path), window, cx);
        }
        view
    }

    fn open(&mut self, path: PathBuf, _window: &Window, cx: &mut Context<Self>) {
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
                self.loaded = Some(loaded);
            }
            Err(e) => self.status = format!("打开失败：{e}"),
        }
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
        match &self.loaded {
            Some(l) if self.selected < l.chapters.len() => {
                let c = &l.chapters[self.selected];
                l.text[c.start..c.end]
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
    let book = chapter::split(&text, &title, author.as_deref(), None).map_err(|e| e.to_string())?;
    let mut chapters = Vec::new();
    let mut cursor = 0usize;
    for c in &book.chapters {
        let head_len = c.heading.map(|h| h.len()).unwrap_or(0);
        let start = cursor + head_len;
        let end = start + c.body.len();
        chapters.push(ChapterInfo {
            title: c.title.clone(),
            start,
            end,
        });
        cursor = end;
    }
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

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chapter_count = self.loaded.as_ref().map(|l| l.chapters.len()).unwrap_or(0);
        let lines = self.content_lines();
        let line_count = lines.len();
        let status = self.status.clone();
        let exporting = self.exporting;
        let format = self.format;
        let has_book = self.loaded.is_some();
        let author_missing = self.author_field.read(cx).value().trim().is_empty();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xf4f6f5))
            .font_family(UI_FONT)
            // 顶栏
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .bg(rgb(0x18342f))
                    .child(
                        div()
                            .text_size(px(16.))
                            .text_color(rgb(0xffffff))
                            .child("Novel-Genius"),
                    )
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
                                        if let Some(l) = &this.loaded {
                                            for i in range {
                                                let active = i == this.selected;
                                                let title = l.chapters[i].title.clone();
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
                                                                this.content_scroll =
                                                                    UniformListScrollHandle::new();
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
                        div().flex_1().flex().flex_col().bg(rgb(0xfbfcfb)).child(
                            uniform_list(
                                "content",
                                line_count,
                                cx.processor(
                                    move |_this, range: std::ops::Range<usize>, _w, _cx| {
                                        let mut items = Vec::new();
                                        for i in range {
                                            let line = lines.get(i).cloned().unwrap_or_default();
                                            items.push(
                                                div()
                                                    .id(i)
                                                    .min_h(px(26.))
                                                    .px_6()
                                                    .py_1()
                                                    .text_size(px(15.))
                                                    .text_color(rgb(0x22302c))
                                                    .child(line),
                                            );
                                        }
                                        items
                                    },
                                ),
                            )
                            .track_scroll(&self.content_scroll)
                            .flex_1(),
                        ),
                    )
                    // 右：元数据与成书
                    .child(
                        div()
                            .w(px(280.))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .p_4()
                            .bg(rgb(0xffffff))
                            .border_l_1()
                            .border_color(rgb(0xdadfdc))
                            .child(
                                div()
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
                                    .mt_3()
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
                                    .mt_2()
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
        let bounds = Bounds::centered(None, gpui::size(px(1240.), px(820.)), cx);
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
