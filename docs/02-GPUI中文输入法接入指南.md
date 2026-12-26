# 02 GPUI 中文输入法接入指南

> 本文档总结在 `gpui-pre 0.3.14`（Arke 补丁版）上实现一个可正常点击、打字、中文组字、上屏、光标移动与编辑快捷键文本框的完整做法与避坑点。参考实现就在 `gpui-probe/src/main.rs` 的 `ImeSearchBox` 与 `BoxTextElement`。

---

## 1. 整体架构：三层配合

在 GPUI 里做一个能接收中文输入法的输入框，**不是只实现一个 trait 就行**，而是三层协作：

```text
┌─────────────────────────────────────────────────────────────────┐
│ 根元素 div()（Render::render 返回）                               │
│  · .track_focus(&focus_handle)   点击时自动 window.focus          │
│  · .key_context("ImeSearchBox")  激活快捷键上下文                  │
│  · .on_action(...)               处理 Backspace/方向键/复制粘贴    │
│  · .on_mouse_down(...)           自定义点击定位光标/双击选词        │
└───────────────────────────────┬─────────────────────────────────┘
                                │ 唯一子元素
                                ▼
┌─────────────────────────────────────────────────────────────────┐
│ 自定义 Element：BoxTextElement                                   │
│  · request_layout：width = relative(1.), height = px(20.)        │
│  · prepaint：shape_line 生成 ShapedLine、组字下划线 TextRun、       │
│              placeholder；保存 last_content_bounds 供点击命中     │
│  · paint：【核心】window.handle_input(&focus_handle,              │
│              ElementInputHandler::new(bounds, entity), cx)       │
│            以及 paint_quad 画选区色块、caret，line.paint 画文字     │
└───────────────────────────────┬─────────────────────────────────┘
                                │ 持有 Entity<ImeSearchBox>
                                ▼
┌─────────────────────────────────────────────────────────────────┐
│ Entity：ImeSearchBox（impl EntityInputHandler for ImeSearchBox）  │
│  · selected_range: Range<usize>   （内部统一用 UTF-8 字节偏移）     │
│  · marked_range: Option<Range<usize>> （UTF-8 字节，组字拼音区间）  │
│  · content: String                                               │
│  · 实现 10 个协议方法，处理 UTF-16↔UTF-8 换算并通知 Window         │
└─────────────────────────────────────────────────────────────────┘
```

### 关键事实：`handle_input` 只能在 paint 阶段调用

`window.handle_input(&focus_handle, ElementInputHandler::new(bounds, entity), cx)` **必须在 `Element::paint` 中调用**（不能在 `render` 中调，也不能随便挂在一个不受控的子元素上）。它会把 handler 放进当前帧的 `next_frame.input_handlers`，前提是此时 `focus_handle.is_focused(window) == true`；帧结束时 GPUI 才把它注册到 Windows 平台窗口的 `state.input_handler` 中。

**踩坑记录**：早期版本把 `handle_input` 放在一个 flex 行内的 `canvas` 元素上，且前面有 placeholder 文本占位，导致传给 `ElementInputHandler` 的 `bounds` 被挤到右边且宽度缩水（实测拿到 `186px` 宽而非整个输入框宽度）。后来改成 `BoxTextElement` 作为输入框容器内的唯一内容子元素（`width = relative(1.)`），拿到的 `bounds` 才是精确的文本绘制矩形，候选窗坐标随之正确。

---

## 2. `EntityInputHandler` 的 10 个方法契约

`EntityInputHandler` 所有 `range` 参数和返回值里的下标单位**一律是 UTF-16 码元偏移（UTF-16 code units）**——这是 Windows IMM32/TSF 的规定，而 Rust 的 `String` 切片是 UTF-8 字节偏移，所以每次进出必须转换。

