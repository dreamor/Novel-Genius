//! 多行软换行文本编辑器（章节正文编辑用）。复用 field.rs 的 IME/UTF16 思路，
//! 用 `shape_text` + `WrappedLine` 做软换行渲染与光标↔坐标映射。本地撤销/重做。

use std::ops::Range;

use gpui::{
    actions, div, fill, font, point, prelude::*, px, relative, rgb, App, Bounds, ClipboardItem,
    ContentMask, Context, CursorStyle, DispatchPhase, Element, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Render, ScrollHandle, Style, TextAlign, TextRun,
    UTF16Selection, Window, WrappedLine,
};

const KEY_CONTEXT: &str = "NovelEditor";
const FONT_SIZE: f32 = 15.0;
const LINE_HEIGHT: f32 = 26.0;
const COLOR_TEXT: u32 = 0x22302c;
const COLOR_SELECTION: u32 = 0xd6e9e3;
const COLOR_CARET: u32 = 0x167769;
const MAX_UNDO: usize = 200;

#[cfg(target_os = "macos")]
const UI_FONT: &str = "PingFang SC";
#[cfg(not(target_os = "macos"))]
const UI_FONT: &str = "Microsoft YaHei";

actions!(
    novel_editor,
    [
        Backspace,
        Delete,
        Enter,
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
        Cancel
    ]
);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("enter", Enter, ctx),
        KeyBinding::new("left", MoveLeft, ctx),
        KeyBinding::new("right", MoveRight, ctx),
        KeyBinding::new("up", MoveUp, ctx),
        KeyBinding::new("down", MoveDown, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new("escape", Cancel, ctx),
        KeyBinding::new("cmd-z", Undo, Some("NovelEditor && macos")),
        KeyBinding::new("cmd-shift-z", Redo, Some("NovelEditor && macos")),
        KeyBinding::new("cmd-a", SelectAll, ctx),
        KeyBinding::new("cmd-c", Copy, ctx),
        KeyBinding::new("cmd-x", Cut, ctx),
        KeyBinding::new("cmd-v", Paste, ctx),
        KeyBinding::new("ctrl-z", Undo, Some("NovelEditor && !macos")),
        KeyBinding::new("ctrl-shift-z", Redo, Some("NovelEditor && !macos")),
        KeyBinding::new("ctrl-a", SelectAll, Some("NovelEditor && !macos")),
        KeyBinding::new("ctrl-c", Copy, Some("NovelEditor && !macos")),
        KeyBinding::new("ctrl-x", Cut, Some("NovelEditor && !macos")),
        KeyBinding::new("ctrl-v", Paste, Some("NovelEditor && !macos")),
    ]);
}

