#![windows_subsystem = "windows"]

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::ops::Range;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    App, Bounds, Context, CursorStyle, DispatchPhase, Element, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Render, ScrollStrategy, ShapedLine, Style,
    Subscription, TextRun, TitlebarOptions, UTF16Selection, UnderlineStyle, UniformListScrollHandle,
    Window, WindowBounds, WindowOptions, actions, div, fill, font, point, prelude::*,
    px, relative, rgb, size, uniform_list,
};
use gpui_platform::application;
use ropey::Rope;
use serde_json::json;

const DEFAULT_NOVEL: &str = r"D:\Work\Novel\八十年代渔猎日常.txt";
const REPORT_PATH: &str = "report.json";
const IME_LOG_PATH: &str = "ime.log";
const SELFTEST_PATH: &str = "ime_selftest.json";

fn novel_path_from_args() -> String {
    std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--") && a.to_lowercase().ends_with(".txt"))
        .unwrap_or_else(|| DEFAULT_NOVEL.to_string())
}

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0
}

fn ime_log(event: &str) {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(IME_LOG_PATH)
    {
        let _ = writeln!(f, "[{}] {}", ts, event);
    }
}

fn utf16_to_byte(s: &str, u: usize) -> usize {
    let mut n = 0usize;
    for (b, c) in s.char_indices() {
        if n >= u {
            return b;
        }
        n += c.len_utf16();
    }
    s.len()
}

fn byte_to_utf16(s: &str, b: usize) -> usize {
    let mut b = b.min(s.len());
    while b > 0 && !s.is_char_boundary(b) {
        b -= 1;
    }
    s[..b].encode_utf16().count()
}

// ------------------------- IME search box -------------------------

const IME_CONTEXT: &str = "ImeSearchBox";
const BOX_FONT_SIZE: f32 = 13.0;

// Novel-Genius mac port: Microsoft YaHei only exists on Windows; use PingFang SC on macOS.
#[cfg(target_os = "macos")]
const UI_FONT: &str = "PingFang SC";
#[cfg(not(target_os = "macos"))]
const UI_FONT: &str = "Microsoft YaHei";

actions!(
    ime_search_box,
    [
        ImeBackspace,
        ImeDelete,
        ImeLeft,
        ImeRight,
        ImeSelectLeft,
        ImeSelectRight,
        ImeHome,
        ImeEnd,
        ImeSelectHome,
        ImeSelectEnd,
        ImeSelectAll,
        ImeCopy,
        ImeCut,
        ImePaste,
        ImeConfirm,
        ImeCancel
    ]
);

fn bind_ime_keys(cx: &mut App) {
    let ctx = Some(IME_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", ImeBackspace, ctx),
        KeyBinding::new("shift-backspace", ImeBackspace, ctx),
        KeyBinding::new("delete", ImeDelete, ctx),
        KeyBinding::new("left", ImeLeft, ctx),
        KeyBinding::new("right", ImeRight, ctx),
        KeyBinding::new("shift-left", ImeSelectLeft, ctx),
        KeyBinding::new("shift-right", ImeSelectRight, ctx),
        KeyBinding::new("home", ImeHome, ctx),
        KeyBinding::new("end", ImeEnd, ctx),
        KeyBinding::new("shift-home", ImeSelectHome, ctx),
        KeyBinding::new("shift-end", ImeSelectEnd, ctx),
        KeyBinding::new("ctrl-a", ImeSelectAll, ctx),
        KeyBinding::new("ctrl-c", ImeCopy, ctx),
        KeyBinding::new("ctrl-x", ImeCut, ctx),
        KeyBinding::new("ctrl-v", ImePaste, ctx),
        KeyBinding::new("enter", ImeConfirm, ctx),
        KeyBinding::new("escape", ImeCancel, ctx),
    ]);
}

struct BoxEnterPressed;

fn floor_boundary(s: &str, mut b: usize) -> usize {
    b = b.min(s.len());
    while b > 0 && !s.is_char_boundary(b) {
        b -= 1;
    }
    b
}

fn ceil_boundary(s: &str, mut b: usize) -> usize {
    b = b.min(s.len());
    while b < s.len() && !s.is_char_boundary(b) {
        b += 1;
    }
    b
}

fn prev_char_start(s: &str, pos: usize) -> usize {
    let b = floor_boundary(s, pos);
    if b == 0 {
        0
    } else {
        floor_boundary(s, b - 1)
    }
}

fn next_char_start(s: &str, pos: usize) -> usize {
    let b = ceil_boundary(s, pos);
    if b >= s.len() {
        s.len()
    } else {
        ceil_boundary(s, b + 1)
    }
}

struct ImeSearchBox {
    content: String,
    selected_range: Range<usize>,
    marked_range: Option<Range<usize>>,
    focus_handle: FocusHandle,
    last_content_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
}

impl EventEmitter<BoxEnterPressed> for ImeSearchBox {}