| 方法 | 作用与实现要点 |
| --- | --- |
| `text_for_range(range, ...)` | 把 UTF-16 区间转成 UTF-8 字节区间后返回 `self.content[s..e]` 的 `Some(...)` |
| `replace_text_in_range(range, text, ...)` | 替换指定 UTF-16 区间（`None` 时优先用 `marked_range`，再用 `selection_bounds`）并清掉 `marked_range`，光标移到插入文本末尾；末尾调 `window.notify_text_input_changed` + `window.invalidate_character_coordinates()` + `cx.notify()` |
| `replace_and_mark_text_in_range(range, new_text, new_selected_range, ...)` | 输入法组字更新时调用：替换文本并把刚插入的部分设为 `marked_range = Some(start..start+len)`，`marked_range` 为空串时置 `None` |
| `unmark_text(...)` | 取消组字状态（`marked_range = None`），不清除正文，发 `notify_text_input_changed` |
| `selected_text_range(ignore_disabled_input, ...)` | 返回当前光标/选区的 UTF-16 区间（未聚焦或无权限时按语义返回 `None`） |
| `set_selected_text_range(range, ...)` | 由输入法要求移动光标/选区时调用，转成字节偏移存回 `selected_range` |
| `marked_text_range(...)` | 返回 `marked_range` 对应的 UTF-16 区间；无组字时返回 `None` |
| `text_length_utf16(...)` | 返回 `self.content.encode_utf16().count()`（UTF-16 总长度） |
| `bounds_for_range(range_utf16, element_bounds, ...)` | **决定候选窗位置**：返回该区间在窗口客户区坐标系中的逻辑像素矩形（见第 4 节） |
| `character_index_for_point(point, ...)` | 返回窗口坐标 `point` 命中的字符 UTF-16 索引（点击定位也共用此计算逻辑） |

### 工具函数建议（可直接复用）

内部 `selected_range` 和 `marked_range` 全部用 **UTF-8 字节偏移** 存储，转换只在 `EntityInputHandler` 边界发生：

```rust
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
    while b > 0 && !s.is_char_boundary(b) {  // 防御：回退到字符边界
        b -= 1;
    }
    s[..b].encode_utf16().count()
}
```

另配三个字符边界安全移动函数：`floor_boundary`、`prev_char_start`（退格/左键删字符用，兼容 UTF-16 surrogate pair）、`next_char_start`。

---

## 3. 组字（preedit）隔离与退格保护

这是最容易写错、也最影响中文打字体验的部分：

1. **组字期间不回退/删改正文（Arke #39608 原则）**：`on_backspace` 开头先判断：
   ```rust
   if self.marked_range.is_some() {
       // 拼音还在输入法组字区，把退格留给输入法处理，绝不动已提交正文
       return;
   }
   ```
   否则用户在输入 `zhong` 时按 Backspace 想删一个拼音字母，结果把前面已经打好的一行汉字删掉了。
2. **空文本保护（补丁 0063）**：输入法在结束组字时有时会发 `WM_IME_COMPOSITION` 携带空结果串；如果文本框本来就没有组字区，直接拿空字符串去 `replace_text_in_range` 可能意外覆盖选区内容。Arke 的 `0063-composition-keeps-its-field.patch` 已在平台层用 `changes_field(text, marked_range)` 拦截了这类空消息。
3. **绘制组字下划线**：`prepaint` 里根据 `marked_range` 把 `TextRun` 拆成 3 段（组字前普通色、组字段带 `UnderlineStyle { color: Some(...), thickness: px(1.), wavy: false }`、组字后普通色），`runs` 的 `len` 必须是 **UTF-8 字节长度**（注意不是字符数），所有 run 长度之和应等于 `content.len()`。
4. **输入回调末尾必做三件事**：
   ```rust
   window.notify_text_input_changed(&self.focus_handle); // 选区类变化用 notify_text_selection_changed
   window.invalidate_character_coordinates();           // 触发位置缓存失效，促使系统刷新 IME 坐标
   cx.notify();                                         // 触发重绘
   ```

---

## 4. 候选窗位置：`bounds_for_range` 与像素换算

### 4.1 完整链路

Arke 补丁 `0039-ime-position.patch` 的调用链：

