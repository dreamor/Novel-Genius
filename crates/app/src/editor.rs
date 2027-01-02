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

#[cfg(test)]
use gpui::TestAppContext;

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
    ]);
    // 按目标平台编译期注册修饰键（参照 field.rs）：不依赖运行时 os 上下文属性，
    // 避免编辑器上下文无 os 属性时 Cmd+Z 无法解析为 Undo（R12 P1-06）。
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-z", Undo, ctx),
        KeyBinding::new("cmd-shift-z", Redo, ctx),
        KeyBinding::new("cmd-a", SelectAll, ctx),
        KeyBinding::new("cmd-c", Copy, ctx),
        KeyBinding::new("cmd-x", Cut, ctx),
        KeyBinding::new("cmd-v", Paste, ctx),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-z", Undo, ctx),
        KeyBinding::new("ctrl-shift-z", Redo, ctx),
        KeyBinding::new("ctrl-a", SelectAll, ctx),
        KeyBinding::new("ctrl-c", Copy, ctx),
        KeyBinding::new("ctrl-x", Cut, ctx),
        KeyBinding::new("ctrl-v", Paste, ctx),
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

/// 选区规范化（start 为锚点，end 为光标；反向选择时交换）。
fn ordered(r: &Range<usize>) -> Range<usize> {
    if r.start <= r.end {
        r.clone()
    } else {
        r.end..r.start
    }
}

/// 输入法组字的纯状态机（无窗口依赖，可无头单测）。与 field.rs 同一保护语义：
/// 组字前快照完整文本与选区；取消/失焦恢复快照，绝不丢失被组字覆盖的原文；
/// 上屏把整段组字记为一次撤销（快照回到组字前）。
pub(crate) struct ImeEdit<'a> {
    pub content: &'a mut String,
    pub selected: &'a mut Range<usize>,
    pub marked: &'a mut Option<Range<usize>>,
    pub before: &'a mut Option<(String, Range<usize>)>,
}

impl ImeEdit<'_> {
    fn resolve_range(&self, r: Option<Range<usize>>) -> Range<usize> {
        r.map(|r| utf16_to_byte(self.content, r.start)..utf16_to_byte(self.content, r.end))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| ordered(self.selected))
    }
    /// 写入/更新组字文本。空文本视为取消组字并恢复快照。
    pub fn mark(&mut self, r: Option<Range<usize>>, new_text: &str, new_sel: Option<Range<usize>>) {
        let range = self.resolve_range(r);
        if new_text.is_empty() {
            self.cancel();
            return;
        }
        if self.before.is_none() {
            *self.before = Some((self.content.clone(), self.selected.clone()));
        }
        self.content.replace_range(range.clone(), new_text);
        *self.marked = Some(range.start..range.start + new_text.len());
        let base = byte_to_utf16(self.content, range.start);
        *self.selected = match new_sel {
            Some(r) => {
                utf16_to_byte(self.content, base + r.start)
                    ..utf16_to_byte(self.content, base + r.end)
            }
            None => {
                let c = range.start + new_text.len();
                c..c
            }
        };
    }
    /// 取消组字：恢复组字前的完整文本与选区。返回是否发生了恢复。
    pub fn cancel(&mut self) -> bool {
        match self.before.take() {
            Some((content, selection)) => {
                *self.content = content;
                *self.selected = selection;
                *self.marked = None;
                true
            }
            None => {
                // 无快照时至少移除组字文本，不把拼音留在正文里。
                if let Some(m) = self.marked.take() {
                    self.content.replace_range(m.clone(), "");
                    *self.selected = m.start..m.start;
                    true
                } else {
                    false
                }
            }
        }
    }
    /// 组字确认（unmark）：保留已上屏文本，丢弃快照。
    pub fn unmark(&mut self) {
        *self.before = None;
        *self.marked = None;
    }
    /// 上屏/粘贴替换。返回应记入撤销栈的快照：组字上屏回到组字前状态，
    /// 整段组字只占一次撤销；普通输入回到替换前状态。无实际修改返回 None。
    pub fn commit(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
    ) -> Option<(String, Range<usize>)> {
        let range = self.resolve_range(r);
        if text.is_empty() && range.is_empty() && self.marked.is_none() {
            return None;
        }
        let snapshot = match self.before.take() {
            Some(s) => s,
            None => (self.content.clone(), self.selected.clone()),
        };
        self.content.replace_range(range.clone(), text);
        let c = range.start + text.len();
        *self.selected = c..c;
        *self.marked = None;
        Some(snapshot)
    }
}