impl ImeSearchBox {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            content: String::new(),
            selected_range: 0..0,
            marked_range: None,
            focus_handle: cx.focus_handle(),
            last_content_bounds: None,
            is_selecting: false,
        }
    }

    fn base_run(&self, color: gpui::Hsla) -> TextRun {
        TextRun {
            len: self.content.len(),
            font: font(UI_FONT),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    fn layout_x_for_byte(&self, byte: usize, window: &Window) -> Pixels {
        let run = self.base_run(rgb(0x0f172a).into());
        let layout = window
            .text_system()
            .layout_line(&self.content, px(BOX_FONT_SIZE), &[run], None);
        layout.x_for_index(byte.min(self.content.len()))
    }

    fn byte_for_point_x(&self, point_x: Pixels, window: &Window) -> usize {
        let run = self.base_run(rgb(0x0f172a).into());
        let layout = window
            .text_system()
            .layout_line(&self.content, px(BOX_FONT_SIZE), &[run], None);
        let Some(b) = self.last_content_bounds else {
            return self.content.len();
        };
        let rel_x = (point_x - b.left()).max(px(0.)).min(layout.width);
        floor_boundary(&self.content, layout.closest_index_for_x(rel_x))
    }

    fn selection_bounds(&self) -> Range<usize> {
        if self.selected_range.start <= self.selected_range.end {
            self.selected_range.clone()
        } else {
            self.selected_range.end..self.selected_range.start
        }
    }

    fn notify_changed(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.notify_text_selection_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn extend_selection_to_point(&mut self, position: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let b = self.byte_for_point_x(position.x, window);
        if b >= self.selected_range.start {
            self.selected_range = self.selected_range.start..b;
        } else {
            self.selected_range = b..self.selected_range.end;
        }
        self.notify_changed(window, cx);
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if self.marked_range.is_some() {
            self.marked_range = None;
        }
        let b = self.byte_for_point_x(event.position.x, window);
        if event.click_count == 2 {
            // select word / CJK run around click
            let s = &self.content;
            let mut st = b;
            while st > 0 {
                let prev = prev_char_start(s, st);
                let ch = s[prev..st].chars().next().unwrap_or(' ');
                if !ch.is_alphanumeric() { break; }
                st = prev;
            }
            let mut en = b;
            while en < s.len() {
                let ch = s[en..].chars().next().unwrap_or(' ');
                if !ch.is_alphanumeric() { break; }
                en = next_char_start(s, en);
            }
            self.selected_range = st..en;
            self.is_selecting = false;
        } else if event.modifiers.shift {
            self.selected_range.end = b;
            self.is_selecting = true;
        } else {
            self.selected_range = b..b;
            self.is_selecting = true;
        }
        self.notify_changed(window, cx);
    }

    fn on_backspace(&mut self, _: &ImeBackspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            // IME owns composition deletion; never eat committed text behind it.
            return;
        }
        if self.selected_range.start != self.selected_range.end {
            let r = self.selection_bounds();
            self.content.replace_range(r.clone(), "");
            self.selected_range = r.start..r.start;
        } else if self.selected_range.end > 0 {
            let end = self.selected_range.end.min(self.content.len());
            let start = prev_char_start(&self.content, end);
            self.content.replace_range(start..end, "");
            self.selected_range = start..start;
        }
        self.notify_changed(window, cx);
    }

    fn on_delete(&mut self, _: &ImeDelete, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        if self.selected_range.start != self.selected_range.end {
            let r = self.selection_bounds();
            self.content.replace_range(r.clone(), "");
            self.selected_range = r.start..r.start;
        } else {
            let start = self.selected_range.end.min(self.content.len());
            let end = next_char_start(&self.content, start);
            self.content.replace_range(start..end, "");
            self.selected_range = start..start;
        }
        self.notify_changed(window, cx);
    }

    fn move_caret(&mut self, target: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        if extend {
            self.selected_range.end = target;
        } else {
            self.selected_range = target..target;
        }
        self.notify_changed(window, cx);
    }

    fn on_left(&mut self, _: &ImeLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() { return; }
        let t = if self.selected_range.start != self.selected_range.end {
            self.selected_range.start.min(self.selected_range.end)
        } else {
            prev_char_start(&self.content, self.selected_range.end)
        };
        self.move_caret(t, false, window, cx);
    }

    fn on_right(&mut self, _: &ImeRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() { return; }
        let t = if self.selected_range.start != self.selected_range.end {
            self.selected_range.start.max(self.selected_range.end)
        } else {
            next_char_start(&self.content, self.selected_range.end)
        };
        self.move_caret(t, false, window, cx);
    }

    fn on_select_left(&mut self, _: &ImeSelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        let t = prev_char_start(&self.content, self.selected_range.end);
        self.move_caret(t, true, window, cx);
    }

    fn on_select_right(&mut self, _: &ImeSelectRight, window: &mut Window, cx: &mut Context<Self>) {
        let t = next_char_start(&self.content, self.selected_range.end);
        self.move_caret(t, true, window, cx);
    }

    fn on_home(&mut self, _: &ImeHome, window: &mut Window, cx: &mut Context<Self>) {
        self.move_caret(0, false, window, cx);
    }

    fn on_end(&mut self, _: &ImeEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.move_caret(self.content.len(), false, window, cx);
    }

    fn on_select_home(&mut self, _: &ImeSelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.move_caret(0, true, window, cx);
    }

    fn on_select_end(&mut self, _: &ImeSelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.content.len();
        self.move_caret(len, true, window, cx);
    }

    fn on_select_all(&mut self, _: &ImeSelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.notify_changed(window, cx);
    }

    fn selected_string(&self) -> String {
        let r = self.selection_bounds();
        self.content.get(r).unwrap_or("").to_string()
    }

    fn on_copy(&mut self, _: &ImeCopy, _window: &mut Window, cx: &mut Context<Self>) {
        let s = self.selected_string();
        if !s.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(s));
        }
    }

    fn on_cut(&mut self, _: &ImeCut, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() { return; }
        let s = self.selected_string();
        if !s.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(s));
            let r = self.selection_bounds();
            self.content.replace_range(r.clone(), "");
            self.selected_range = r.start..r.start;
            self.notify_changed(window, cx);
        }
    }

    fn on_paste(&mut self, _: &ImePaste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text: String = text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn on_confirm(&mut self, _: &ImeConfirm, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            self.unmark_text(window, cx);
        }
        cx.emit(BoxEnterPressed);
    }

    fn on_cancel(&mut self, _: &ImeCancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            // cancel composition: remove marked text from content
            if let Some(m) = self.marked_range.clone() {
                self.content.replace_range(m.clone(), "");
                self.selected_range = m.start..m.start;
            }
            self.marked_range = None;
            self.notify_changed(window, cx);
        } else {
            self.selected_range = self.selected_range.end..self.selected_range.end;
            cx.notify();
        }
    }
}

