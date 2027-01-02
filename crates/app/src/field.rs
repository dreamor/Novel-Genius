//! 单行文本输入控件（书名 / 作者元数据编辑用）。
//!
//! 参考同仓 `gpui-probe/src/main.rs` 的 ImeSearchBox 实现，针对 gpui-pre 0.3.14：
//! - 中文 IME 组合输入（marked text 下划线、候选框定位），UTF-16 偏移与字符边界安全；
//! - 选择 / 复制 / 剪切 / 粘贴 / 删除，Windows 用 Ctrl、macOS 用 Cmd；
//! - 粘贴多行文本只取第一行；`new` / `set_value` 同样只保留第一行；
//! - 内容或选区变化都会 `cx.notify()`，主线可 `cx.observe` 后读取 `value()`；
//! - 不记录任何输入正文（无日志、无落盘）。
//!
//! 用法：启动时调用一次 `Field::bind_keys(cx)`；每个输入框 `cx.new(|cx| Field::new(...))`。
//! 外层宽度撑满父栏，高 40px，长文横向滚动跟随光标且不越界。

use std::ops::Range;

use gpui::{
    actions, div, fill, font, point, prelude::*, px, relative, rgb, App, Bounds, ClipboardItem,
    ContentMask, Context, CursorStyle, DispatchPhase, Element, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Render, ShapedLine, Style, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window,
};

const KEY_CONTEXT: &str = "NovelField";

const FONT_SIZE: f32 = 14.0;
const LINE_HEIGHT: f32 = 20.0;
const FIELD_HEIGHT: f32 = 40.0;
const PADDING_X: f32 = 10.0;
const CORNER_RADIUS: f32 = 6.0;
const CARET_WIDTH: f32 = 1.5;
/// 光标距右边缘的最小留白，也是横向滚动的跟随余量。
const CARET_PAD: f32 = 2.0;

const COLOR_TEXT: u32 = 0x202a26;
const COLOR_BORDER: u32 = 0xdce2de;
const COLOR_FOCUS: u32 = 0x126b5b;
const COLOR_PLACEHOLDER: u32 = 0x68736d;
const COLOR_SELECTION: u32 = 0xd6e9e3;

// Novel-Genius mac port: Microsoft YaHei only exists on Windows; use PingFang SC on macOS.
#[cfg(target_os = "macos")]
const UI_FONT: &str = "PingFang SC";
#[cfg(not(target_os = "macos"))]
const UI_FONT: &str = "Microsoft YaHei";

actions!(
    novel_field,
    [
        Backspace,
        Delete,
        MoveLeft,
        MoveRight,
        SelectLeft,
        SelectRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo
    ]
);

/// 注册按键绑定（应用启动时调用一次）。Windows/Linux 用 Ctrl，macOS 用 Cmd。
pub fn bind_keys(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("shift-backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("left", MoveLeft, ctx),
        KeyBinding::new("right", MoveRight, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        // NG-127（二轮）：不再绑定 enter→Confirm——Action 分派会消费按键并
        // 停止传播，使根节点 capture 阶段的「查找框 Enter 执行查找」不可达
        //（审查在正式键位注册下实测失败）。单行过滤已由 first_line 保证，
        // Enter 交由根节点全局处理；组字中 Enter 由 IME 层消费。
        // NG-138（三轮）：escape 同理不再绑定 Cancel——组字取消/选区收起改由
        // on_key_down 原生处理（有实际状态才消费，否则传播给根节点）。
        // KeyBinding::new("escape", Cancel, ctx) 已移除。
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-a", SelectAll, ctx),
        KeyBinding::new("cmd-c", Copy, ctx),
        KeyBinding::new("cmd-x", Cut, ctx),
        KeyBinding::new("cmd-v", Paste, ctx),
        KeyBinding::new("cmd-z", Undo, ctx),
        KeyBinding::new("cmd-shift-z", Redo, ctx),
        KeyBinding::new("cmd-left", Home, ctx),
        KeyBinding::new("cmd-right", End, ctx),
        KeyBinding::new("cmd-shift-left", SelectHome, ctx),
        KeyBinding::new("cmd-shift-right", SelectEnd, ctx),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-a", SelectAll, ctx),
        KeyBinding::new("ctrl-c", Copy, ctx),
        KeyBinding::new("ctrl-x", Cut, ctx),
        KeyBinding::new("ctrl-v", Paste, ctx),
        KeyBinding::new("ctrl-z", Undo, ctx),
        KeyBinding::new("ctrl-shift-z", Redo, ctx),
    ]);
}