/// NG-119：shaped 行缓存键与条目（内容修订 + 换行宽度；`WrappedLine` 不可
/// 克隆故用 Arc 共享）。
type ShapedCache = Option<(u64, Pixels, std::sync::Arc<Vec<WrappedLine>>)>;

pub struct MultiEditor {
    content: String,
    selected_range: Range<usize>,
    marked_range: Option<Range<usize>>,
    /// 组字前的完整文本与选区快照；取消/失焦时恢复，绝不丢失被覆盖的原文。
    before_mark: Option<(String, Range<usize>)>,
    blur: Option<gpui::Subscription>,
    focus_handle: FocusHandle,
    pub scroll: ScrollHandle,
    /// 撤销/重做快照含光标选区，恢复文本的同时回到原编辑位置。
    undo: Vec<(String, Range<usize>)>,
    redo: Vec<(String, Range<usize>)>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    pub wrap_width: Pixels,
    /// 每次内容变化递增，供外部 observe 判断。
    pub revision: u64,
    /// NG-119：shaped 行缓存（内容修订 + 换行宽度键控）——同帧的 paint、
    /// 光标定位与鼠标事件多次 shape 复用同一份 Arc 行集。
    shaped_cache: std::cell::RefCell<ShapedCache>,
    /// NG-119：待光标跟随标志——内容变更（键入/选区替换）置位，下一帧
    /// prepaint 在边界与行高重算后滚动到光标，set_offset 不被旧内容高度钳回。
    scroll_pending: bool,
    /// NG-119：实际重排版次数（缓存未命中），供缓存失效回归测试。
    #[cfg(test)]
    shape_misses: std::cell::Cell<usize>,
}

impl MultiEditor {
    pub fn new(text: String, cx: &mut Context<Self>) -> Self {
        let len = text.len();
        Self {
            content: text,
            selected_range: len..len,
            marked_range: None,
            before_mark: None,
            blur: None,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_bounds: None,
            is_selecting: false,
            wrap_width: px(600.),
            revision: 0,
            shaped_cache: std::cell::RefCell::new(None),
            scroll_pending: false,
            #[cfg(test)]
            shape_misses: std::cell::Cell::new(0),
        }
    }
    pub fn value(&self) -> &str {
        &self.content
    }
    /// 当前光标字节偏移（正文 LF 规范坐标），供「在光标处拆章」等定位操作。
    pub fn caret(&self) -> usize {
        self.selected_range.end.min(self.content.len())
    }
    pub fn composing(&self) -> bool {
        self.marked_range.is_some()
    }