```text
输入法/桥接层发 WM_IME_REQUEST (wparam = IMR_QUERYCHARPOSITION = 6)
  → vendor/gpui-pre-windows/src/events.rs :: handle_ime_request
  → 取 marked_text_range().start 或 selected_text_range().range.start 作为 start
  → at = start + query.dwCharPos
  → input_handler.bounds_for_range(at..at)
  → ime_physical_rect(bounds, scale_factor)     // 逻辑像素 × scale_factor 转物理像素
  → client_rect_to_screen(handle, rect)         // ClientToScreen 加客户区屏幕原点
  → 填回 IMECHARPOSITION 的 pt / cLineHeight / rcDocument，返回 1
```

**因此我们在 `bounds_for_range` 里返回的是窗口客户区坐标系的「逻辑像素 `Pixels`」**，不要乘 `scale_factor`（平台层会乘），也不要自己转成屏幕坐标。

### 4.2 精确 X 坐标计算

用 `window.text_system().layout_line(&self.content, px(13.), &[run], None)` 做字形排版测量，再调 `layout.x_for_index(byte_offset)` 得到精确字形 x 偏移（比手写“汉字×13、ASCII×7”的近似宽度准得多，混排、全角标点、英文字母都准）：

```rust
fn bounds_for_range(&mut self, range_utf16: Range<usize>, element_bounds: Bounds<Pixels>,
                    window: &mut Window, _cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
    let left_edge = element_bounds.left();
    if self.content.is_empty() {
        // 空框必须返回非 None 的起点矩形（Arke #876），否则输入法问不到位置，候选窗飞屏幕角落
        return Some(Bounds::from_corners(
            point(left_edge, element_bounds.top()),
            point(left_edge, element_bounds.bottom()),
        ));
    }
    let total_u16 = self.content.encode_utf16().count();
    let byte0 = utf16_to_byte(&self.content, range_utf16.start.min(total_u16));
    let byte1 = utf16_to_byte(&self.content, range_utf16.end.min(total_u16));
    let x0 = self.layout_x_for_byte(byte0, window);
    let x1 = self.layout_x_for_byte(byte1, window);
    let x_left = left_edge + x0.min(x1);
    let x_right = left_edge + x0.max(x1);
    Some(Bounds::from_corners(
        point(x_left, element_bounds.top()),
        point(x_right, element_bounds.bottom()),
    ))
}
```

`element_bounds` 传进来的就是 `paint` 时 `ElementInputHandler::new(prepaint.bounds, ...)` 保存的矩形，所以直接用它的 `left()/top()/bottom()` 作为基准即可；文字绘制的 `p.bounds.left()` 与它一致，X 就严格对齐。

---

## 5. 键盘快捷键：四要素缺一不可

只实现 `EntityInputHandler` **不会自动获得** Backspace、Delete、左右方向键、Home/End、Ctrl+A/C/V 等功能——GPUI 把这些当成普通键盘动作交给 `KeyBinding` 分发。

必须同时做齐四件事：

1. `actions!(ime_search_box, [ImeBackspace, ImeDelete, ...])` 声明动作类型；
2. `cx.bind_keys(vec![KeyBinding::new("backspace", ImeBackspace, Some("ImeSearchBox")), ...])` 注册按键映射（在 `application().run` 里执行一次）；
3. 根元素挂 `.key_context("ImeSearchBox")`（字符串与 `KeyBinding` 的 context 名一致）；
4. 根元素挂对应的 `.on_action(cx.listener(Self::on_backspace))` 等监听器。

本项目已验证通过的映射：

- `backspace` / `shift-backspace` → 退格
- `delete` → 删除（Delete 键）
- `left` / `right` / `home` / `end`（及 `shift-*` 扩选版本）→ 光标移动
- `ctrl-a` → 全选
- `ctrl-c` / `ctrl-x` / `ctrl-v` → 复制/剪切/粘贴（读 `window.read_from_clipboard()`、写 `cx.write_to_clipboard(...)`）
- `enter` → 提交文本（发 `BoxEnterPressed` 事件触发搜索）
- `escape` → 有 `marked_range` 时优先清组字状态