/// UTF-16 偏移 -> 字节偏移（结果保证落在字符边界上）。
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

/// 字节偏移 -> UTF-16 偏移（先向下取整到字符边界）。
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

/// 单行约束：只取第一行（遇到 \n 或 \r 即截断）。
fn first_line(text: &str) -> &str {
    let end = text.find(['\n', '\r']).unwrap_or(text.len());
    &text[..end]
}

/// 单行文本输入框。内容变化时 `cx.notify()`，主线通过 `cx.observe` + `value()` 监听。
pub struct Field {
    content: String,
    placeholder: &'static str,
    /// 字节偏移选区；start 为锚点，end 为光标（end < start 表示反向选择）。
    selected_range: Range<usize>,
    /// IME 组合（marked）文本的字节范围。
    marked_range: Option<Range<usize>>,
    // 取消或失焦时需要还原被组字临时覆盖的选区，不能把拼音当成已确认输入。
    before_mark: Option<(String, Range<usize>)>,
    blur: Option<gpui::Subscription>,
    focus_handle: FocusHandle,
    last_content_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    /// 长文横向滚动偏移（文本相对可视区左移的量），prepaint 时跟随光标更新。
    scroll_offset: Pixels,
    /// 输入框本地撤销/重做栈（内容 + 选区快照，上限 100 步）。
    /// 聚焦时 Cmd/Ctrl+Z 归输入框所有，与工作区/章内撤销明确区分（报告 §6.1）。
    undo_stack: Vec<(String, Range<usize>)>,
    redo_stack: Vec<(String, Range<usize>)>,
}