fn utf16_to_byte(s: &str, u: usize) -> usize {
    let mut n = 0;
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
fn prev_char(s: &str, p: usize) -> usize {
    let b = floor_boundary(s, p);
    if b == 0 {
        0
    } else {
        floor_boundary(s, b - 1)
    }
}
fn next_char(s: &str, p: usize) -> usize {
    let b = ceil_boundary(s, p);
    if b >= s.len() {
        s.len()
    } else {
        ceil_boundary(s, b + 1)
    }
}

pub struct MultiEditor {
    content: String,
    selected_range: Range<usize>,
    marked_range: Option<Range<usize>>,
    focus_handle: FocusHandle,
    pub scroll: ScrollHandle,
    undo: Vec<String>,
    redo: Vec<String>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    pub wrap_width: Pixels,
    /// 每次内容变化递增，供外部 observe 判断。
    pub revision: u64,
}

impl MultiEditor {
    pub fn new(text: String, cx: &mut Context<Self>) -> Self {
        let len = text.len();
        Self {
            content: text,
            selected_range: len..len,
            marked_range: None,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_bounds: None,
            is_selecting: false,
            wrap_width: px(600.),
            revision: 0,
        }
    }
    pub fn value(&self) -> &str {
        &self.content
    }
    pub fn composing(&self) -> bool {
        self.marked_range.is_some()
    }

    /// 每次绑定都重置草稿历史；同文的两章也不能共用撤销记录。
    pub fn set_value(&mut self, text: String, cx: &mut Context<Self>) {
        self.scroll = ScrollHandle::new();
        self.content = text;
        self.marked_range = None;
        let len = self.content.len();
        self.selected_range = len..len;
        self.undo.clear();
        self.redo.clear();
        self.revision += 1;
        cx.notify();
    }
    fn push_undo(&mut self) {
        self.undo.push(self.content.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revision += 1;
        window.notify_text_input_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        cx.notify();
    }
    fn selection_bounds(&self) -> Range<usize> {
        if self.selected_range.start <= self.selected_range.end {
            self.selected_range.clone()
        } else {
            self.selected_range.end..self.selected_range.start
        }
    }
    /// 物理行起始字节偏移。
    fn line_starts(&self) -> Vec<usize> {
        let mut v = vec![0usize];
        for (i, b) in self.content.bytes().enumerate() {
            if b == b'\n' {
                v.push(i + 1);
            }
        }
        v
    }
    fn line_of(&self, byte: usize) -> (usize, usize) {
        let starts = self.line_starts();
        let mut li = 0;
        for (i, &s) in starts.iter().enumerate() {
            if s <= byte {
                li = i;
            } else {
                break;
            }
        }
        (li, byte - starts[li])
    }
    fn line_end(&self, li: usize) -> usize {
        let starts = self.line_starts();
        let s = starts[li];
        let e = if li + 1 < starts.len() {
            starts[li + 1] - 1
        } else {
            self.content.len()
        };
        e.max(s)
    }
    fn move_caret(&mut self, t: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        if extend {
            self.selected_range.end = t;
        } else {
            self.selected_range = t..t;
        }
        self.changed(window, cx);
    }
    fn vertical(&mut self, down: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let caret = self.selected_range.end;
        let (li, _local) = self.line_of(caret);
        let col = self.content[self.line_starts()[li]..caret].chars().count();
        let target_li = if down { li + 1 } else { li.saturating_sub(1) };
        let starts = self.line_starts();
        if target_li >= starts.len() {
            return;
        }
        if !down && li == 0 {
            return;
        }
        let ls = starts[target_li];
        let le = self.line_end(target_li);
        let mut byte = ls;
        for _ in 0..col {
            if byte >= le {
                break;
            }
            byte = next_char(&self.content, byte);
        }
        self.move_caret(byte.min(le), extend, window, cx);
    }
    fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.push_undo();
        let r = self.selection_bounds();
        self.content.replace_range(r.clone(), text);
        let c = r.start + text.len();
        self.selected_range = c..c;
        self.marked_range = None;
        self.changed(window, cx);
    }
    fn delete_sel_or(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        self.push_undo();
        let r = self.selection_bounds();
        if r.start != r.end {
            self.content.replace_range(r.clone(), "");
            self.selected_range = r.start..r.start;
        } else if forward {
            let s = self.selected_range.end.min(self.content.len());
            let e = next_char(&self.content, s);
            self.content.replace_range(s..e, "");
            self.selected_range = s..s;
        } else if self.selected_range.end > 0 {
            let e = self.selected_range.end.min(self.content.len());
            let s = prev_char(&self.content, e);
            self.content.replace_range(s..e, "");
            self.selected_range = s..s;
        }
        self.changed(window, cx);
    }
    fn on_backspace(&mut self, _: &Backspace, w: &mut Window, cx: &mut Context<Self>) {
        self.delete_sel_or(false, w, cx);
    }
    fn on_delete(&mut self, _: &Delete, w: &mut Window, cx: &mut Context<Self>) {
        self.delete_sel_or(true, w, cx);
    }
    fn on_enter(&mut self, _: &Enter, w: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_none() {
            self.insert("\n", w, cx);
        }
    }
    fn on_left(&mut self, _: &MoveLeft, w: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        let t = if self.selected_range.start != self.selected_range.end {
            self.selection_bounds().start
        } else {
            prev_char(&self.content, self.selected_range.end)
        };
        self.move_caret(t, false, w, cx);
    }
    fn on_right(&mut self, _: &MoveRight, w: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        let t = if self.selected_range.start != self.selected_range.end {
            self.selection_bounds().end
        } else {
            next_char(&self.content, self.selected_range.end)
        };
        self.move_caret(t, false, w, cx);
    }
    fn on_up(&mut self, _: &MoveUp, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(false, false, w, cx);
    }
    fn on_down(&mut self, _: &MoveDown, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(true, false, w, cx);
    }
    fn on_sel_left(&mut self, _: &SelectLeft, w: &mut Window, cx: &mut Context<Self>) {
        let t = prev_char(&self.content, self.selected_range.end);
        self.move_caret(t, true, w, cx);
    }
    fn on_sel_right(&mut self, _: &SelectRight, w: &mut Window, cx: &mut Context<Self>) {
        let t = next_char(&self.content, self.selected_range.end);
        self.move_caret(t, true, w, cx);
    }
    fn on_sel_up(&mut self, _: &SelectUp, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(false, true, w, cx);
    }
    fn on_sel_down(&mut self, _: &SelectDown, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(true, true, w, cx);
    }
    fn on_home(&mut self, _: &Home, w: &mut Window, cx: &mut Context<Self>) {
        let (li, _) = self.line_of(self.selected_range.end);
        let t = self.line_starts()[li];
        self.move_caret(t, false, w, cx);
    }
    fn on_end(&mut self, _: &End, w: &mut Window, cx: &mut Context<Self>) {
        let (li, _) = self.line_of(self.selected_range.end);
        let t = self.line_end(li);
        self.move_caret(t, false, w, cx);
    }
    fn on_sel_home(&mut self, _: &SelectHome, w: &mut Window, cx: &mut Context<Self>) {
        let (li, _) = self.line_of(self.selected_range.end);
        let t = self.line_starts()[li];
        self.move_caret(t, true, w, cx);
    }
    fn on_sel_end(&mut self, _: &SelectEnd, w: &mut Window, cx: &mut Context<Self>) {
        let (li, _) = self.line_of(self.selected_range.end);
        let t = self.line_end(li);
        self.move_caret(t, true, w, cx);
    }
    fn on_sel_all(&mut self, _: &SelectAll, w: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.changed(w, cx);
    }
    fn selected_string(&self) -> String {
        self.content
            .get(self.selection_bounds())
            .unwrap_or("")
            .to_string()
    }
    fn on_copy(&mut self, _: &Copy, _w: &mut Window, cx: &mut Context<Self>) {
        let s = self.selected_string();
        if !s.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(s));
        }
    }
    fn on_cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        let s = self.selected_string();
        if !s.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(s));
            self.push_undo();
            let r = self.selection_bounds();
            self.content.replace_range(r.clone(), "");
            self.selected_range = r.start..r.start;
            self.changed(w, cx);
        }
    }
    fn on_paste(&mut self, _: &Paste, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.insert(&t, w, cx);
        }
    }
    fn on_undo(&mut self, _: &Undo, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(self.content.clone());
            self.content = prev;
            let l = self.content.len();
            self.selected_range = l..l;
            self.marked_range = None;
            self.changed(w, cx);
        }
    }
    fn on_redo(&mut self, _: &Redo, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.content.clone());
            self.content = next;
            let l = self.content.len();
            self.selected_range = l..l;
            self.marked_range = None;
            self.changed(w, cx);
        }
    }
    fn on_cancel(&mut self, _: &Cancel, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self.marked_range.clone() {
            self.content.replace_range(m.clone(), "");
            self.selected_range = m.start..m.start;
            self.marked_range = None;
            self.changed(w, cx);
        } else {
            self.selected_range = self.selected_range.end..self.selected_range.end;
            cx.notify();
        }
    }
    fn byte_for_point(
        &self,
        pos: gpui::Point<Pixels>,
        lines: &[WrappedLine],
        bounds: Bounds<Pixels>,
    ) -> usize {
        let starts = self.line_starts();
        let mut y = bounds.top();
        for (i, wl) in lines.iter().enumerate() {
            let h = px(LINE_HEIGHT) * (wl.wrap_boundaries.len() as f32 + 1.0);
            if pos.y < y + h || i == lines.len() - 1 {
                let local = point(pos.x - bounds.left(), pos.y - y);
                let idx = wl
                    .closest_index_for_position(local, px(LINE_HEIGHT))
                    .unwrap_or_else(|e| e);
                return (starts[i] + idx).min(self.content.len());
            }
            y += h;
        }
        self.content.len()
    }
    fn on_mouse_down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus_handle, cx);
        self.marked_range = None;
        let lines = self.shape(w);
        let Some(b) = self.last_bounds else {
            return;
        };
        let byte = self.byte_for_point(e.position, &lines, b);
        if e.modifiers.shift {
            self.selected_range.end = byte;
        } else {
            self.selected_range = byte..byte;
        }
        self.is_selecting = true;
        self.changed(w, cx);
    }
    fn shape(&self, w: &mut Window) -> Vec<WrappedLine> {
        let run = TextRun {
            len: self.content.len().max(1),
            font: font(UI_FONT),
            color: rgb(COLOR_TEXT).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = if self.content.is_empty() {
            " ".to_string()
        } else {
            self.content.clone()
        };
        let run = TextRun {
            len: text.len(),
            ..run
        };
        w.text_system()
            .shape_text(
                text.into(),
                px(FONT_SIZE),
                &[run],
                Some(self.wrap_width),
                None,
            )
            .map(|v| v.into_vec())
            .unwrap_or_default()
    }
}