impl Focusable for ImeSearchBox {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for ImeSearchBox {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let start = utf16_to_byte(&self.content, range_utf16.start);
        let end = utf16_to_byte(&self.content, range_utf16.end);
        adjusted_range.replace(byte_to_utf16(&self.content, start)..byte_to_utf16(&self.content, end));
        Some(self.content[start..end].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let r = self.selection_bounds();
        Some(UTF16Selection {
            range: byte_to_utf16(&self.content, r.start)..byte_to_utf16(&self.content, r.end),
            reversed: self.selected_range.end < self.selected_range.start,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = utf16_to_byte(&self.content, range_utf16.start)
            ..utf16_to_byte(&self.content, range_utf16.end);
        window.notify_text_selection_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|r| byte_to_utf16(&self.content, r.start)..byte_to_utf16(&self.content, r.end))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| utf16_to_byte(&self.content, r.start)..utf16_to_byte(&self.content, r.end))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_bounds());
        if text.is_empty() && range.is_empty() && self.marked_range.is_none() {
            return;
        }
        self.content = format!("{}{}{}", &self.content[..range.start], text, &self.content[range.end..]);
        let caret = range.start + text.len();
        self.selected_range = caret..caret;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| utf16_to_byte(&self.content, r.start)..utf16_to_byte(&self.content, r.end))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_bounds());
        self.content = format!("{}{}{}", &self.content[..range.start], new_text, &self.content[range.end..]);
        if new_text.is_empty() {
            self.marked_range = None;
        } else {
            self.marked_range = Some(range.start..range.start + new_text.len());
        }
        let start_u16 = byte_to_utf16(&self.content, range.start);
        self.selected_range = match new_selected_range {
            Some(r) => {
                let s = utf16_to_byte(&self.content, start_u16 + r.start);
                let e = utf16_to_byte(&self.content, start_u16 + r.end);
                s..e
            }
            None => {
                let c = range.start + new_text.len();
                c..c
            }
        };
        window.notify_text_input_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let left_edge = element_bounds.left();
        if self.content.is_empty() {
            return Some(Bounds::from_corners(
                point(left_edge, element_bounds.top()),
                point(left_edge, element_bounds.bottom()),
            ));
        }
        let byte0 = utf16_to_byte(&self.content, range_utf16.start.min(self.content.encode_utf16().count()));
        let byte1 = utf16_to_byte(&self.content, range_utf16.end.min(self.content.encode_utf16().count()));
        let x0 = self.layout_x_for_byte(byte0, window);
        let x1 = self.layout_x_for_byte(byte1, window);
        let x_left = left_edge + x0.min(x1);
        let x_right = left_edge + x0.max(x1);
        Some(Bounds::from_corners(
            point(x_left, element_bounds.top()),
            point(x_right, element_bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let b = self.byte_for_point_x(point.x, window);
        Some(byte_to_utf16(&self.content, b))
    }
}

struct BoxPrepaint {
    line: ShapedLine,
    placeholder: Option<ShapedLine>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
}

struct BoxTextElement {
    input: Entity<ImeSearchBox>,
    focus_handle: FocusHandle,
}

impl Element for BoxTextElement {
    type RequestLayoutState = ();
    type PrepaintState = BoxPrepaint;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = px(20.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.input.update(cx, |this, _| this.last_content_bounds = Some(bounds));
        let input = self.input.read(cx);
        let font = font(UI_FONT);
        let normal_color: gpui::Hsla = rgb(0x0f172a).into();
        let mut runs = Vec::new();
        match &input.marked_range {
            Some(m) if !input.content.is_empty() => {
                runs.push(TextRun { len: m.start, font: font.clone(), color: normal_color, background_color: None, underline: None, strikethrough: None });
                runs.push(TextRun { len: m.end - m.start, font: font.clone(), color: normal_color, background_color: None, underline: Some(UnderlineStyle { color: Some(normal_color), thickness: px(1.), wavy: false }), strikethrough: None });
                if m.end < input.content.len() {
                    runs.push(TextRun { len: input.content.len() - m.end, font: font.clone(), color: normal_color, background_color: None, underline: None, strikethrough: None });
                }
            }
            _ => {
                if !input.content.is_empty() {
                    runs.push(TextRun { len: input.content.len(), font: font.clone(), color: normal_color, background_color: None, underline: None, strikethrough: None });
                }
            }
        }
        let line = if runs.is_empty() {
            window.text_system().shape_line("".into(), px(BOX_FONT_SIZE), &[], None)
        } else {
            window.text_system().shape_line(input.content.clone().into(), px(BOX_FONT_SIZE), &runs, None)
        };
        let placeholder = if input.content.is_empty() {
            let ph = "点这里输入中文拼音（Enter 直接搜索）";
            Some(window.text_system().shape_line(
                ph.into(),
                px(BOX_FONT_SIZE),
                &[TextRun { len: ph.len(), font, color: rgb(0x94a3b8).into(), background_color: None, underline: None, strikethrough: None }],
                None,
            ))
        } else {
            None
        };
        BoxPrepaint {
            line,
            placeholder,
            bounds,
            line_height: px(20.),
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(prepaint.bounds, self.input.clone()),
            cx,
        );

        if self.input.read(cx).is_selecting {
            let input = self.input.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    if event.pressed_button == Some(MouseButton::Left) {
                        input.update(cx, |this, cx| this.extend_selection_to_point(event.position, window, cx));
                    } else {
                        input.update(cx, |this, _| this.is_selecting = false);
                    }
                }
            });
        }

        let p = &*prepaint;
        let text_top = p.bounds.top();
        if let Some(ph) = &p.placeholder {
            let _ = ph.paint(point(p.bounds.left(), text_top), p.line_height, gpui::TextAlign::Left, None, window, cx);
        } else {
            let (sel, caret_byte, focused, marked) = {
                let inp = self.input.read(cx);
                (inp.selection_bounds(), inp.selected_range.end.min(inp.content.len()), inp.focus_handle.is_focused(window), inp.marked_range.clone())
            };
            if sel.start != sel.end {
                let x0 = p.line.x_for_index(sel.start);
                let x1 = p.line.x_for_index(sel.end);
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(p.bounds.left() + x0, text_top + px(1.)),
                        point(p.bounds.left() + x1, text_top + p.line_height - px(1.)),
                    ),
                    rgb(0xbfdbfe),
                ));
            }
            if !inp_content_empty(&self.input, cx) {
                let _ = p.line.paint(point(p.bounds.left(), text_top), p.line_height, gpui::TextAlign::Left, None, window, cx);
            }
            if focused {
                // Don't draw our caret on top of marked composition if IME paints its own underline caret;
                // keep a thin caret at selection end for clear visual feedback.
                let x = p.line.x_for_index(caret_byte);
                let _ = marked;
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(p.bounds.left() + x, text_top + px(2.)),
                        point(p.bounds.left() + x + px(1.5), text_top + p.line_height - px(2.)),
                    ),
                    rgb(0x2563eb),
                ));
            }
        }
        let _ = bounds;
    }
}