impl Field {
    /// 创建输入框。`value` 只保留第一行，光标置于末尾。
    pub fn new(value: String, placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        let content = first_line(&value).to_string();
        let len = content.len();
        Self {
            content,
            placeholder,
            selected_range: len..len,
            marked_range: None,
            before_mark: None,
            blur: None,
            focus_handle: cx.focus_handle(),
            last_content_bounds: None,
            is_selecting: false,
            scroll_offset: px(0.),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// 当前文本（含 IME 正在组合、尚未上屏的 marked 文本）。
    pub fn value(&self) -> &str {
        &self.content
    }

    /// 是否正在输入法组字（marked 文本未上屏）。
    pub fn composing(&self) -> bool {
        self.marked_range.is_some()
    }

    /// 选区移动、程序化同步（包括多行数据的单行显示）及 IME 组字均不算编辑。
    pub fn committed_change(&self, original: &str) -> Option<&str> {
        (self.marked_range.is_none() && self.value() != first_line(original))
            .then(|| self.value().trim())
    }

    /// 刷新正文时保护尚在进行的组字；只有已确认元数据变化才替换输入内容。
    pub fn sync_value(&mut self, value: &str, cx: &mut Context<Self>) {
        let stable = self.before_mark.as_ref().map_or(self.value(), |(s, _)| s);
        if stable != first_line(value) && stable.trim() != first_line(value) {
            self.set_value(value.to_owned(), cx);
        }
    }

    /// 程序化设置文本：只保留第一行，光标置于末尾；内容有变化才 `cx.notify()`。
    pub fn set_value(&mut self, value: String, cx: &mut Context<Self>) {
        let value = first_line(&value);
        // NG-122（二轮）：绑定即重置编辑会话——**先清空撤销历史再判断同值**。
        // 同值字段属于不同文档（换书后两个作者都是「乙」），旧实现提前返回
        // 保留了上一本书的撤销栈，对 B 字段 Cmd+Z 会把 A 的旧值带回并经
        // observe 写入 B 的 Document（审查实测）。
        self.undo_stack.clear();
        self.redo_stack.clear();
        if value == self.content && self.marked_range.is_none() {
            return;
        }
        self.content = value.to_string();
        self.marked_range = None;
        self.before_mark = None;
        let len = self.content.len();
        self.selected_range = len..len;
        self.scroll_offset = px(0.);
        cx.notify();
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

    /// 字节偏移在整行文本中的 x 坐标（不含滚动偏移）。
    fn layout_x_for_byte(&self, byte: usize, window: &Window) -> Pixels {
        let run = self.base_run(rgb(COLOR_TEXT).into());
        let layout = window
            .text_system()
            .layout_line(&self.content, px(FONT_SIZE), &[run], None);
        layout.x_for_index(byte.min(self.content.len()))
    }

    /// 屏幕 x 坐标 -> 字节偏移（计入滚动偏移，结果落在字符边界）。
    fn byte_for_point_x(&self, point_x: Pixels, window: &Window) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let run = self.base_run(rgb(COLOR_TEXT).into());
        let layout = window
            .text_system()
            .layout_line(&self.content, px(FONT_SIZE), &[run], None);
        let Some(b) = self.last_content_bounds else {
            return self.content.len();
        };
        let rel_x = (point_x - b.left() + self.scroll_offset)
            .max(px(0.))
            .min(layout.width);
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

    fn extend_selection_to_point(
        &mut self,
        position: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let b = self.byte_for_point_x(position.x, window);
        if b >= self.selected_range.start {
            self.selected_range = self.selected_range.start..b;
        } else {
            self.selected_range = b..self.selected_range.end;
        }
        self.notify_changed(window, cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if self.marked_range.is_some() {
            return;
        }
        let b = self.byte_for_point_x(event.position.x, window);
        if event.click_count == 2 {
            // 双击选中点击处的词 / 连续 CJK 片段。
            let s = &self.content;
            let mut st = b;
            while st > 0 {
                let prev = prev_char_start(s, st);
                let ch = s[prev..st].chars().next().unwrap_or(' ');
                if !ch.is_alphanumeric() {
                    break;
                }
                st = prev;
            }
            let mut en = b;
            while en < s.len() {
                let ch = s[en..].chars().next().unwrap_or(' ');
                if !ch.is_alphanumeric() {
                    break;
                }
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

    fn on_backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            // IME 拥有组合文本的删除权，不吃掉其后的已上屏文本。
            return;
        }
        if self.selected_range.start != self.selected_range.end {
            self.push_undo();
            let r = self.selection_bounds();
            self.content.replace_range(r.clone(), "");
            self.selected_range = r.start..r.start;
        } else if self.selected_range.end > 0 {
            self.push_undo();
            let end = self.selected_range.end.min(self.content.len());
            let start = prev_char_start(&self.content, end);
            self.content.replace_range(start..end, "");
            self.selected_range = start..start;
        }
        self.notify_changed(window, cx);
    }

    fn on_delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        if self.selected_range.start != self.selected_range.end {
            self.push_undo();
            let r = self.selection_bounds();
            self.content.replace_range(r.clone(), "");
            self.selected_range = r.start..r.start;
        } else {
            let start = self.selected_range.end.min(self.content.len());
            let end = next_char_start(&self.content, start);
            if start != end {
                self.push_undo();
                self.content.replace_range(start..end, "");
                self.selected_range = start..start;
            }
        }
        self.notify_changed(window, cx);
    }

    /// 在确认修改前记录快照；新编辑清空重做栈。
    fn push_undo(&mut self) {
        self.undo_stack
            .push((self.content.clone(), self.selected_range.clone()));
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn on_undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        // 组字中撤销交给输入法；其余情况输入框拥有该快捷键。
        if self.marked_range.is_none() {
            if let Some((content, sel)) = self.undo_stack.pop() {
                self.redo_stack
                    .push((self.content.clone(), self.selected_range.clone()));
                self.content = content;
                let len = self.content.len();
                self.selected_range = sel.start.min(len)..sel.end.min(len);
                self.notify_changed(window, cx);
            }
        }
        cx.stop_propagation();
    }

    fn on_redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_none() {
            if let Some((content, sel)) = self.redo_stack.pop() {
                self.undo_stack
                    .push((self.content.clone(), self.selected_range.clone()));
                self.content = content;
                let len = self.content.len();
                self.selected_range = sel.start.min(len)..sel.end.min(len);
                self.notify_changed(window, cx);
            }
        }
        cx.stop_propagation();
    }

    fn move_caret(
        &mut self,
        target: usize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if extend {
            self.selected_range.end = target;
        } else {
            self.selected_range = target..target;
        }
        self.notify_changed(window, cx);
    }

    fn on_left(&mut self, _: &MoveLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        let t = if self.selected_range.start != self.selected_range.end {
            self.selected_range.start.min(self.selected_range.end)
        } else {
            prev_char_start(&self.content, self.selected_range.end)
        };
        self.move_caret(t, false, window, cx);
    }

    fn on_right(&mut self, _: &MoveRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        let t = if self.selected_range.start != self.selected_range.end {
            self.selected_range.start.max(self.selected_range.end)
        } else {
            next_char_start(&self.content, self.selected_range.end)
        };
        self.move_caret(t, false, window, cx);
    }

    fn on_select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        let t = prev_char_start(&self.content, self.selected_range.end);
        self.move_caret(t, true, window, cx);
    }

    fn on_select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        let t = next_char_start(&self.content, self.selected_range.end);
        self.move_caret(t, true, window, cx);
    }

    fn on_home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_caret(0, false, window, cx);
    }