鼠标交互要点：

- 根元素加 `.cursor(CursorStyle::IBeam)`，鼠标移到输入框上自动变文本工字光标；
- `.track_focus(&self.focus_handle)` 会在鼠标按下 Bubble 阶段调用 `window.focus` 并 `prevent_default`；
- 自己的 `.on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))` 里再用 `byte_for_point_x`（`layout.closest_index_for_x(rel_x)`）定位字节光标；双击（`event.click_count == 2`）选连续 `is_alphanumeric()` 词段；拖拽选区通过 `window.on_mouse_event` 监听 `MouseMoveEvent` 维护 `is_selecting`。

---

## 6. 两个 Arke IME 补丁具体做了什么

### `0039-ime-position.patch`（`patches/gpui-pre-windows/0039-ime-position.patch`）

- 在 `WM_IME_REQUEST` 分支接入 `handle_ime_request`：
  - `IMR_QUERYCHARPOSITION`（值为 6）：按上面链路填 `IMECHARPOSITION`（检查 `dwSize >= size_of::<IMECHARPOSITION>()`，防止越界写小结构体）；
  - `IMR_COMPOSITIONWINDOW`：填 `COMPOSITIONFORM`（`CFS_POINT` + 光标物理坐标），告诉输入法组字窗该放哪；
  - `IMR_CANDIDATEWINDOW`：填 `CANDIDATEFORM`（`CFS_CANDIDATEPOS` + 对应 `dwIndex` 候选窗位置）。
- `ime_caret_bounds`：光标矩形不可用时退化为 `input_handler.element_bounds()`，保证总有合理坐标返回。
- 恢复窗口 IME 上下文：字段切换且 `ImeContext::get(handle).is_none()` 时调用 `ImmAssociateContextEx(handle, ..., IACE_DEFAULT)`，修复切过控件后微软拼音只能打英文字母的问题（Arke issue D#2075）。
- `Window::invalidate_character_coordinates()`：光标移动时主动让系统刷新缓存的字符坐标，避免候选窗在光标已走开后还留在原地。

### `0063-composition-keeps-its-field.patch`（`patches/gpui-pre-windows/0063-composition-keeps-its-field.patch`）

- 切换到另一个文本字段且新字段启用输入法时，若旧字段正在组字，先调用 `cancel_composition(handle)`（内部 `ImmNotifyIME(..., CPS_CANCEL, 0)`），避免前一个搜索框的拼音串串到下一个框里。
- 对 `WM_IME_COMPOSITION` 返回的 `GCS_RESULTSTR` 为空串的情况加 `changes_field` 判断：只有当前确实有组字区时才把空结果写回字段。

### `vendor/` 中还有哪些顺带的 Windows 体验补丁？

由于 `vendor/` 复制的是 Arke 完整 `third_party` 副本，`gpui-pre-windows` 还包含（见 `patches/gpui-pre-windows/` 全序列）：

- `0017-wm-paste.patch`：响应 `WM_PASTE`，让剪贴板管理工具粘贴也能进入输入框；
- `0036-last-key-down-repeated.patch` 与 `VK_PROCESSKEY` 重复位处理；
- `0053-cjk-symbols-in-any-locale.patch`：非中文系统 locale 下 CJK 标点符号的键盘映射兼容；
- 深度缓冲按需创建/释放、窗口最小化时释放交换链显存等内存优化。

---

## 7. 验证方法

### 7.1 自动化协议自检

```bash
cd gpui-probe
cargo run --release -- --ime-selftest
```

自检 6 项（输出在 `ime_selftest.json`，当前 `all_ok: true`）：