fn inp_content_empty(input: &Entity<ImeSearchBox>, cx: &App) -> bool {
    input.read(cx).content.is_empty()
}

impl Render for ImeSearchBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let focus_handle = self.focus_handle.clone();
        div()
            .id("ime-search-box")
            .w(px(460.))
            .h(px(34.))
            .flex()
            .items_center()
            .px_3()
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(if focused { rgb(0x2563eb) } else { rgb(0xcbd2de) })
            .rounded_md()
            .cursor(CursorStyle::IBeam)
            .font_family(UI_FONT)
            .text_size(px(13.))
            .track_focus(&focus_handle)
            .key_context(IME_CONTEXT)
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_left))
            .on_action(cx.listener(Self::on_right))
            .on_action(cx.listener(Self::on_select_left))
            .on_action(cx.listener(Self::on_select_right))
            .on_action(cx.listener(Self::on_home))
            .on_action(cx.listener(Self::on_end))
            .on_action(cx.listener(Self::on_select_home))
            .on_action(cx.listener(Self::on_select_end))
            .on_action(cx.listener(Self::on_select_all))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .child(BoxTextElement {
                input: cx.entity(),
                focus_handle: self.focus_handle.clone(),
            })
    }
}

// ------------------------- novel core -------------------------

fn line_text(rope: &Rope, line_starts: &[usize], idx: usize) -> String {
    let start = line_starts[idx];
    let end = if idx + 1 < line_starts.len() {
        line_starts[idx + 1].saturating_sub(1)
    } else {
        rope.len_chars()
    };
    if start >= end {
        return String::new();
    }
    rope.slice(start..end)
        .to_string()
        .trim_end_matches('\r')
        .to_string()
}

fn build_index(rope: &Rope) -> Vec<usize> {
    let mut starts = Vec::with_capacity(120_000);
    starts.push(0usize);
    let mut char_pos = 0usize;
    for chunk in rope.chunks() {
        let mut local_char = 0usize;
        for ch in chunk.chars() {
            if ch == '\n' {
                starts.push(char_pos + local_char + 1);
            }
            local_char += 1;
        }
        char_pos += local_char;
    }
    starts
}

struct Stats {
    chars: usize,
    cjk_chars: usize,
    lines: usize,
    chapters: usize,
    load_ms: f64,
    index_ms: f64,
    stats_ms: f64,
}

struct NovelData {
    rope: Rope,
    line_starts: Vec<usize>,
    stats: Stats,
    hits: HashMap<usize, Vec<(usize, usize)>>,
}

impl NovelData {
    fn load(path: &str) -> Result<Self, String> {
        let t0 = Instant::now();
        let raw = std::fs::read(path).map_err(|e| e.to_string())?;
        let text = match String::from_utf8(raw) {
            Ok(s) => s,
            Err(err) => {
                let raw = err.into_bytes();
                let (cow, _, _) = encoding_rs::GB18030.decode(&raw);
                cow.into_owned()
            }
        };
        let rope = Rope::from_str(&text);
        drop(text);
        let load_ms = ms(t0);

        let t1 = Instant::now();
        let line_starts = build_index(&rope);
        let line_count = line_starts.len();
        let index_ms = ms(t1);

        let t2 = Instant::now();
        let chapter_re =
            regex::Regex::new(r"^\s*第[0-9零一二三四五六七八九十百千万两]+[章回]").unwrap();
        let mut cjk_chars = 0usize;
        let mut chapters = 0usize;
        for i in 0..line_starts.len() {
            let line = line_text(&rope, &line_starts, i);
            cjk_chars += line
                .chars()
                .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
                .count();
            if chapter_re.is_match(&line) {
                chapters += 1;
            }
        }
        let stats_ms = ms(t2);
        let chars = rope.len_chars();
        Ok(Self {
            rope,
            line_starts,
            stats: Stats {
                chars,
                cjk_chars,
                lines: line_count,
                chapters,
                load_ms,
                index_ms,
                stats_ms,
            },
            hits: HashMap::new(),
        })
    }

    fn search(&self, pattern: &str, engine: &str, max_hits: usize) -> Result<serde_json::Value, String> {
        let t0 = Instant::now();
        let mut total_matches = 0usize;
        let mut matched_lines = 0usize;
        let mut hits = Vec::new();
        let compile_ms: f64;

        if engine == "pcre2" {
            let tc = Instant::now();
            let re = pcre2::bytes::Regex::new(pattern).map_err(|e| e.to_string())?;
            compile_ms = ms(tc);
            for i in 0..self.line_starts.len() {
                let line = line_text(&self.rope, &self.line_starts, i);
                if line.is_empty() {
                    continue;
                }
                let mut line_hit = false;
                for m in re.find_iter(line.as_bytes()) {
                    let m = m.map_err(|e| e.to_string())?;
                    total_matches += 1;
                    line_hit = true;
                    if hits.len() < max_hits {
                        hits.push((i, byte_to_utf16(&line, m.start()), byte_to_utf16(&line, m.end())));
                    }
                }
                if line_hit {
                    matched_lines += 1;
                }
            }
        } else {
            let tc = Instant::now();
            let re = regex::Regex::new(pattern).map_err(|e| e.to_string())?;
            compile_ms = ms(tc);
            for i in 0..self.line_starts.len() {
                let line = line_text(&self.rope, &self.line_starts, i);
                if line.is_empty() {
                    continue;
                }
                let mut line_hit = false;
                for m in re.find_iter(&line) {
                    total_matches += 1;
                    line_hit = true;
                    if hits.len() < max_hits {
                        hits.push((i, byte_to_utf16(&line, m.start()), byte_to_utf16(&line, m.end())));
                    }
                }
                if line_hit {
                    matched_lines += 1;
                }
            }
        }
        Ok(json!({
            "label": pattern,
            "engine": engine,
            "total_matches": total_matches,
            "matched_lines": matched_lines,
            "compile_ms": compile_ms,
            "scan_ms": ms(t0) - compile_ms,
            "total_ms": ms(t0),
            "hits": hits
        }))
    }
}