    fn on_end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.content.len();
        self.move_caret(len, false, window, cx);
    }

    fn on_select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.move_caret(0, true, window, cx);
    }

    fn on_select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.content.len();
        self.move_caret(len, true, window, cx);
    }

    fn on_select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.notify_changed(window, cx);
    }

    fn selected_string(&self) -> String {
        let r = self.selection_bounds();
        self.content.get(r).unwrap_or("").to_string()
    }

    fn on_copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        let s = self.selected_string();
        if !s.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(s));
        }
        // 输入框聚焦时复制归输入框所有：阻断冒泡，避免 AppView 的阅读区
        // 复制快捷键随后覆盖剪贴板（报告 §6.1 复制冲突）。
        cx.stop_propagation();
    }

    fn on_cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return;
        }
        let s = self.selected_string();
        if !s.is_empty() {
            self.push_undo();
            cx.write_to_clipboard(ClipboardItem::new_string(s));
            let r = self.selection_bounds();
            self.content.replace_range(r.clone(), "");
            self.selected_range = r.start..r.start;
            self.notify_changed(window, cx);
        }
        cx.stop_propagation();
    }

    fn on_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            // 多行粘贴只取第一行。
            let text = first_line(&text);
            self.replace_text_in_range(None, text, window, cx);
        }
        cx.stop_propagation();
    }

    fn cancel_mark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((content, selection)) = self.before_mark.take() {
            self.content = content;
            self.selected_range = selection;
            self.marked_range = None;
            self.notify_changed(window, cx);
        }
    }

    /// NG-149（四轮）：当前是否有实际选区（非折叠）——根节点全局 Escape
    /// 优先级判断用（组字取消 > 选区收起 > 工作区清除查找/确认状态）。
    pub fn has_selection(&self) -> bool {
        self.selected_range.start != self.selected_range.end
    }

    /// NG-138（三轮）：Escape 的原生按键处理（替代 escape→Cancel 绑定——
    /// Action 分派会消费按键并停止传播，使根节点「清除查找结果/关闭确认」
    /// 不可达）。优先级：IME 组字 → 取消组字；输入框有实际选区 → 收起选区；
    /// 其余 → 不消费，交给工作区全局处理。
    fn on_escape_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key != "escape" {
            return;
        }
        if self.marked_range.is_some() {
            self.cancel_mark(window, cx);
            cx.stop_propagation();
        } else if self.selected_range.start != self.selected_range.end {
            self.selected_range = self.selected_range.end..self.selected_range.end;
            cx.notify();
            cx.stop_propagation();
        }
        // 无组字且无选区：不停止传播——Escape 冒泡到根节点全局处理。
    }
}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let start = utf16_to_byte(&self.content, range_utf16.start);
        let end = utf16_to_byte(&self.content, range_utf16.end);
        adjusted_range
            .replace(byte_to_utf16(&self.content, start)..byte_to_utf16(&self.content, end));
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

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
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
        self.before_mark = None;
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
        // 单行约束：IME 上屏 / 粘贴等一切替换都只保留第一行。
        let text = first_line(text);
        let range = range_utf16
            .as_ref()
            .map(|r| utf16_to_byte(&self.content, r.start)..utf16_to_byte(&self.content, r.end))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_bounds());
        if text.is_empty() && range.is_empty() && self.marked_range.is_none() {
            return;
        }
        // IME 上屏回到组字前的状态才算一步撤销；普通替换记录当前状态。
        let snapshot = self
            .before_mark
            .clone()
            .unwrap_or_else(|| (self.content.clone(), self.selected_range.clone()));
        self.undo_stack.push(snapshot);
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.content.replace_range(range.clone(), text);
        let caret = range.start + text.len();
        self.selected_range = caret..caret;
        self.before_mark = None;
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
        let new_text = first_line(new_text);
        let range = range_utf16
            .as_ref()
            .map(|r| utf16_to_byte(&self.content, r.start)..utf16_to_byte(&self.content, r.end))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_bounds());
        if new_text.is_empty() {
            self.cancel_mark(window, cx);
            return;
        }
        if self.before_mark.is_none() {
            self.before_mark = Some((self.content.clone(), self.selected_range.clone()));
        }
        if self.blur.is_none() {
            self.blur = Some(cx.on_blur(&self.focus_handle, window, Self::cancel_mark));
        }
        self.content.replace_range(range.clone(), new_text);
        self.marked_range = Some(range.start..range.start + new_text.len());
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
        let len_utf16 = self.content.encode_utf16().count();
        let byte0 = utf16_to_byte(&self.content, range_utf16.start.min(len_utf16));
        let byte1 = utf16_to_byte(&self.content, range_utf16.end.min(len_utf16));
        let x0 = self.layout_x_for_byte(byte0, window);
        let x1 = self.layout_x_for_byte(byte1, window);
        let x_left = left_edge + x0.min(x1) - self.scroll_offset;
        let x_right = left_edge + x0.max(x1) - self.scroll_offset;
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