impl Focusable for MultiEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for MultiEditor {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        adj: &mut Option<Range<usize>>,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let s = utf16_to_byte(&self.content, r.start);
        let e = utf16_to_byte(&self.content, r.end);
        adj.replace(byte_to_utf16(&self.content, s)..byte_to_utf16(&self.content, e));
        Some(self.content[s..e].to_string())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let r = self.selection_bounds();
        Some(UTF16Selection {
            range: byte_to_utf16(&self.content, r.start)..byte_to_utf16(&self.content, r.end),
            reversed: self.selected_range.end < self.selected_range.start,
        })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        self.selected_range =
            utf16_to_byte(&self.content, r.start)..utf16_to_byte(&self.content, r.end);
        self.changed(w, cx);
    }
    fn text_length_utf16(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }
    fn marked_text_range(&self, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|r| byte_to_utf16(&self.content, r.start)..byte_to_utf16(&self.content, r.end))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        self.changed(w, cx);
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = r
            .map(|r| utf16_to_byte(&self.content, r.start)..utf16_to_byte(&self.content, r.end))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_bounds());
        if text.is_empty() && range.is_empty() && self.marked_range.is_none() {
            return;
        }
        self.push_undo();
        self.content.replace_range(range.clone(), text);
        let c = range.start + text.len();
        self.selected_range = c..c;
        self.marked_range = None;
        self.changed(w, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        new_text: &str,
        new_sel: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = r
            .map(|r| utf16_to_byte(&self.content, r.start)..utf16_to_byte(&self.content, r.end))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_bounds());
        self.content.replace_range(range.clone(), new_text);
        self.marked_range = if new_text.is_empty() {
            None
        } else {
            Some(range.start..range.start + new_text.len())
        };
        let base = byte_to_utf16(&self.content, range.start);
        self.selected_range = match new_sel {
            Some(r) => {
                utf16_to_byte(&self.content, base + r.start)
                    ..utf16_to_byte(&self.content, base + r.end)
            }
            None => {
                let c = range.start + new_text.len();
                c..c
            }
        };
        self.changed(w, cx);
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        bounds: Bounds<Pixels>,
        w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let lines = self.shape(w);
        let b = utf16_to_byte(&self.content, r.start);
        let (li, local) = self.line_of(b);
        let starts = self.line_starts();
        let mut y = bounds.top();
        for (i, wl) in lines.iter().enumerate() {
            if i == li {
                let p = wl
                    .position_for_index(local.min(wl.len()), px(LINE_HEIGHT))
                    .unwrap_or(point(px(0.), px(0.)));
                return Some(Bounds::from_corners(
                    point(bounds.left() + p.x, y + p.y),
                    point(bounds.left() + p.x + px(2.), y + p.y + px(LINE_HEIGHT)),
                ));
            }
            y += px(LINE_HEIGHT) * (wl.wrap_boundaries.len() as f32 + 1.0);
        }
        let _ = starts;
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        p: gpui::Point<Pixels>,
        w: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let lines = self.shape(w);
        let b = self.last_bounds?;
        Some(byte_to_utf16(
            &self.content,
            self.byte_for_point(p, &lines, b),
        ))
    }
}