1. `empty_box_reports_start_bounds`：空输入框 `bounds_for_range` 返回起点且非退化宽矩形；
2. `composition_preedit`：`replace_and_mark_text_in_range("zhong")` 正确设置 `marked_range`；
3. `query_char_position_follows_composition`：`0..0` 与 `5..5` 的 x 坐标随拼音长度递增；
4. `unmark_text`：取消组字保留正文、清空 `marked_range`；
5. `commit_text`：`replace_text_in_range("中")` 正确替换组字区并清组字标记；
6. `empty_text_does_not_change_field`：空替换不破坏已有字段内容。

### 7.2 真机人工手测清单（发版前必过）

| 场景 | 预期 |
| --- | --- |
| 鼠标点击空白输入框 / 点击已有文字中间 | 出现蓝色边框与光标，光标落点与点击字形位置一致；鼠标变 IBeam |
| 切换微软拼音中文模式，输入 `zhong` | 拼音带下划线显示，候选窗贴在拼音下方而不是屏幕角落/鼠标处 |
| 组字过程中按 Backspace 1 次、2 次 | 只删拼音字母 `g`、`n`，不误删框内已上屏汉字 |
| 候选词翻页（`+`/`-` 或 PageDown）后按空格或数字 1 上屏 | 组字区替换为汉字，`marked_range` 清除，光标落在汉字后 |
| 输入过程中切换窗口焦点再切回来 | 再输入仍能正常调起中文 IME（`IACE_DEFAULT` 恢复生效） |
| 左右方向键、Home/End、Shift+方向键、Ctrl+A、Ctrl+C/V | 光标、选区与剪贴板行为正确 |
| 中文搜索关键字按 Enter / 点「查找并高亮」 | 正常高亮中文命中行，无 UTF-8 切片 panic，滚动流畅 |

---

## 8. 自动化测试踩坑清单（写给以后的 CI/回归脚本）

- **禁止跨进程传本进程指针给 `WM_IME_REQUEST`**：Windows 不封送 `lparam` 指针。要在 Python 侧 `VirtualAllocEx` 目标进程内存 + `WriteProcessMemory` 写结构体 + `SendMessageW(hwnd, 0x0288, 6, remote_ptr)` + `ReadProcessMemory` 读结果，并且**所有 ctypes 函数必须声明 `argtypes`/`restype`**，否则 64 位指针被截断成 32 位野指针导致目标进程 `0xC0000005` → `0xC000041D`。
- **不要用 `SendInput` 打全局键盘流做无人值守回归**：用户在测试期间切回聊天工具焦点，按键就会发进聊天框。优先用 `--ime-selftest` 进程内自检；只有测真实系统 IME 桥时才临时把测试窗口提到前台，测完立刻还原原前台窗口。
- **`WM_KEYDOWN` 用 `PostMessageW`**（进队列走 `translate_accelerator`），不要用 `SendMessageW`；但要记住 `PostMessage` 不更新 `GetKeyState` 的 Ctrl/Shift 修饰键状态。

---

## 9. 升级 `gpui-pre` 版本的建议流程

1. 关注 Arke 仓库 `third_party/` 对新版 `gpui-pre` / `gpui-pre-windows` 的适配进度（Arke 有 `cargo xtask gpui-patches apply <version>` 工具自动下载原版 crate 并三方合并补丁）。
2. 同步更新 `gpui-probe/Cargo.toml` 中三个包的 `=x.y.z` 精确版本（`gpui-pre`、`gpui-pre-platform` 及 vendor 内互锁的 `=0.3.14` 依赖）。
3. 将 Arke 对应版本的 `third_party/gpui-pre` 与 `third_party/gpui-pre-windows` 覆盖到 `gpui-probe/vendor/`，同时更新 `patches/` 归档与 `patches/UPSTREAM_THIRD_PARTY_README.md`。
4. 全量 `cargo build --release`，跑 `--ime-selftest`（6/6）+ 第 7.2 节真机手测表。
5. 若上游 Zed 已经把 `WM_IME_REQUEST` 等修复合入官方 `gpui`，届时可评估去掉对应 Arke 补丁、回归官方 `gpui` 主版本线（能降低长期维护预发布快照的成本）。