// ------------------------- benchmark -------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Scroll,
    Search,
    Input,
    Done,
}

struct Bench {
    stage: Stage,
    step: usize,
    last_frame: Option<Instant>,
    frame_deltas: Vec<f64>,
    item_build_ms: Vec<f64>,
    search_results: Vec<serde_json::Value>,
    input_deltas: Vec<f64>,
    started: Instant,
}

fn pct(arr: &[f64], p: f64) -> f64 {
    if arr.is_empty() {
        return 0.0;
    }
    let mut a = arr.to_vec();
    a.sort_by(|x, y| x.partial_cmp(y).unwrap());
    let idx = ((a.len() as f64) * p).floor() as usize;
    a[idx.min(a.len() - 1)]
}

fn summarize(arr: &[f64]) -> serde_json::Value {
    if arr.is_empty() {
        return json!({ "n": 0 });
    }
    let avg = arr.iter().sum::<f64>() / arr.len() as f64;
    json!({
        "n": arr.len(),
        "avg_ms": (avg * 100.0).round() / 100.0,
        "p50_ms": (pct(arr, 0.5) * 100.0).round() / 100.0,
        "p95_ms": (pct(arr, 0.95) * 100.0).round() / 100.0,
        "p99_ms": (pct(arr, 0.99) * 100.0).round() / 100.0,
        "max_ms": (arr.iter().copied().fold(0.0_f64, f64::max) * 100.0).round() / 100.0,
        "long_gt_16_7ms": arr.iter().filter(|x| **x > 16.7).count(),
        "long_gt_50ms": arr.iter().filter(|x| **x > 50.0).count(),
        "fps_approx": (1000.0 / avg * 10.0).round() / 10.0
    })
}

struct ProbeView {
    data: NovelData,
    scroll_handle: UniformListScrollHandle,
    ime_box: Entity<ImeSearchBox>,
    bench: Option<Bench>,
    status: String,
    _subscriptions: Vec<Subscription>,
}

impl ProbeView {
    fn new(auto_bench: bool, ime_box: Entity<ImeSearchBox>, window: &Window, cx: &mut Context<Self>) -> Self {
        let novel_path = novel_path_from_args();
        let data = NovelData::load(&novel_path).unwrap_or_else(|e| {
            panic!("failed to load novel at {novel_path}: {e} (pass a .txt path as CLI argument)")
        });
        let status = format!(
            "{} chars | {} CJK | {} lines | {} chapters | load {:.1}ms + index {:.1}ms + stats {:.1}ms | gpui-pre 0.3.14 + Arke IME patches",
            data.stats.chars,
            data.stats.cjk_chars,
            data.stats.lines,
            data.stats.chapters,
            data.stats.load_ms,
            data.stats.index_ms,
            data.stats.stats_ms
        );
        let bench = if auto_bench {
            Some(Bench {
                stage: Stage::Scroll,
                step: 0,
                last_frame: None,
                frame_deltas: Vec::new(),
                item_build_ms: Vec::new(),
                search_results: Vec::new(),
                input_deltas: Vec::new(),
                started: Instant::now(),
            })
        } else {
            None
        };
        let sub = cx.subscribe_in(&ime_box, window, |this, _, _: &BoxEnterPressed, window, cx| {
            let pattern = this.ime_box.read(cx).content.clone();
            this.apply_search(&pattern, "pcre2", window, cx);
        });
        Self {
            data,
            scroll_handle: UniformListScrollHandle::new(),
            ime_box,
            bench,
            status,
            _subscriptions: vec![sub],
        }
    }

    fn apply_search(&mut self, pattern: &str, engine: &str, window: &mut Window, cx: &mut Context<Self>) {
        if pattern.is_empty() {
            self.data.hits.clear();
            self.status = "输入已提交的文本后点「查找并高亮」".to_string();
            window.invalidate_character_coordinates();
            cx.notify();
            return;
        }
        match self.data.search(pattern, engine, 3000) {
            Ok(mut v) => {
                if let Some(obj) = v.as_object_mut() {
                    if let Some(hits) = obj.remove("hits") {
                        let mut map: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
                        if let Some(arr) = hits.as_array() {
                            for h in arr {
                                if let (Some(l), Some(s), Some(e)) = (
                                    h[0].as_u64(),
                                    h[1].as_u64(),
                                    h[2].as_u64(),
                                ) {
                                    let line = line_text(&self.data.rope, &self.data.line_starts, l as usize);
                                    let bs = utf16_to_byte(&line, s as usize);
                                    let be = utf16_to_byte(&line, e as usize);
                                    map.entry(l as usize).or_default().push((bs, be));
                                }
                            }
                        }
                        self.data.hits = map;
                    }
                }
                let matches = v["total_matches"].as_u64().unwrap_or(0);
                let scan = v["total_ms"].as_f64().unwrap_or(0.0);
                self.status = format!("已提交文本 {:?} → {} 处命中，扫描 {:.1} ms", pattern, matches, scan);
                }
            Err(e) => self.status = format!("搜索失败: {}", e),
        }
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn build_report(&self) -> serde_json::Value {
        let b = self.bench.as_ref().unwrap();
        let s = &self.data.stats;
        let ime_lines = std::fs::read_to_string(IME_LOG_PATH)
            .map(|c| c.lines().count())
            .unwrap_or(0);
        json!({
            "timestamp": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
            "framework": "gpui-pre 0.3.14 / DirectX 11 + Arke IME patches (0039, 0063)",
            "stats": {
                "chars": s.chars, "cjk_chars": s.cjk_chars, "lines": s.lines,
                "chapters": s.chapters, "load_ms": s.load_ms, "index_ms": s.index_ms,
                "stats_ms": s.stats_ms
            },
            "virtual_scroll": {
                "steps": 240,
                "frame": summarize(&b.frame_deltas),
                "item_build_ms": summarize(&b.item_build_ms)
            },
            "search": b.search_results.iter().map(|r| {
                let mut c = r.clone();
                if let Some(obj) = c.as_object_mut() { obj.remove("hits"); }
                c
            }).collect::<Vec<_>>(),
            "input_latency": summarize(&b.input_deltas),
            "ime": {
                "handler": "EntityInputHandler + ElementInputHandler",
                "log_path": IME_LOG_PATH,
                "log_lines": ime_lines
            },
            "total_bench_ms": ms(b.started)
        })
    }
}

impl Render for ProbeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let total = self.data.line_starts.len();
        let status = self.status.clone();
        let ime_box = self.ime_box.clone();