    /// 每次绑定都重置草稿历史；同文的两章也不能共用撤销记录。
    pub fn set_value(&mut self, text: String, cx: &mut Context<Self>) {
        self.scroll = ScrollHandle::new();
        self.content = text;
        self.marked_range = None;
        self.before_mark = None;
        let len = self.content.len();
        self.selected_range = len..len;
        self.undo.clear();
        self.redo.clear();
        self.revision += 1;
        cx.notify();
    }
    /// 记录一次撤销快照（文本 + 选区），并清空重做栈。
    fn remember(&mut self, snapshot: (String, Range<usize>)) {
        self.undo.push(snapshot);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    fn push_undo(&mut self) {
        self.remember((self.content.clone(), self.selected_range.clone()));
    }
    fn ime(&mut self) -> ImeEdit<'_> {
        ImeEdit {
            content: &mut self.content,
            selected: &mut self.selected_range,
            marked: &mut self.marked_range,
            before: &mut self.before_mark,
        }
    }
    /// 取消组字并恢复组字前快照（Esc、失焦、IME 清空组字共用）。
    fn cancel_mark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ime().cancel() {
            self.changed(window, cx);
        }
    }
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revision += 1;
        // NG-119：光标跟随延迟到下一帧 prepaint（边界与行高重算后）执行，
        // 不再在布局重算前 set_offset 被旧内容高度钳回。
        self.scroll_pending = true;
        window.notify_text_input_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        cx.notify();
    }
    fn selection_bounds(&self) -> Range<usize> {
        ordered(&self.selected_range)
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
        // 按软换行后的视觉行移动：长段落自动折行时逐视觉行上下，而不是整段跳跃。
        let caret = self.selected_range.end.min(self.content.len());
        let lines = self.shape(window);
        let starts = self.line_starts();
        let (li, local) = self.line_of(caret);
        let lh = px(LINE_HEIGHT);
        let Some(wl) = lines.get(li) else {
            return;
        };
        let pos = wl
            .position_for_index(local.min(wl.len()), lh)
            .unwrap_or(point(px(0.), px(0.)));
        let seg = (pos.y / lh) as usize;
        let segs = wl.wrap_boundaries.len() + 1;
        let target_x = pos.x;
        let (target_li, target_y) = if down {
            if seg + 1 < segs {
                (li, lh * (seg + 1) as f32 + px(1.))
            } else if li + 1 < lines.len() {
                (li + 1, px(1.))
            } else {
                return;
            }
        } else if seg > 0 {
            (li, lh * (seg - 1) as f32 + px(1.))
        } else if li > 0 {
            let prev_segs = lines[li - 1].wrap_boundaries.len() + 1;
            (li - 1, lh * (prev_segs - 1) as f32 + px(1.))
        } else {
            return;
        };
        let idx = lines[target_li]
            .closest_index_for_position(point(target_x, target_y), lh)
            .unwrap_or_else(|e| e);
        let byte = (starts[target_li] + idx).min(self.content.len());
        self.move_caret(byte, extend, window, cx);
    }
    /// 光标跟随滚动：光标移出可视区时调整滚动偏移，避免盲打。
    /// NG-128（二轮）：光标目标滚动偏移（纯计算）——供 prepaint 在边界与行高
    /// 重算后执行。视口高度与滚动范围取自 ScrollHandle（编辑器元素的布局高度
    /// 是**全文高度**，不是视口）；GPUI 纵向偏移语义为 `[-max_offset, 0]`。
    fn caret_scroll_target(&self, lines: &[WrappedLine]) -> Option<gpui::Point<Pixels>> {
        let viewport_h = self.scroll.bounds().size.height;
        if viewport_h <= px(0.) {
            // 首帧前无可用视口（bounds 未布局），交由下一帧处理。
            return None;
        }
        let caret = self.selected_range.end.min(self.content.len());
        let (li, local) = self.line_of(caret);
        let lh = px(LINE_HEIGHT);
        let mut y = px(0.);
        for (i, wl) in lines.iter().enumerate() {
            if i == li {
                if let Some(p) = wl.position_for_index(local.min(wl.len()), lh) {
                    y += p.y;
                }
                break;
            }
            y += lh * (wl.wrap_boundaries.len() as f32 + 1.0);
        }
        // 光标在视口内的内容坐标区间 [offset.y, offset.y + viewport_h]。
        let offset = self.scroll.offset();
        let max = self.scroll.max_offset().y;
        let margin = lh;
        let target = if y + offset.y < px(0.) {
            // 光标在视口上方：滚到光标行（留上边距）。
            -(y - margin)
        } else if y + lh + offset.y > viewport_h {
            // 光标在视口下方：滚到光标行贴底（留下边距）。
            -(y + lh + margin - viewport_h)
        } else {
            return None;
        };
        Some(gpui::point(px(0.), target.clamp(-max, px(0.))))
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
        let r = self.selection_bounds();
        let (s, e) = if r.start != r.end {
            (r.start, r.end)
        } else if forward {
            let s = self.selected_range.end.min(self.content.len());
            (s, next_char(&self.content, s))
        } else if self.selected_range.end > 0 {
            let e = self.selected_range.end.min(self.content.len());
            (prev_char(&self.content, e), e)
        } else {
            return;
        };
        // 无效删除（无选区且已在边界）不改文本，也不清空重做历史。
        if s == e {
            return;
        }
        self.push_undo();
        self.content.replace_range(s..e, "");
        self.selected_range = s..s;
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
    /// 当前选中文本（供「选区内替换」）。
    pub fn selection_text(&self) -> String {
        self.selected_string()
    }
    /// 当前选区的字节区间（已排序）。供「选区内替换」按整章草稿全文坐标
    /// 做结构保护（NG-109）。
    pub fn selection_range(&self) -> Range<usize> {
        self.selection_bounds()
    }
    /// 程序化设置选区（测试与定位用）：钳制到内容长度与字符边界，不改内容。
    #[cfg(test)]
    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let len = self.content.len();
        let (start, end) = if range.start <= range.end {
            (range.start, range.end)
        } else {
            (range.end, range.start)
        };
        let s = floor_boundary(&self.content, start.min(len));
        let e = floor_boundary(&self.content, end.min(len));
        self.selected_range = s..e;
        cx.notify();
    }
    /// 草稿撤销（程序化/测试路径，与 Cmd+Z 同一实现）。
    #[cfg(test)]
    pub fn undo(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.on_undo(&Undo, w, cx);
    }
    /// 用给定文本替换当前选区（一次撤销快照）。供「选区内替换」按钮调用。
    /// NG-119：无窗口上下文——置位待滚动标志，下一帧 prepaint 在行高重算后
    /// 滚动到光标（与键入同一跟随语义）。
    pub fn replace_selection_with(&mut self, text: &str, cx: &mut Context<Self>) {
        let r = self.selection_bounds();
        self.push_undo();
        self.content.replace_range(r.clone(), text);
        let c = r.start + text.len();
        self.selected_range = c..c;
        self.marked_range = None;
        self.before_mark = None;
        self.revision += 1;
        self.scroll_pending = true;
        cx.notify();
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
            // 粘贴走上屏通道：组字中粘贴同样整段记为一次撤销。
            if let Some(snapshot) = self.ime().commit(None, &t) {
                self.remember(snapshot);
                self.changed(w, cx);
            }
        }
    }
    fn on_undo(&mut self, _: &Undo, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((content, selection)) = self.undo.pop() {
            self.redo
                .push((self.content.clone(), self.selected_range.clone()));
            self.restore_snapshot(content, selection);
            self.changed(w, cx);
        }
    }
    fn on_redo(&mut self, _: &Redo, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((content, selection)) = self.redo.pop() {
            self.undo
                .push((self.content.clone(), self.selected_range.clone()));
            self.restore_snapshot(content, selection);
            self.changed(w, cx);
        }
    }
    /// 恢复快照文本与光标选区（钳制到字符边界），不再跳到章末。
    fn restore_snapshot(&mut self, content: String, selection: Range<usize>) {
        self.content = content;
        let len = self.content.len();
        let s = floor_boundary(&self.content, selection.start.min(len));
        let e = floor_boundary(&self.content, selection.end.min(len));
        self.selected_range = s..e;
        self.marked_range = None;
        self.before_mark = None;
    }
    fn on_cancel(&mut self, _: &Cancel, w: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            self.cancel_mark(w, cx);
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
        // 组字期间 IME 拥有文本控制权；点击不中断组字（与单行输入框一致）。
        if self.marked_range.is_some() {
            return;
        }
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
    fn shape(&self, w: &mut Window) -> std::sync::Arc<Vec<WrappedLine>> {
        // NG-119：键控缓存（内容修订 + 换行宽度）——paint、光标定位、鼠标事件
        // 在同一内容版本上重复 shape 直接复用（Arc 共享，WrappedLine 不可克隆），
        // 长章不再每键 O(全书) 重排版。
        if let Some((rev, width, lines)) = self.shaped_cache.borrow().as_ref() {
            if *rev == self.revision && *width == self.wrap_width {
                return lines.clone();
            }
        }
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
        let lines = std::sync::Arc::new(
            w.text_system()
                .shape_text(
                    text.into(),
                    px(FONT_SIZE),
                    &[run],
                    Some(self.wrap_width),
                    None,
                )
                .map(|v| v.into_vec())
                .unwrap_or_default(),
        );
        *self.shaped_cache.borrow_mut() = Some((self.revision, self.wrap_width, lines.clone()));
        #[cfg(test)]
        self.shape_misses.set(self.shape_misses.get() + 1);
        lines
    }

    /// NG-119：实际重排版次数（缓存未命中），供缓存失效回归测试。
    #[cfg(test)]
    pub(crate) fn shape_misses(&self) -> usize {
        self.shape_misses.get()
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
        self.ime().unmark();
        self.changed(w, cx);
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 组字上屏整段记为一次撤销，快照回到组字前（含被覆盖的选区原文）。
        if let Some(snapshot) = self.ime().commit(r, text) {
            self.remember(snapshot);
            self.changed(w, cx);
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        new_text: &str,
        new_sel: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let need_blur = self.blur.is_none() && !new_text.is_empty();
        self.ime().mark(r, new_text, new_sel);
        if need_blur {
            // 失焦视同取消组字：恢复快照，不把拼音当成已确认输入。
            self.blur = Some(cx.on_blur(&self.focus_handle, w, Self::cancel_mark));
        }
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
    lines: std::sync::Arc<Vec<WrappedLine>>,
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
        // NG-119：内容变更后的光标跟随在此执行——边界与换行宽度已更新、
        // shape 按新修订重算行高，set_offset 不再被旧内容高度钳回。
        if self.input.read(cx).scroll_pending {
            let lines = lines.clone();
            self.input.update(cx, |this, _| {
                this.scroll_pending = false;
                if let Some(off) = this.caret_scroll_target(&lines) {
                    this.scroll.set_offset(off);
                }
            });
        }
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
                // 换行符选区高亮：选中跨行时，在被选中的行尾换行处画标记块，
                // 让用户知道自己选中了换行（报告 4.3）。
                let content = &self.input.read(cx).content;
                if sel.start != sel.end
                    && le < content.len()
                    && content.as_bytes()[le] == b'\n'
                    && sel.start <= le
                    && sel.end > le
                {
                    if let Some(pe) = wl.position_for_index(wl.len(), lh) {
                        let seg = (pe.y / lh) as usize;
                        let sy = y + lh * seg as f32;
                        window.paint_quad(fill(
                            Bounds::from_corners(
                                point(bounds.left() + pe.x, sy + px(1.)),
                                point(bounds.left() + pe.x + px(6.), sy + lh - px(1.)),
                            ),
                            rgb(0x9ccabb),
                        ));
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

    /// NG-128（二轮，审查实测）：长章光标跟随滚动——光标位于长文末尾时，
    /// 滚动偏移须离开顶部（GPUI 纵向偏移为负值；旧实现停在 0）。
    #[gpui::test]
    fn caret_at_end_of_long_content_scrolls(cx: &mut TestAppContext) {
        let (editor, cx) = cx.add_window_view(|_, cx| MultiEditor::new("甲\n".repeat(260), cx));
        cx.run_until_parked();
        // 在末尾输入一个字符（光标跟随路径：changed → prepaint 滚动）。
        editor.update_in(cx, |e, w, cx| e.insert("乙", w, cx));
        cx.run_until_parked();
        cx.update(|window, cx| {
            editor.update(cx, |_, cx| cx.notify());
            window.refresh();
        });
        cx.run_until_parked();
        editor.update(cx, |e, _| {
            let max = e.scroll.max_offset().y;
            assert!(max > px(0.), "长文须可滚动（max={max:?}）");
            assert!(
                e.scroll.offset().y < px(0.),
                "光标在末尾时须向下滚动（offset={:?}）",
                e.scroll.offset().y
            );
        });
    }

    /// NG-119：shaped 行缓存键控失效——同版本重复 shape 全部命中缓存；
    /// 换行宽度或内容修订变化才重排版（长章键入摊销 O(1)）。
    #[gpui::test]
    fn shape_cache_hits_within_revision_and_invalidates_on_change(cx: &mut TestAppContext) {
        let (editor, cx) = cx.add_window_view(|_, cx| MultiEditor::new("甲乙丙丁".into(), cx));
        cx.run_until_parked();
        // 初始帧 request_layout/prepaint 各自 shape（换行宽度在 prepaint 更新后
        // 键变化，两次未命中）——以当前计数为基线。
        let before = editor.update(cx, |e, _| e.shape_misses());
        editor.update_in(cx, |e, w, _| {
            let _ = e.shape(w);
            let _ = e.shape(w);
            let _ = e.shape(w);
        });
        editor.update(cx, |e, _| {
            assert_eq!(
                e.shape_misses(),
                before,
                "同版本重复 shape 须全部命中缓存（不产生新的重排版）"
            );
        });
        // 换行宽度变化：重排版。
        editor.update_in(cx, |e, w, _| {
            e.wrap_width = px(400.);
            let _ = e.shape(w);
        });
        editor.update(cx, |e, _| {
            assert_eq!(e.shape_misses(), before + 1, "换行宽度变化须重排版");
        });
        // 内容修订（set_value 递增 revision）：重排版。
        editor.update(cx, |e, cx| e.set_value("甲乙丙丁戊".into(), cx));
        editor.update_in(cx, |e, w, _| {
            let _ = e.shape(w);
        });
        editor.update(cx, |e, _| {
            assert!(e.shape_misses() >= before + 2, "内容修订须重排版");
        });
    }

    /// 无头 IME 状态载体：与 MultiEditor 共用同一 ImeEdit 状态机。
    struct Buf {
        content: String,
        selected: Range<usize>,
        marked: Option<Range<usize>>,
        before: Option<(String, Range<usize>)>,
    }
    impl Buf {
        fn new(content: &str, selected: Range<usize>) -> Self {
            Self {
                content: content.to_owned(),
                selected,
                marked: None,
                before: None,
            }
        }
        fn ime(&mut self) -> ImeEdit<'_> {
            ImeEdit {
                content: &mut self.content,
                selected: &mut self.selected,
                marked: &mut self.marked,
                before: &mut self.before,
            }
        }
    }

    #[test]
    fn ime_cancel_restores_overwritten_selection() {
        // 「今天阳光很好。」选中「阳光」后开始组字，取消必须恢复原文与选区。
        let text = "今天阳光很好。";
        let sel = "今天".len().."今天阳光".len();
        let mut buf = Buf::new(text, sel.clone());
        buf.ime().mark(None, "yue", None);
        assert_eq!(buf.content, "今天yue很好。");
        assert!(buf.marked.is_some());
        assert!(buf.ime().cancel());
        assert_eq!(buf.content, text);
        assert_eq!(buf.selected, sel);
        assert!(buf.marked.is_none());
        assert!(buf.before.is_none());
    }

    #[test]
    fn ime_empty_mark_and_remark_keep_single_snapshot() {
        let text = "今天阳光很好。";
        let sel = "今天".len().."今天阳光".len();
        let mut buf = Buf::new(text, sel.clone());
        buf.ime().mark(None, "yang", None);
        // 组字更新只替换 marked 区，不重复快照。
        buf.ime().mark(None, "yangguang", None);
        assert_eq!(buf.content, "今天yangguang很好。");
        // 空组字文本视为取消。
        buf.ime().mark(None, "", None);
        assert_eq!(buf.content, text);
        assert_eq!(buf.selected, sel);
    }

    #[test]
    fn ime_commit_is_one_undo_step_back_to_before_composition() {
        let text = "今天阳光很好。";
        let sel = "今天".len().."今天阳光".len();
        let mut buf = Buf::new(text, sel.clone());
        buf.ime().mark(None, "yue", None);
        buf.ime().mark(None, "yueliang", None);
        let snapshot = buf.ime().commit(None, "月亮").expect("有实际修改");
        // 整段组字只占一次撤销，快照是组字前的完整文本与选区。
        assert_eq!(snapshot, (text.to_owned(), sel));
        assert_eq!(buf.content, "今天月亮很好。");
        assert!(buf.marked.is_none() && buf.before.is_none());
        let caret = "今天月亮".len();
        assert_eq!(buf.selected, caret..caret);
    }

    #[test]
    fn ime_unmark_keeps_confirmed_text_and_plain_commit_snapshots_current() {
        let mut buf = Buf::new("甲乙", 3..3);
        buf.ime().mark(None, "bing", None);
        buf.ime().unmark();
        assert_eq!(buf.content, "甲bing乙");
        assert!(buf.before.is_none() && buf.marked.is_none());
        // 普通输入（无组字）：快照为替换前状态。
        let snapshot = buf.ime().commit(None, "丙").expect("有实际修改");
        assert_eq!(snapshot.0, "甲bing乙");
        assert_eq!(buf.content, "甲bing丙乙");
        // 空替换且无选区无组字：不产生撤销记录。
        assert!(buf.ime().commit(None, "").is_none());
    }

    #[test]
    fn ime_mark_with_utf16_range_handles_supplementary_chars() {
        // 😀 占两个 UTF-16 码元；显式 UTF-16 选区须正确映射字节边界。
        let mut buf = Buf::new("a😀b", 1..5);
        buf.ime().mark(Some(1..3), "x", None);
        assert_eq!(buf.content, "axb");
        assert!(buf.ime().cancel());
        assert_eq!(buf.content, "a😀b");
        assert_eq!(buf.selected, 1..5);
    }
}