struct FieldPrepaint {
    line: ShapedLine,
    placeholder: Option<ShapedLine>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
    scroll_offset: Pixels,
}

struct FieldTextElement {
    input: Entity<Field>,
    focus_handle: FocusHandle,
}

impl Element for FieldTextElement {
    type RequestLayoutState = ();
    type PrepaintState = FieldPrepaint;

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
        style.size.height = px(LINE_HEIGHT).into();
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
        self.input.update(cx, |this, _| {
            this.last_content_bounds = Some(bounds);
        });
        let input = self.input.read(cx);
        let font = font(UI_FONT);
        let normal_color: gpui::Hsla = rgb(COLOR_TEXT).into();
        let mut runs = Vec::new();
        match &input.marked_range {
            Some(m) if !input.content.is_empty() => {
                runs.push(TextRun {
                    len: m.start,
                    font: font.clone(),
                    color: normal_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
                runs.push(TextRun {
                    len: m.end - m.start,
                    font: font.clone(),
                    color: normal_color,
                    background_color: None,
                    underline: Some(UnderlineStyle {
                        color: Some(normal_color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
                if m.end < input.content.len() {
                    runs.push(TextRun {
                        len: input.content.len() - m.end,
                        font: font.clone(),
                        color: normal_color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
            }
            _ => {
                if !input.content.is_empty() {
                    runs.push(TextRun {
                        len: input.content.len(),
                        font: font.clone(),
                        color: normal_color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
            }
        }
        let line = if runs.is_empty() {
            window
                .text_system()
                .shape_line("".into(), px(FONT_SIZE), &[], None)
        } else {
            window.text_system().shape_line(
                input.content.clone().into(),
                px(FONT_SIZE),
                &runs,
                None,
            )
        };
        let placeholder = if input.content.is_empty() {
            let ph = input.placeholder;
            Some(window.text_system().shape_line(
                ph.into(),
                px(FONT_SIZE),
                &[TextRun {
                    len: ph.len(),
                    font,
                    color: rgb(COLOR_PLACEHOLDER).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            ))
        } else {
            None
        };

        // 长文横向滚动：让光标始终留在可视区内（外层 overflow_hidden 负责裁剪）。
        let visible_w = bounds.size.width;
        let caret_byte = input.selected_range.end.min(input.content.len());
        let caret_x = line.x_for_index(caret_byte);
        let mut offset = input.scroll_offset;
        if caret_x - offset > visible_w - px(CARET_PAD) {
            offset = caret_x - visible_w + px(CARET_PAD);
        }
        if caret_x - offset < px(0.) {
            offset = caret_x;
        }
        let max_offset = (line.width - visible_w).max(px(0.));
        let offset = offset.max(px(0.)).min(max_offset);
        self.input.update(cx, |this, _| this.scroll_offset = offset);

        FieldPrepaint {
            line,
            placeholder,
            bounds,
            line_height: px(LINE_HEIGHT),
            scroll_offset: offset,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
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
                        input.update(cx, |this, cx| {
                            this.extend_selection_to_point(event.position, window, cx);
                        });
                    } else {
                        input.update(cx, |this, _| this.is_selecting = false);
                    }
                }
            });
        }

        let p = &*prepaint;
        let text_top = p.bounds.top();
        let origin_x = p.bounds.left() - p.scroll_offset;
        let (sel, caret_byte, focused, content_empty) = {
            let inp = self.input.read(cx);
            (
                inp.selection_bounds(),
                inp.selected_range.end.min(inp.content.len()),
                inp.focus_handle.is_focused(window),
                inp.content.is_empty(),
            )
        };
        // 按内层内容区（不含左右 padding）裁剪：长文 / 选区 / 光标都不越界。
        window.with_content_mask(Some(ContentMask { bounds: p.bounds }), |window| {
            if let Some(ph) = &p.placeholder {
                let _ = ph.paint(
                    point(p.bounds.left(), text_top),
                    p.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            } else {
                if sel.start != sel.end {
                    let x0 = p.line.x_for_index(sel.start);
                    let x1 = p.line.x_for_index(sel.end);
                    window.paint_quad(fill(
                        Bounds::from_corners(
                            point(origin_x + x0, text_top + px(1.)),
                            point(origin_x + x1, text_top + p.line_height - px(1.)),
                        ),
                        rgb(COLOR_SELECTION),
                    ));
                }
                if !content_empty {
                    let _ = p.line.paint(
                        point(origin_x, text_top),
                        p.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                if focused {
                    let x = p.line.x_for_index(caret_byte);
                    window.paint_quad(fill(
                        Bounds::from_corners(
                            point(origin_x + x, text_top + px(2.)),
                            point(
                                origin_x + x + px(CARET_WIDTH),
                                text_top + p.line_height - px(2.),
                            ),
                        ),
                        rgb(COLOR_FOCUS),
                    ));
                }
            }
        });
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let focus_handle = self.focus_handle.clone();
        div()
            .w_full()
            .h(px(FIELD_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .px(px(PADDING_X))
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(if focused {
                rgb(COLOR_FOCUS)
            } else {
                rgb(COLOR_BORDER)
            })
            .rounded(px(CORNER_RADIUS))
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .font_family(UI_FONT)
            .text_size(px(FONT_SIZE))
            .track_focus(&focus_handle)
            .key_context(KEY_CONTEXT)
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
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            // NG-138（三轮）：Escape 走原生按键（组字/选区才消费，否则传播）。
            .on_key_down(cx.listener(Self::on_escape_key))
            .child(FieldTextElement {
                input: cx.entity(),
                focus_handle: self.focus_handle.clone(),
            })
    }
}