        div()
            .size_full()
            .bg(rgb(0xffffff))
            .flex()
            .flex_col()
            .child(
                div()
                    .px_4()
                    .py_2()
                    .bg(rgb(0xeef2ff))
                    .text_size(px(12.))
                    .text_color(rgb(0x1e293b))
                    .font_family(UI_FONT)
                    .child(status),
            )
            .child(
                div()
                    .px_4()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .bg(rgb(0xf8fafc))
                    .border_b_1()
                    .border_color(rgb(0xe2e8f0))
                    .child(ime_box)
                    .child({
                        let btn = div()
                            .px_3()
                            .py_1()
                            .bg(rgb(0x2563eb))
                            .text_color(rgb(0xffffff))
                            .rounded_md()
                            .cursor_pointer()
                            .text_size(px(13.))
                            .child("查找并高亮");
                        btn.on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener::<gpui::MouseDownEvent>(|this, _, window, cx| {
                                let pattern = this.ime_box.read(cx).content.clone();
                                this.apply_search(&pattern, "pcre2", window, cx);
                            }),
                        )
                    }),
            )
            .child(
                uniform_list(
                    "novel",
                    total,
                    cx.processor(|this, range: Range<usize>, _window, _cx| {
                        let t0 = Instant::now();
                        let mut items = Vec::with_capacity(range.len());
                        for i in range {
                            let line = line_text(&this.data.rope, &this.data.line_starts, i);
                            let mut row = div()
                                .id(i)
                                .h(px(24.))
                                .flex()
                                .items_center()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .font_family(UI_FONT)
                                .text_size(px(14.))
                                .child(
                                    div()
                                        .w(px(62.))
                                        .text_right()
                                        .text_size(px(11.))
                                        .text_color(rgb(0x94a3b8))
                                        .child(format!("{}", i + 1)),
                                );
                            if let Some(ranges) = this.data.hits.get(&i) {
                                let mut pos = 0usize;
                                let mut content = div().flex().overflow_hidden();
                                for &(s, e) in ranges {
                                    if s < pos || s >= line.len() {
                                        continue;
                                    }
                                    let ee = e.min(line.len());
                                    if ee <= s || !line.is_char_boundary(s) || !line.is_char_boundary(ee) {
                                        continue;
                                    }
                                    if s > pos {
                                        content = content.child(div().child(line[pos..s].to_string()));
                                    }
                                    content = content.child(
                                        div().bg(rgb(0xfde047)).child(line[s..ee].to_string()),
                                    );
                                    pos = ee;
                                }
                                if pos < line.len() {
                                    content = content.child(div().child(line[pos..].to_string()));
                                }
                                row = row.child(content);
                            } else {
                                row = row.child(line);
                            }
                            items.push(row);
                        }
                        if let Some(b) = this.bench.as_mut() {
                            b.item_build_ms.push(ms(t0));
                        }
                        items
                    }),
                )
                .track_scroll(&self.scroll_handle)
                .flex_1(),
            )
    }
}

fn run_ime_selftest(window: &mut Window, cx: &mut App, ime_box: Entity<ImeSearchBox>) {
    let bounds = Bounds::from_corners(point(px(10.), px(10.)), point(px(470.), px(44.)));
    let mut checks = Vec::new();
    let mut run = |name: &str, ok: bool, detail: serde_json::Value| {
        checks.push(json!({"check": name, "ok": ok, "detail": detail}));
    };

    ime_box.update(cx, |this, cx| {
        let empty = this.bounds_for_range(0..0, bounds, window, cx);
        let ok = empty.as_ref().is_some_and(|b| b.left() == bounds.left() && b.top() == bounds.top() && b.bottom() == bounds.bottom());
        run("empty_box_reports_start_bounds", ok, json!({"bounds": empty.map(|b| format!("{:?}", b))}));

        this.replace_and_mark_text_in_range(None, "zhong", None, window, cx);
        run("composition_preedit", this.marked_range.is_some() && this.content == "zhong",
            json!({"content": this.content, "marked": this.marked_range}));

        let b0 = this.bounds_for_range(0..0, bounds, window, cx);
        let b5 = this.bounds_for_range(5..5, bounds, window, cx);
        let ok2 = b0.is_some() && b5.is_some() && b5.unwrap().left() > b0.unwrap().left();
        run("query_char_position_follows_composition", ok2,
            json!({"start_x": b0.map(|b| b.left().as_f32()), "end_x": b5.map(|b| b.left().as_f32())}));

        this.unmark_text(window, cx);
        run("unmark_text", this.marked_range.is_none(), json!({"content": this.content}));

        this.replace_text_in_range(Some(0..5), "中", window, cx);
        run("commit_text", this.content == "中" && this.marked_range.is_none(), json!({"content": this.content}));

        this.replace_text_in_range(None, "", window, cx);
        run("empty_text_does_not_change_field", this.content == "中", json!({"content": this.content}));
    });

    let all_ok = checks.iter().all(|c| c["ok"].as_bool().unwrap_or(false));
    let report = json!({"all_ok": all_ok, "checks": checks, "ime_log_path": IME_LOG_PATH});
    std::fs::write(SELFTEST_PATH, serde_json::to_string_pretty(&report).unwrap()).ok();
    ime_log(&format!("SELFTEST all_ok={} checks={}", all_ok, checks.len()));
    cx.quit();
}