struct EditorPrepaint {
    lines: Vec<WrappedLine>,
    bounds: Bounds<Pixels>,
}
struct EditorElement {
    input: Entity<MultiEditor>,
    focus_handle: FocusHandle,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPrepaint;
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _i: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let lines = self.input.read(cx).shape(window);
        let h: f32 = lines
            .iter()
            .map(|wl| LINE_HEIGHT * (wl.wrap_boundaries.len() as f32 + 1.0))
            .sum();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = px(h.max(LINE_HEIGHT)).into();
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _i: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _s: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> EditorPrepaint {
        self.input.update(cx, |this, _| {
            this.last_bounds = Some(bounds);
            this.wrap_width = bounds.size.width;
        });
        let lines = self.input.read(cx).shape(window);
        EditorPrepaint { lines, bounds }
    }
    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _i: Option<&gpui::InspectorElementId>,
        _b: Bounds<Pixels>,
        _s: &mut (),
        p: &mut EditorPrepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.focus_handle.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(p.bounds, self.input.clone()),
            cx,
        );
        if self.input.read(cx).is_selecting {
            let input = self.input.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    if e.pressed_button == Some(MouseButton::Left) {
                        input.update(cx, |this, cx| {
                            let lines = this.shape(window);
                            if let Some(b) = this.last_bounds {
                                let byte = this.byte_for_point(e.position, &lines, b);
                                this.selected_range.end = byte;
                                window.notify_text_selection_changed(&this.focus_handle);
                                cx.notify();
                            }
                        });
                    } else {
                        input.update(cx, |this, _| this.is_selecting = false);
                    }
                }
            });
        }
        let (sel, caret, focused, marked) = {
            let inp = self.input.read(cx);
            (
                inp.selection_bounds(),
                inp.selected_range.end.min(inp.content.len()),
                inp.focus_handle.is_focused(window),
                inp.marked_range.clone(),
            )
        };
        let bounds = p.bounds;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let mut y = bounds.top();
            let starts = self.input.read(cx).line_starts();
            for (i, wl) in p.lines.iter().enumerate() {
                let lh = px(LINE_HEIGHT);
                let segs = wl.wrap_boundaries.len() + 1;
                let line_h = lh * segs as f32;
                let ls = starts[i];
                let le = ls + wl.len();
                // 选区高亮：按软换行段绘制，仅用公开的 position_for_index。
                if sel.start != sel.end && sel.end > ls && sel.start < le {
                    let a = sel.start.max(ls) - ls;
                    let b = sel.end.min(le) - ls;
                    if let (Some(pa), Some(pb)) =
                        (wl.position_for_index(a, lh), wl.position_for_index(b, lh))
                    {
                        let seg_a = (pa.y / lh) as usize;
                        let seg_b = (pb.y / lh) as usize;
                        let right = bounds.size.width;
                        for seg in seg_a..=seg_b {
                            let x0 = if seg == seg_a { pa.x } else { px(0.) };
                            let x1 = if seg == seg_b { pb.x } else { right };
                            if x1 > x0 {
                                let sy = y + lh * seg as f32;
                                window.paint_quad(fill(
                                    Bounds::from_corners(
                                        point(bounds.left() + x0, sy + px(1.)),
                                        point(bounds.left() + x1, sy + lh - px(1.)),
                                    ),
                                    rgb(COLOR_SELECTION),
                                ));
                            }
                        }
                    }
                }
                let _ = wl.paint(
                    point(bounds.left(), y),
                    lh,
                    TextAlign::Left,
                    Some(bounds),
                    window,
                    cx,
                );
                // 光标
                if focused && caret >= ls && caret <= le {
                    if let Some(cp) = wl.position_for_index(caret - ls, lh) {
                        window.paint_quad(fill(
                            Bounds::from_corners(
                                point(bounds.left() + cp.x, y + cp.y + px(2.)),
                                point(bounds.left() + cp.x + px(1.5), y + cp.y + lh - px(2.)),
                            ),
                            rgb(COLOR_CARET),
                        ));
                    }
                }
                let _ = marked;
                y += line_h;
            }
        });
    }
}