fn schedule_bench(window: &Window, _cx: &mut App, view: Entity<ProbeView>) {
    window.on_next_frame(move |window, cx| {
        let mut done = false;
        view.update(cx, |this, cx| {
            let bench = this.bench.as_mut().unwrap();
            let now = Instant::now();
            if let Some(last) = bench.last_frame {
                let dt = (now - last).as_secs_f64() * 1000.0;
                match bench.stage {
                    Stage::Scroll => bench.frame_deltas.push(dt),
                    Stage::Input => bench.input_deltas.push(dt),
                    _ => {}
                }
            }
            bench.last_frame = Some(now);

            match bench.stage {
                Stage::Scroll => {
                    let step = bench.step;
                    let total = this.data.line_starts.len();
                    let target = (step * total / 240).min(total - 1);
                    this.scroll_handle
                        .scroll_to_item_strict(target, ScrollStrategy::Top);
                    cx.notify();
                    bench.step += 1;
                    if bench.step >= 240 {
                        bench.stage = Stage::Search;
                        bench.step = 0;
                        bench.last_frame = None;
                    }
                }
                Stage::Search => {
                    let cases = [
                        ("literal:李长乐", "李长乐", "regex"),
                        ("dialog_quotes", "[“\"][^”\"]{2,30}[”\"]", "regex"),
                        ("lookbehind:blank_lines", "(?m)^[ \u{3000}]{2,}$", "pcre2"),
                        ("backref:李长乐", "(李长乐).{0,10}\\1", "pcre2"),
                        ("chapters", "^\\s*第[0-9零一二三四五六七八九十百千万两]+[章回]", "pcre2"),
                    ];
                    for (label, pat, engine) in cases {
                        match this.data.search(pat, engine, 3000) {
                            Ok(mut v) => {
                                if let Some(obj) = v.as_object_mut() {
                                    obj.insert("label".into(), json!(label));
                                    if let Some(hits) = obj.remove("hits") {
                                        let mut map: HashMap<usize, Vec<(usize, usize)>> =
                                            HashMap::new();
                                        if let Some(arr) = hits.as_array() {
                                            for h in arr {
                                                if let (Some(l), Some(s), Some(e)) = (
                                                    h[0].as_u64(),
                                                    h[1].as_u64(),
                                                    h[2].as_u64(),
                                                ) {
                                                    let line = line_text(&this.data.rope, &this.data.line_starts, l as usize);
                                                    let bs = utf16_to_byte(&line, s as usize);
                                                    let be = utf16_to_byte(&line, e as usize);
                                                    map.entry(l as usize).or_default().push((bs, be));
                                                }
                                            }
                                        }
                                        this.data.hits = map;
                                    }
                                }
                                bench.search_results.push(v);
                            }
                            Err(e) => bench.search_results.push(json!({"label": label, "error": e})),
                        }
                    }
                    this.status = format!(
                        "gpui-pre 0.3.14 + Arke IME patches | {} chars | {} lines | search done",
                        this.data.stats.chars,
                        this.data.line_starts.len()
                    );
                    bench.stage = Stage::Input;
                    bench.step = 0;
                    bench.last_frame = None;
                    cx.notify();
                }
                Stage::Input => {
                    let n = bench.step;
                    this.status = format!("GPUI input probe step {} | 李长乐", n);
                    cx.notify();
                    bench.step += 1;
                    if bench.step >= 24 {
                        bench.stage = Stage::Done;
                        done = true;
                    }
                }
                Stage::Done => {}
            }
        });

        if done {
            let report = view.read(cx).build_report();
            std::fs::write(REPORT_PATH, serde_json::to_string_pretty(&report).unwrap()).ok();
            cx.quit();
        } else {
            schedule_bench(window, cx, view);
        }
    });
}

#[cfg(windows)]
fn install_panic_dialog() {
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let msg = format!("{info}\n\nBacktrace:\n{bt}");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(r"D:\Work\Novel\gpui-probe\panic.log")
        {
            let _ = writeln!(f, "=== PANIC {} ===\n{}", SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0), msg);
        }
        let wide: Vec<u16> = format!("gpui-probe 遇到异常，详情已写入 D:\\Work\\Novel\\gpui-probe\\panic.log\n\n{info}\0").encode_utf16().collect();
        let caption: Vec<u16> = "Novel GPUI Probe Error\0".encode_utf16().collect();
        unsafe {
            MessageBoxW(std::ptr::null_mut(), wide.as_ptr(), caption.as_ptr(), 0x00000010 | 0x00000000);
        }
    }));
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: *mut core::ffi::c_void, lp_text: *const u16, lp_caption: *const u16, u_type: u32) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn SetUnhandledExceptionFilter(
        f: Option<extern "system" fn(*mut core::ffi::c_void) -> i32>,
    ) -> Option<extern "system" fn(*mut core::ffi::c_void) -> i32>;
}

#[cfg(windows)]
#[link(name = "ntdll")]
extern "system" {
    fn RtlCaptureStackBackTrace(
        skip: u32,
        count: u32,
        frames: *mut *mut core::ffi::c_void,
        hash: *mut u32,
    ) -> u16;
    fn GetModuleHandleW(lp_module_name: *const u16) -> *mut core::ffi::c_void;
}

#[cfg(windows)]
#[repr(C)]
struct SymbolInfoW {
    size_of_struct: u32,
    type_index: u32,
    reserved: [u64; 2],
    index: u32,
    size: u32,
    mod_base: u64,
    flags: u32,
    _pad0: u32,
    value: u64,
    address: u64,
    register: u32,
    scope: u32,
    tag: u32,
    name_len: u32,
    max_name_len: u32,
    name: [u16; 1024],
}

#[cfg(windows)]
#[repr(C)]
struct ImagehlpLineW64 {
    size_of_struct: u32,
    _pad0: u32,
    key: *mut core::ffi::c_void,
    line_number: u32,
    _pad1: u32,
    file_name: *const u16,
    line_address: u64,
}

#[cfg(windows)]
#[link(name = "dbghelp")]
extern "system" {
    fn SymInitializeW(h_process: *mut core::ffi::c_void, search_path: *const u16, invade: i32) -> i32;
    fn SymSetOptions(options: u32) -> u32;
    fn SymLoadModuleExW(h_process: *mut core::ffi::c_void, h_file: *mut core::ffi::c_void, img_name: *const u16, mod_name: *const u16, base: u64, size: u32, data: *mut core::ffi::c_void, flags: u32) -> u64;
    fn SymFromAddrW(h_process: *mut core::ffi::c_void, addr: u64, disp: *mut u64, info: *mut SymbolInfoW) -> i32;
    fn SymGetLineFromAddrW64(h_process: *mut core::ffi::c_void, addr: u64, disp: *mut u32, line: *mut ImagehlpLineW64) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut core::ffi::c_void;
}

#[cfg(windows)]
fn resolve_addr(hproc: *mut core::ffi::c_void, addr: u64) -> String {
    if addr == 0 { return String::new(); }
    unsafe {
        let mut sym: SymbolInfoW = std::mem::zeroed();
        sym.size_of_struct = 88;
        sym.max_name_len = 1024;
        let mut disp = 0u64;
        let mut out = String::new();
        if SymFromAddrW(hproc, addr, &mut disp, &mut sym) != 0 {
            let nlen = (sym.name_len as usize).min(512);
            let name = String::from_utf16_lossy(&sym.name[..nlen]);
            out.push_str(&format!("{} + 0x{:x}", name, disp));
        } else {
            out.push_str(&format!("0x{:x}", addr));
        }
        let mut line: ImagehlpLineW64 = std::mem::zeroed();
        line.size_of_struct = std::mem::size_of::<ImagehlpLineW64>() as u32;
        let mut ldisp = 0u32;
        if SymGetLineFromAddrW64(hproc, addr, &mut ldisp, &mut line) != 0 && !line.file_name.is_null() {
            let mut len = 0;
            while len < 1024 && *line.file_name.add(len) != 0 { len += 1; }
            let file = String::from_utf16_lossy(std::slice::from_raw_parts(line.file_name, len));
            out.push_str(&format!("  [ {}:{} ]", file, line.line_number));
        }
        out
    }
}

#[cfg(windows)]
fn init_dbghelp() {
    let base = unsafe { GetModuleHandleW(std::ptr::null()) as usize };
    let hproc = unsafe { GetCurrentProcess() };
    unsafe {
        SymSetOptions(0x00000002 | 0x00000010 | 0x80000000);
        SymInitializeW(hproc, std::ptr::null(), 1);
        SymLoadModuleExW(hproc, std::ptr::null_mut(), std::ptr::null(), std::ptr::null_mut(), base as u64, 0, std::ptr::null_mut(), 0);
    }
}

#[cfg(windows)]
extern "system" fn native_crash_filter(info: *mut core::ffi::c_void) -> i32 {
    let base = unsafe { GetModuleHandleW(std::ptr::null()) as usize };
    let hproc = unsafe { GetCurrentProcess() };
    let (code, exc_addr, info0, info1, rip, rsp) = if !info.is_null() {
        unsafe {
            let rec = *(info as *const *const u8);
            let ctx = *((info as *const usize).add(1)) as *const u8;
            if rec.is_null() || ctx.is_null() {
                (0u32, 0usize, 0usize, 0usize, 0usize, 0usize)
            } else {
                (
                    *(rec as *const u32),
                    *(rec.add(16) as *const usize),
                    *(rec.add(32) as *const usize),
                    *(rec.add(40) as *const usize),
                    *(ctx.add(0xf8) as *const usize),
                    *(ctx.add(0x98) as *const usize),
                )
            }
        }
    } else { (0, 0, 0, 0, 0, 0) };
    let mut s = format!("BASE=0x{:x}\nCRASH code=0x{:x} type={} data_addr=0x{:x}\nRIP: 0x{:x}\n", base, code, info0, info1, rip);
    let _ = exc_addr;
    s.push_str("\n--- raw stack resolved frames ---\n");
    if rsp > 0x10000 {
        for i in 0..200usize {
            let v = unsafe { *((rsp as *const usize).add(i)) as u64 };
            if (v as usize) >= base && (v as usize) < base + 0x6000000 {
                s.push_str(&format!("rsp+0x{:03x}: {}\n", i*8, resolve_addr(hproc, v)));
            }
        }
    }
    let mut frames = [std::ptr::null_mut::<core::ffi::c_void>(); 64];
    let n = unsafe { RtlCaptureStackBackTrace(0, 64, frames.as_mut_ptr(), std::ptr::null_mut()) };
    s.push_str("\n--- backtrace ---\n");
    for f in frames.iter().take(n as usize) {
        s.push_str(&format!("{}\n", resolve_addr(hproc, *f as usize as u64)));
    }
    let _ = std::fs::write("native_crash.log", s);
    0
}

fn main() {
    #[cfg(windows)]
    {
        init_dbghelp();
        install_panic_dialog();
        unsafe {
            SetUnhandledExceptionFilter(Some(native_crash_filter));
        }
    }
    application().run(|cx: &mut App| {
        bind_ime_keys(cx);
        let auto_bench = std::env::args().any(|a| a == "--auto-bench");
        let ime_selftest = std::env::args().any(|a| a == "--ime-selftest");
        // Novel-Genius mac port: drive the highlight render path without UI automation.
        let search_pattern = std::env::args()
            .find_map(|a| a.strip_prefix("--search=").map(|s| s.to_string()));
        let bounds = Bounds::centered(None, size(px(1200.), px(820.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Novel GPUI Probe — 中文输入法与性能验证".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                focus: true,
                show: true,
                ..Default::default()
            },
            move |window, cx| {
                let ime_box = cx.new(ImeSearchBox::new);
                let view = cx.new(|cx| ProbeView::new(auto_bench || ime_selftest, ime_box.clone(), window, cx));
                if auto_bench {
                    schedule_bench(window, cx, view.clone());
                } else if ime_selftest {
                    window.on_next_frame(move |window, cx| {
                        run_ime_selftest(window, cx, ime_box);
                    });
                }
                if let Some(pattern) = search_pattern {
                    let view2 = view.clone();
                    window.on_next_frame(move |window, cx| {
                        view2.update(cx, |this, cx| this.apply_search(&pattern, "pcre2", window, cx));
                    });
                }
                view
            },
        )
        .expect("failed to open window");
        cx.activate(true);
    });
}