impl Render for MultiEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus_handle.clone();
        div()
            .id("multi-editor")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .cursor(CursorStyle::IBeam)
            .font_family(UI_FONT)
            .text_size(px(FONT_SIZE))
            .track_focus(&focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_enter))
            .on_action(cx.listener(Self::on_left))
            .on_action(cx.listener(Self::on_right))
            .on_action(cx.listener(Self::on_up))
            .on_action(cx.listener(Self::on_down))
            .on_action(cx.listener(Self::on_sel_left))
            .on_action(cx.listener(Self::on_sel_right))
            .on_action(cx.listener(Self::on_sel_up))
            .on_action(cx.listener(Self::on_sel_down))
            .on_action(cx.listener(Self::on_home))
            .on_action(cx.listener(Self::on_end))
            .on_action(cx.listener(Self::on_sel_home))
            .on_action(cx.listener(Self::on_sel_end))
            .on_action(cx.listener(Self::on_sel_all))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .child(EditorElement {
                input: cx.entity(),
                focus_handle: self.focus_handle.clone(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf16_boundary_helpers() {
        let s = "甲a乙";
        assert_eq!(utf16_to_byte(s, 1), 3);
        assert_eq!(byte_to_utf16(s, 3), 1);
        assert_eq!(prev_char(s, 4), 3);
        assert_eq!(next_char(s, 0), 3);
    }
}
