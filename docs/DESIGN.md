# 架构设计（DESIGN）

> 本文档由原《01-技术选型与调研报告》《02-GPUI中文输入法接入指南》《03-架构设计与开发规划》《04-macOS跨平台可行性验证》四份文档合并重写而成，是 Novel-Genius 的单一架构参考：记录技术选型依据、实测性能基线、渲染与跨平台方案、中文 IME 接入、工作区与模块架构、统一文档模型与事务、编辑器策略、持久化格式以及许可证边界。文中描述以当前代码现状为准（核心模块一览见 `crates/core/src/lib.rs`）；所有性能数字均为探针实测，**探针基线不等于产品性能承诺**。当前完成度与待办见 [STATUS.md](STATUS.md)；工程迭代记录、验收证据与后续规划见 [history/engineering-plan.md](history/engineering-plan.md)；老工具（txtFormat V2.10 / EasyPub）的行为规格与兼容证据见 [reference/txtformat-easypub.md](reference/txtformat-easypub.md)。

## 目录

1. [技术选型与性能基线](#1-技术选型与性能基线)
2. [渲染与跨平台](#2-渲染与跨平台)
3. [中文 IME 方案](#3-中文-ime-方案)
4. [工作区与模块架构](#4-工作区与模块架构)
5. [统一文档模型与事务](#5-统一文档模型与事务)
6. [编辑器策略](#6-编辑器策略)
7. [持久化格式](#7-持久化格式)
8. [许可证与法律边界](#8-许可证与法律边界)

---

## 1. 技术选型与性能基线

### 1.1 目标与决策结论

Novel-Genius 把两款老牌小说工具——txtFormat 文本校对 V2.10（2017，文本清洗/正则规则批处理）与 EasyPub（2015，分章/排版/EPUB/MOBI 成书）——整合为一个现代化编辑器。用户对老工具最大的吐槽是**慢**，因此首要评价指标是数百万字大文本的载入、滚动、全文正则扫描/替换速度与交互跟手度，其次是中文输入法体验（搜索词、书名、作者、章节名等场景）与 Windows 单文件免安装部署。

**选型结论（调研日期 2026-12-26）：Rust + GPUI（`gpui-pre =0.3.14` + Arke 补丁，Apache-2.0），放弃 Tauri / WebView2 hybrid 方案。** 平台策略为核心与 UI 从第一天起跨平台：Windows 首发是范围决策而非技术限制，macOS 可行性已实测验证（§2.2）。

老工具的技术画像（EasyPub 为 .NET 4.0 + SmartAssembly 混淆，txtFormat 为 UPX 加壳的 Win32 + AkelEdit 控件）决定了迁移策略：**不做整包反编译移植**，而采用「行为规格重建 + 现成配置/规则迁移 + 定点逆向取证」。业务规则大量以明文配置存在（`config.xml` 分章正则、`remove.txt`/`custreg.txt` 规则库，实测 GB18030/GBK 编码），可直接经导入器迁移；行为对齐靠自研脏文本样本与老工具的黑盒差分。规格细节见 [reference/txtformat-easypub.md](reference/txtformat-easypub.md)，法律边界见 §8。

### 1.2 GUI 路线对比：Tauri 2 vs GPUI

两条路线的本质区别：Tauri 2 是 Rust 后端 + 系统 WebView（Windows 上为 Edge WebView2）内跑 HTML/CSS/JS，UI 经浏览器排版引擎绘制、前后端走 IPC JSON；GPUI 是 Zed 编辑器使用的纯 Rust 原生 UI 框架，Windows 后端 DirectX 11 渲染 + DirectWrite 文字测量/光栅化，没有 DOM、JS 引擎和跨语言序列化桥。

本机 Tauri 2.13.1 探针（wry 0.58，`custom-protocol` release）遇到三层环境问题，未能稳定测出 GUI：

1. `CreateCoreWebView2Controller` COM 回调在测试会话环境下不触发，wry 内部 `wait_with_pump` 无限挂起；改等待策略、禁 GPU、换 user data 目录等手段均无效，属 Runtime 的 COM 初始化链路异常。
2. 系统同时存在 WebView2 Runtime `142.0.3595.53` 与 156 两个版本，WER 记录到 `msedgewebview2.exe` 加载 142 版 `msedge.dll` 的 `0xc0000005` 崩溃——这类问题最终会变成用户侧「双击闪退」。
3. Tauri 最大卖点（跨平台一次写 UI）在本项目权重低，而 GPUI 探针已证明双平台可行。

官方 crates.io `gpui 0.3.0` 探针性能已很好（§1.3），唯一明显短板是 Windows 中文 IME：`InputHandler` 不完整、候选窗位置错误（实测飞到屏幕边缘 `(1919, 1039)`）。Arke 项目为 `gpui-pre-windows` 维护的补丁序列解决了该问题（§3.2）。crates.io 上 `gpui-pre 0.3.16` 虽含 `invalidate_character_coordinates()`，但**不含** `handle_ime_request` / `IMR_QUERYCHARPOSITION` / `cancel_composition` 等关键修复，因此本项目锁定 Arke `third_party` 副本 `=0.3.14`，随上游验证过的版本同步升级。

### 1.3 性能基线实测（探针数据及其边界）

测试样本：UTF-8 无 BOM 中文小说，12,251,070 字节（12.25 MB），4,235,400 字符（含换行），3,294,927 汉字，97,698 行，1,579 个章节标题（约 423.54 万字）。

**Rust 核心扫描（Tauri 探针 `--bench-core` vs GPUI 探针 `gpui-pre 0.3.14`）：**

| 指标 | Tauri 探针核心 | GPUI 探针 |
| --- | --- | --- |
| 文本载入 | 21.19 ms（另一轮冷读 29.65 ms） | **18.37 ms** |
| 行索引构建（`Vec<usize>`） | 6.97 ms | 8.12 ms |
| 全文字符/CJK/章节统计 | 56.46 ms | **39.40 ms** |
| 字面量正则（21,159 处命中） | 39.82 ms | **33.64 ms** |
| 对话引号正则（26,796 处命中） | 54.06 ms | **44.47 ms** |
| PCRE2 空行后行断言 | 58.84 ms | **50.02 ms** |
| PCRE2 反向引用 | 63.39 ms | **54.85 ms** |
| PCRE2 章节标题扫描（1,579 章） | 41.18 ms | **34.34 ms** |

关键洞察：两条路线的 **Rust 核心扫描耗时几乎相同**，真正决定体感的是 UI 渲染、虚拟滚动与按键/输入法交互链路——这正是 GPUI 相对 WebView2 的优势所在。

**GPUI 交互与渲染（Windows，`gpui-pre 0.3.14` + Arke 补丁）：**

| 指标 | 实测 |
| --- | --- |
| 虚拟滚动 240 步平均帧间隔 | **4.15 ms（≈240.8 fps）** |
| 滚动帧时间 p50 / p95 / p99 / max | 4.16 / 4.43 / **4.60** / 6.13 ms |
| >16.7 ms / >50 ms 卡顿帧 | **0 / 0** |
| 可见行元素构建 | 平均 0.01 ms/行 |
| 输入处理延迟 平均 / p95 / max | **3.98 / 4.62 / 4.81 ms** |
| 常驻内存（单进程） | Working Set ~78–80 MB / Private ~95 MB |
| 微软拼音组字 `IMR_QUERYCHARPOSITION` | 返回 1，`pt=(444,161)`、行高 30（DPI 1.5 下精确落在输入框内），空格正确上屏 |

对照：官方 `gpui 0.3.0` 初版探针在同一样本上载入 25.86 ms、行索引 7.28 ms、统计 45.63 ms，滚动平均 4.61 ms（≈217 fps）、p95 7.02 ms、p99 15.89 ms（2 帧 >16.7 ms），输入平均 4.09 ms；内存 Working Set 78.2 MB / Private 94.6 MB。公开的 Tauri + WebView2 应用进程树常驻内存通常在 200–330 MB 区间（参考公开值，非本机实测）。

**边界限定**：以上均为 `gpui-probe` 探针（`uniform_list` 等高行虚拟滚动）在特定机器、特定样本上的实测，用于验证技术路线与建立回归基线（`--auto-bench`），**不是产品性能承诺**；正式编辑器为软换行变高渲染（§6），负载特征不同。Windows 探针跑出 ≈240 fps 是 DirectX 后端帧调度不受同样 vsync 约束所致，与 macOS 的 30 fps 表象不可直接对比（§2.2）。

### 1.4 文本与正则核心选型

- **正则引擎**：老工具规则重度依赖环视（lookaround）与反向引用，Rust `regex` crate（有限自动机、线性时间）不支持，故主力引擎为 **`pcre2` crate（PCRE2 + 可选 JIT）**；字面量/简单规则走 `regex` 或 Aho-Corasick 多模式预筛（一次扫描找候选，再跑 PCRE2 精确验证），这是上万条规则不卡的关键。设置 `match_limit`/`depth_limit` + 超时防病态正则；执行失败、取消或区间失效不得提交半成品。
- **替换模板**：以 txtFormat 的 `$n` 为兼容基线；模式中的 `\1` 是反向引用、不等于替换语法，`${1}`、命名组、`$$` 等扩展须与旧格式区分。
- **大文本缓冲**：不引入 Rope（`ropey` 依赖已移除，见 `crates/core/Cargo.toml` 注释）；用 `String`/`Vec` + 写时复制 + 后台化 + 阅读分页，基准实测线性扩展（100MB 整理约 1.4s）。行索引用 `Vec<usize>`（97,698 行建索引实测 7–8 ms，编辑后重建无感）。
- **编码**：`encoding_rs` 处理 GBK/GB18030、UTF-8（带/不带 BOM）、UTF-16 LE/BE；嗅探 BOM → 严格 UTF-8 校验 → 回退 GB18030，允许手动覆盖；损坏字节以 `U+FFFD` 标记并告警，不静默吞掉。换行风格入元数据，导出沿用（§5.5）。

### 1.5 关键踩坑教训

- **【真 bug，已修复】UTF-16 下标当 UTF-8 字节下标切字符串**：搜索高亮区间经 `byte_to_utf16` 转换后直接用于 `line[pos..s]` 切片，中文（UTF-8 占 3 字节、UTF-16 占 1 码元）下标错位落在字符中间触发 panic（`end byte index 2 is not a char boundary`）。由此确立架构约定：**内部光标/选区/高亮一律 UTF-8 字节偏移，仅在最外层与 IME/平台交互做 UTF-16 换算**，切片前 `is_char_boundary` 防御（§5.5）。
- **console 子系统黑窗**：探针早期双击附带黑终端、关窗即杀进程被误判闪退，以 `#![windows_subsystem = "windows"]` 消除。
- **自动化测试假崩溃**：跨进程 `SendMessageW(WM_IME_REQUEST)` 不封送 `lparam` 指针，须 `VirtualAllocEx` + `WriteProcessMemory` 远程写结构体，且 ctypes 必须声明 64 位 `argtypes`（否则指针截断 → `0xC0000005` → `0xC000041D`）；`WM_KEYDOWN` 要走 `PostMessageW` 进消息泵（GPUI 在 `translate_accelerator` 处理），但 `PostMessage` 不更新 `GetKeyState` 修饰键状态，组合键须 `SendInput`；无人值守回归优先进程内 `--ime-selftest`，不打全局键盘流。
- **符号定位**：release 默认无函数级调试信息，需 `[profile.release] debug = 2`；`0xe06d7363` 是 MSVC SEH 包装的 Rust panic，优先看 `panic.log`。
- **快捷键冲突**：中文输入法常占用 `Ctrl+Space`（中英文切换），自定义快捷键须避开（Arke 用 `Ctrl+Alt+Space` 替代）。

## 2. 渲染与跨平台

### 2.1 渲染后端

- **Windows**：DirectX 11 渲染图形，DirectWrite 测量/光栅化文字；Arke 补丁附带深度缓冲按需分配、可等待交换链、最小化释放显存、帧调度等实战优化。
- **macOS**：Metal 渲染 + CoreText 字体系统。macOS 是 Zed/GPUI 的第一平台，后端成熟度最高；Arke 补丁只针对 Windows 短板，**macOS 不依赖 Arke 的 IME 修复**。
- 核心库（`pcre2`/`regex`/`encoding_rs`/`zip`/`allsorts`/`serde` 等）100% 跨平台，`crates/core` 零平台代码。

### 2.2 macOS 可行性验证（2026-12-26 实测）

验证机：Apple Silicon Mac，macOS 27.3.1，Xcode 26（Metal Toolchain 27C47），Rust 1.101.0。在 `mac-feasibility-probe` 分支把 `gpui-probe` 实际移植运行成功：中文渲染（PingFang SC）、虚拟滚动、PCRE2 搜索高亮（84 处命中、扫描 29.4 ms、无 panic）、非法正则友好报错均通过；中文 IME 平台层 `NSTextInputClient` 已完整实现（与 Zed 同路径），探针协议跨平台，**人工手测在验证时点尚未完成**（认知状态保留：待双平台多输入法手测确认）。

移植发现的三个真实阻塞点及修复（均已合入）：

1. **补丁 0033 与 Apple 后端 trait 不兼容**（唯一框架层阻塞）：`0033-atlas-images-apart.patch`（移植自上游已合并的 zed-industries/zed#67659）给共享层 trait 加了无默认实现的必需方法（`PlatformAtlas::remove_where`/`texture_bytes`、`AtlasBackend::insert` 增参），而 crates.io 的 `gpui-pre-apple 0.3.14` 未适配（Arke 只维护 Windows 后端）。修复：vendor `gpui-pre-apple` 并在 `metal_atlas.rs` 补齐约 30 行（委托 `AtlasState`、`insert` 暂忽略 `_is_image`、按宽高×像素字节数实现 `texture_bytes`）。其余 43 个共享层补丁逐一审查过，平台中立或带默认实现/`cfg` 门禁，不构成阻塞。
2. **必须显式启用 `font-kit` feature**（最隐蔽的坑）：`gpui-pre-platform` 以 `default-features = false` 引用 `gpui-pre-macos`，不启用 `font-kit` 时 CoreText 被整个编译掉——窗口能开、四边形能画，但**所有文字静默不渲染**，仅一条 WARN。对照实验证实干净 `gpui-pre 0.3.14` 同样如此，属上游 feature 传播设计而非 Arke 补丁问题。修复：目标门禁依赖 `gpui-pre-macos = { version = "=0.3.14", features = ["font-kit"] }`。
3. **应用层 Windows 硬编码**：字体改 `UI_FONT` 常量按平台取值；崩溃诊断（`MessageBoxW`/dbghelp/SEH，约 170 行）逐项 `#[cfg(windows)]`；新增 `--search=<正则>` 启动参数供 CI 驱动高亮路径。对 Windows 构建零影响。

macOS 实测性能（21.5 万字 / 3,960 行 / 120 章样本）：载入 9.0 ms、行索引 5.9 ms、全文统计 39.4 ms、regex/PCRE2 全文扫描 26–31 ms、可见行构建平均 0.11 ms；滚动帧间隔 p50 33.33 ms（≈30 fps）、p99 33.77 ms，>50 ms 仅首帧 1 帧。**33.33 ms 是 vsync 锁定到显示器刷新节奏（测试时显示器处于低刷新率状态），不是处理延迟**；两端处理耗时均亚毫秒级，体感流畅度无差异，滚动期间 ProMotion 会升频。

### 2.3 平台抽象

| 维度 | Windows | macOS | 抽象方式 |
| --- | --- | --- | --- |
| 中文字体 | Microsoft YaHei | PingFang SC | `UI_FONT` 常量按 `cfg` 取值 |
| 修饰键 | Ctrl | Cmd | GPUI keymap 已抽象，绑定写逻辑键 |
| IME | IMM32/TSF（Arke 补丁） | NSTextInputClient（原生） | 共用 `EntityInputHandler`（UTF-16 协议） |
| 配置/恢复路径 | `%APPDATA%\novel-genius` | `~/Library/Application Support/novel-genius` | `core::project::config_dir()`（§7） |
| 崩溃兜底 | SEH + dbghelp 符号化 | panic hook + 日志 | `#[cfg(windows)]` 门禁，统一日志接口 |
| 文件对话框 | 原生 | 原生 | 跨平台对话框 crate |
| 打包 | 单 exe / 免安装 | .app + 签名 + 公证 + dmg | 分平台流程（规划见 02 文档） |

### 2.4 工具链版本

- workspace `rust-version = "1.88"`（锁定的 `encoding_rs` 与 `zopfli` 要求 Rust 1.88+）。
- **`gpui-pre` 实际需要 Rust 1.101+**：Windows 原机 1.96 报 `std::mem::DropGuard` 缺失，macOS 侧 1.97 报 E0658（`Option::map_or_default` 1.101 才稳定），升级 stable 解决。
- macOS 另需 Metal Toolchain：Xcode 26 起着色器编译器为独立组件，`xcodebuild -downloadComponent MetalToolchain`（约 840 MB），否则 `gpui-pre-apple` build script 失败。

## 3. 中文 IME 方案

### 3.1 问题本质：IMM32↔TSF 桥接与 `WM_IME_REQUEST`

官方 `gpui`/`gpui-windows` 在 Windows 走 IMM32，只在 `WM_IME_STARTCOMPOSITION` 设置组字/候选窗，把 `WM_IME_REQUEST` 全交给 `DefWindowProc`。而微软拼音、搜狗、微信输入法等基于 TSF，经 IMM32↔TSF 桥接层发 `WM_IME_REQUEST`（`IMR_QUERYCHARPOSITION` 等）询问「第 N 个字画在哪」；不应答则 `ITfContextView::GetTextExt` 拿到退化值，候选窗飞到屏幕角落。

### 3.2 Arke 补丁（Apache-2.0）

补丁归档于 `patches/gpui-pre-windows/`，vendored 副本在 `gpui-probe/vendor/`：

- **`0039-ime-position.patch`**：完整应答 `WM_IME_REQUEST`——`IMR_QUERYCHARPOSITION`（值 6，校验 `dwSize` 防越界写）、`IMR_COMPOSITIONWINDOW`（`CFS_POINT`）、`IMR_CANDIDATEWINDOW`（`CFS_CANDIDATEPOS`）；光标矩形不可用时退化为 `element_bounds()`；字段失去 IME 上下文时 `ImmAssociateContextEx(..., IACE_DEFAULT)` 恢复（修切控件后微软拼音只能打英文的问题）；提供 `Window::invalidate_character_coordinates()` 主动刷新坐标缓存。
- **`0063-composition-keeps-its-field.patch`**：切换字段时若旧字段在组字，先 `cancel_composition`（`ImmNotifyIME(..., CPS_CANCEL, 0)`）防拼音串框；对 `GCS_RESULTSTR` 空串加 `changes_field` 判断，只有确实存在组字区才写回，防误清空。
- 顺带的体验补丁：`0017-wm-paste`（剪贴板管理工具粘贴）、`0036-last-key-down-repeated`、`0053-cjk-symbols-in-any-locale`（非中文 locale 的 CJK 标点键盘映射）及显存/帧调度优化。

候选窗坐标链路：`WM_IME_REQUEST → handle_ime_request → marked/selected range 起点 + dwCharPos → bounds_for_range → ime_physical_rect（逻辑像素 × scale_factor）→ ClientToScreen → 回填 IMECHARPOSITION`。

上游动态：补丁 0033 对应的 **zed#67659 已上游合并**，未来 `gpui-pre` 新版本自带 atlas 改动后可撤掉 apple vendor 补丁；若 `WM_IME_REQUEST` 等修复也合入官方，可评估回归官方主版本线（截至选型时点尚未合入，见 §1.2）。

### 3.3 输入控件三层协作与协议契约

实现一个能正常中文打字的输入框需要三层配合（参考实现：`gpui-probe/src/main.rs` 的 `ImeSearchBox`/`BoxTextElement`，产品化版本为 `crates/app/src/field.rs` 与 `editor.rs`）：

1. **根元素 `div()`**：`.track_focus` + `.key_context` + `.on_action`（编辑快捷键）+ `.on_mouse_down`（点击定位/双击选词）。
2. **自定义 Element**：`request_layout`/`prepaint`（`shape_line` 排版、组字下划线 TextRun、保存内容矩形）；**`window.handle_input(...)` 必须在 `paint` 阶段调用**，且 Element 应是输入框内唯一内容子元素（`width = relative(1.)`），否则 bounds 被兄弟元素挤偏、候选窗坐标随之错误（实测踩过 186px 缩水宽度的坑）。
3. **Entity 实现 `EntityInputHandler`**：10 个协议方法（`text_for_range`、`replace_text_in_range`、`replace_and_mark_text_in_range`、`unmark_text`、`selected_text_range`、`set_selected_text_range`、`marked_text_range`、`text_length_utf16`、`bounds_for_range`、`character_index_for_point`）。**协议所有下标一律 UTF-16 码元偏移**（IMM32/TSF 规定），内部存 UTF-8 字节偏移，换算只在协议边界发生（`utf16_to_byte`/`byte_to_utf16`，后者带字符边界回退防御）。

`bounds_for_range` 要点：返回**窗口客户区坐标系的逻辑像素**（平台层负责乘 `scale_factor` 与转屏幕坐标，应用层不要重复换算）；用 `text_system().layout_line(...)` + `layout.x_for_index(byte_offset)` 取精确字形 x（混排/全角标点/英文都准，不要手写近似宽度）；**空输入框必须返回非 None 的起点矩形**，否则候选窗飞屏幕角落。输入回调末尾必做三件事：`notify_text_input_changed`（选类变化用 `notify_text_selection_changed`）、`invalidate_character_coordinates()`、`cx.notify()`。

### 3.4 组字（preedit）保护与快捷键

- **组字期间退格不动正文**：`on_backspace` 先判 `marked_range.is_some()` 则直接返回，把退格留给输入法删拼音字母，绝不删已上屏汉字。
- **组字下划线**：按 `marked_range` 把 TextRun 拆三段（普通/下划线/普通），run 的 `len` 是 **UTF-8 字节长度**，总和等于 `content.len()`。
- **快捷键四要素缺一不可**：`actions!` 声明动作、`bind_keys` 注册映射、根元素 `.key_context` 与映射 context 一致、`.on_action` 挂监听。已验证映射：Backspace/Delete、方向键/Home/End（含 shift 扩选）、Ctrl+A/C/X/V、Enter 提交、Escape 优先清组字。鼠标：IBeam 光标、点击按 `closest_index_for_x` 定位、双击选词、拖拽扩选。
- 字符移动使用边界安全函数（`floor_boundary`/`prev_char_start`/`next_char_start`，兼容 UTF-16 surrogate pair）。

### 3.5 macOS 侧

Windows 最大的坑（TSF 候选窗定位）在 macOS 不存在：`gpui-pre-macos` 完整实现 `NSTextInputClient`（`firstRectForCharacterRange`/`insertText`/`setMarkedText`），是 Zed 每天处理中日韩输入的同一条路径；`EntityInputHandler` 协议跨平台通用。多行编辑器 `bounds_for_range` 在 mac 的候选窗定位与多输入法手测仍属待验证项（见 02 文档）。

### 3.6 验证方法

- **进程内协议自检**：`cargo run --release -- --ime-selftest`（gpui-probe），6 项全过（`ime_selftest.json` `all_ok: true`）：空框起点矩形、组字设置 marked_range、查询坐标随拼音长度递增、unmark 保留正文、上屏替换组字区、空替换不破坏字段。
- **真机手测清单**（发版前必过）：点击定位与 IBeam、`zhong` 组字下划线且候选窗贴拼音下方、组字中退格只删拼音、翻页/空格/数字上屏、切焦点后 IME 恢复（IACE_DEFAULT）、方向键/选区/剪贴板、中文搜索高亮无 panic。
- 自动化脚本禁忌见 §1.5（跨进程指针、全局键盘流、消息泵）。

## 4. 工作区与模块架构

### 4.1 Cargo Workspace 布局

```text
Novel-Genius/
├── Cargo.toml        # members = ["crates/core", "crates/app"]，exclude = ["gpui-probe"]
├── crates/
│   ├── core/         # novel-genius-core：纯 Rust 业务核心，零 UI 依赖，跨平台，可单测/CLI
│   └── app/          # novel-genius 桌面程序（GPUI）
├── gpui-probe/       # 独立性能与 IME 基准探针（含 mac 移植），自带 Cargo.lock
│   └── vendor/       # gpui-pre / gpui-pre-windows / gpui-pre-apple 补丁副本
├── patches/          # Arke 补丁归档（gpui-pre 45 / gpui-pre-windows 64 个）+ 上游 README
└── reference/        # 老工具实物资产（gitignored，仅本地兼容基准用）
```

- `gpui-probe` 被 **exclude** 而非成员：它自带 `[patch.crates-io]` 与独立 lock，作为成员会使局部 patch 失效。
- workspace 根统一声明 `[patch.crates-io]`，把 `gpui-pre`/`gpui-pre-windows`/`gpui-pre-apple` 指向 `gpui-probe/vendor/` 同一套 vendored 路径，供 `crates/app` 使用；依赖精确锁 `=0.3.14`（`gpui = { package = "gpui-pre", version = "=0.3.14" }`）。
- release profile：`opt-level = 3`、`lto = "thin"`。

### 4.2 crates/core 模块职责（现状，与 `lib.rs` 模块一览一致）

| 模块 | 职责 |
| --- | --- |
| `text` | 编码探测、严格编解码、换行处理 |
| `rules` | PCRE2（可选 JIT）、字面删除、并行及顺序执行 |
| `rulelib` | 规则库：内置预设 + 导入 custreg/remove，**导入默认禁用** |
| `legacy_import` | txtFormat custreg/remove/审阅词典导入；`easypub_map` 显式映射 EasyPub config.xml（缩进/段间空行/行高/字号迁移，分章正则仅列候选不自动应用） |
| `preset` | 原生格式预设（帮助文档编号 2–32 + ng 核实预设 33–51）与 86 条候选名表逐项核实结论（covered/implemented/deferred） |
| `automation` | 可序列化整理方案 `Plan`，单本/批处理/CLI 共用 |
| `diff` | 字节区间编辑、事务撤销/重做（`UndoStack`）、行级 diff |
| `document` | **唯一权威书籍状态**，版本化增量撤销，全文编辑映射到章/体（§5） |
| `heading` | 统一标题解析/规范化/重编号/诊断（含拼音审阅） |
| `chapter` | 按标题行分章、无损书籍模型、附加表达式分章 |
| `model` | 可编辑书籍模型 `OwnedBook`（合并/拆分/排序/改名/重编号/多级目录） |
| `epub` / `epub_style` | EPUB2/EPUB3、NCX/nav 多级目录、文字/图片封面、样式、字体嵌入 |
| `font` | 按用字子集化 TTF/TTC/OTF（allsorts） |
| `convert` | 简繁字级转换 + 保守词组消歧（`to_traditional_phrased`，826 条 curated 词组、71 个消歧组，部分覆盖需人工复核；`opencc` 为 C 绑定不可用） |
| `review` | 错字/敏感词替换对解析、拼音建议、18 类快速审核（含省略号/破折号/终止标点复杂组合）与逐项修复建议 |
| `kindle` | Calibre 桥接及独立的 Kindle 容器结构检查（kindlegen 为 Windows PE，macOS 不能经 Rosetta 运行） |
| `publication` | 本地保守元数据建议与无 UI 成书导出（桌面与 CLI 共享） |
| `project` / `batch` | `.ngproj` 序列化/自动恢复（§7）、批处理调度 |
| `search` | 查找/替换定位：与规则引擎共用 PCRE2 编译，按章返回命中区间与上下文，供逐处跳转/单点替换 |
| `service` | 统一应用服务入口：桌面/CLI/批处理共用打开、资源解析与导出语义，避免多入口行为分歧 |
| `verify` | 回读本程序生成的 EPUB 与确认书逐章比对（不替代 EPUBCheck 规范校验） |
| `workflow` | 一次计算得到可预览、可提交、可发布的书籍快照；未启用规则不参与执行 |

统一错误类型 `Error`（正则编译/执行、导入、编码、编辑事务冲突、成书、Zip、IO），执行失败/取消/超时不返回部分编辑。

### 4.3 crates/app：装配层 + 职责模块 + 状态结构

`main.rs` 是桌面工作区装配层（`AppView`、全局快捷键 `key_down`），原则为「**唯一已确认文档、只读预览与章内草稿互相隔离**」；`storage.rs` 负责文件操作与恢复会话——只在创建文档时解析 TXT，项目往返与成书直接消费确认过的书籍。原大型模块已按职责拆分（报告 §7.1），业务操作在各职责模块，`state.rs` 只放数据：

| 模块 | 职责 |
| --- | --- |
| `editor.rs` | 多行软换行文本编辑器 `MultiEditor`（章节正文编辑），`shape_text` + `WrappedLine` 软换行与光标↔坐标映射，本地撤销/重做（§6） |
| `field.rs` | 单行文本输入控件 `Field`（书名/作者元数据），完整中文 IME、UTF-16 边界安全、Ctrl/Cmd 分平台，不记录任何输入正文（§6） |
| `panels.rs` | 右侧工具面板装配与通用控件：所有改书操作交给 AppView，预览确认时由主视图接管 |
| `workflow.rs` | 全文替换、规则及章节操作的预览-确认工作流：先生成独立快照，确认时只提交一次（§5.4） |
| `chapters.rs` | 章节整理面板：目录过滤/多选删除/重排去重、本章移动/合并/拆分/层级、批量重编号与全书重分章、章节告警清单 |
| `review.rs` | 审核与审阅工作流：快速审核、精确字符定位、单点/同类最小修复预览、三级忽略（本次/本书/长期）、拼音建议入词表 |
| `dictionary.rs` | 用户词典维护：审阅词/替换对/拼音词的导入、新增、原位编辑、删除与导出；词表内容变化即收回执行授权（NG-004） |
| `rules.rs` | 规则库面板：正则规则/字面清单/规则方案/沙盒及审阅管理界面 |
| `preview.rs` | 校对预览：独立快照、行级差异、逐章跳过/逐处拒绝、确认提交与放弃；确认前绝不修改正式文档 |
| `export_panel.rs` | 导出与项目面板：制作电子书、Calibre/字体/TXT 导出选项、项目存档与恢复存档管理、整理结果展示 |
| `wizard.rs` | 制作向导：六步引导（打开→方案→书籍信息→输出→预览→确认制作），步骤完成约束与未完成原因常显 |
| `batch.rs` | 批处理会话：输入管理、运行/取消/续跑与逐书进度持久化；业务规则在核心 `batch`，本模块只收集参数与展示 |
| `state.rs` | 界面状态结构（只放数据）：`Loaded`/`SearchState`/`ChapterFilterState`/`ProcessingState`/`AuditState`/`RuleEditorState`/`ExportState`/`ProjectState`/`BatchState` |
| `interaction_tests.rs` | gpui 无头交互回归（用户操作链，报告 §9.1），Windows CI 亦运行 |

后台任务模型：耗时操作（全本扫描、打包、外部转换、批处理目录展开）放后台线程，经 channel 把进度/结果送回 GPUI 主线程，带取消令牌；**严禁 UI 线程跑全本正则**。自动恢复存档零克隆（§7.4）。

### 4.4 gpui-probe 独立工程与 vendored 补丁维护

- `gpui-probe` 保留作性能（`--auto-bench`）与 IME（`--ime-selftest`）基准探针，含 macOS 移植；vendor 三个 crate：`gpui-pre`（共享层）、`gpui-pre-windows`（Arke 维护）、`gpui-pre-apple`（本项目为补丁 0033 补齐约 30 行，§2.2）。
- `patches/` 按 crate 归档 `NNNN-name.patch` 全序列 + `removed.txt`（剔除 examples/tests/benches）+ `version.txt`；`patches/UPSTREAM_THIRD_PARTY_README.md` 记录每项改动与上游 Arke 的 `cargo xtask gpui-patches` 工具用法（`check` 校验副本=原版+补丁、`export` 导出改动、`apply <version>` 下载原版并三方合并）。
- **升级流程**：关注 Arke 对新版 `gpui-pre` 的适配 → 用 xtask `apply` 三方合并 → 同步 workspace 与探针的 `=x.y.z` 精确版本及 vendor 副本、更新 patches 归档 → 全量构建 + `--ime-selftest`（6/6）+ 真机手测。zed#67659 已上游合并，届时可撤 apple vendor 补丁；IME 修复若上游化则评估回归官方版本线。

## 5. 统一文档模型与事务

### 5.1 Document：唯一权威

`core::document::Document` 持有唯一已确认的 `OwnedBook`（章节含标题行 heading、正文 body、展示名 title、目录级别 level）与单调递增的 `revision`。**已确认的章节是唯一文档状态；全文字节坐标只在应用某一阶段时有效，绝不据此重新分章。**

- `commit(expected, next)`：乐观并发控制——`expected` 与当前 `revision` 不符即拒绝（返回 false），防止基于过期版本的预览/后台结果覆盖新编辑；打字（`replace_body`）、预览提交、撤销、重做共用同一 revision 序列。
- 只读预览、章内草稿与已确认文档互相隔离（app 层约定），预览不直接改权威状态。

### 5.2 版本化增量撤销

`Document` 内置增量撤销/重做：每次变更生成 `Patch`，**每个补丁只持有另一侧的数据**（正文补丁存被替换区间的旧值与新值，交换即可反向应用；章节结构补丁存被替换的章节向量），不存整本快照。同一事务内各补丁互不相交，变长的章节区间只会有一个。撤销预算上限 `MAX_STEPS = 100` 步、`MAX_BYTES = 32 MiB`，超限丢弃最旧记录，内存可控。

文本级对应物是 `diff::UndoStack`：`apply_stages` 按阶段应用编辑（每阶段坐标相对该阶段输入），**全部成功才提交一条事务**，空阶段不入栈；undo 逆序回放逆向编辑、redo 正向回放，新 apply 清空 redo 分支；还原失败保持栈不变。

### 5.3 apply_stages 边界保护

`document::apply_stages(book, stages)` 把全文坐标编辑安全映射回章/体，每阶段以此前输出的 `OwnedBook::to_text()` 为坐标系，只复制一次输入书、不拼接或重切全文，**任一阶段出错即丢弃全部临时结果**。硬边界规则（违反即 `Error::Edit`，绝不提交半成品）：

- 编辑区间不得乱序、重叠或反向；不得跨越标题/正文/章节边界或超出全文；
- 起止必须落在 UTF-8 字符边界；
- 不得删除标题或正文末尾换行；标题不能清空或拆行；
- 相邻字段分界处的插入归右侧，零长度字段跳过，EOF 归末章；
- 标题被编辑时只同步「与原始行一致」的展示名——手工改名与目录级别不可由全文反推；
- 至少保留一个章节；结构性修改（合并/拆分/排序）走显式章节操作而非全文编辑。

### 5.4 预览-确认工作流

app 层 `workflow.rs` 的 `Preview` 携带创建时的 `version`、独立的结果快照 `next: OwnedBook`、变更章节列表与示例；全文替换、规则流水线、章节操作都先在快照上执行（`apply_stages`），用户在预览中逐章接受/跳过后，**确认时以当前 revision 一次性 `commit`**——版本不符即拒绝，需基于新状态重新生成预览。规则执行的 Dry-Run 差异预览、非破坏性（默认不改磁盘原文件、导出另写新文件）遵循同一模型。

### 5.5 偏移与换行约定

- **偏移**：内部光标/选区/高亮/编辑区间一律 UTF-8 字节偏移，仅在与 IME/平台交互的最外层做 UTF-16 换算（§1.5 panic 教训的类型化）。
- **换行**：内部文本以 LF 为规范换行；txtFormat 兼容规则在共享 CRLF 视图中执行，匹配区间映射回原文，避免「先转 LF 再照搬双行合并规则」丢掉换行前正文字符；源换行风格（lf/crlf/cr）单独记录，导出按源还原。

## 6. 编辑器策略

- **多行软换行编辑器**（`crates/app/src/editor.rs`，已实现）：小说段落动辄上千字，必须软换行——用 `shape_text` + `WrappedLine` 做软换行渲染与光标↔坐标映射，复用 `field.rs` 的 IME/UTF-16 思路；字号 15px、行高 26px，字体按平台取 `UI_FONT`；本地撤销/重做上限 200 步。探针的 `uniform_list` 等高行渲染**只是性能基准，不是最终编辑器**，保留作性能对照。
- **单行输入控件**（`field.rs`，已实现）：书名/作者等元数据编辑；完整中文 IME（组字下划线、候选框定位）、选择/复制/剪切/粘贴/删除（Windows Ctrl、macOS Cmd）；粘贴多行只取第一行；长文横向滚动跟随光标且不越界；内容/选区变化 `cx.notify()` 供主线 observe；**不记录任何输入正文（无日志、无落盘）**。
- **IME 组字**：组字期间退格/删除只作用于拼音不动正文（§3.4）；多行编辑器的 `bounds_for_range` 需加行纵向偏移；双平台多输入法（Win 微软拼音/搜狗/微信；mac 原生拼音/搜狗）手测矩阵见 02 文档。
- **查找替换与导航**：增量搜索、命中计数/跳转、逐个/全部替换纳入事务与预览确认；章节跳转、行号定位、统计常驻状态栏。
- 性能策略：视口只构建可见段落（探针实测 0.01–0.11 ms/行），行高缓存、编辑/缩放/换字体时失效重算；耗时扫描一律后台（§4.3）。

## 7. 持久化格式

- **`.ngproj` 项目存档**（`core::project`，已实现）：单个 JSON 文件，序列化书籍模型、规则库、整理方案 `Plan` 与源文件元数据（编码标签如 `utf-8`/`utf-8-bom`/`utf-16le`/`gb18030`、换行标签 `lf`/`crlf`/`cr`、源路径——仅记录，加载时不读源文件）。格式版本 `PROJECT_VERSION = 2`（V1 存档加载时自动迁移并补齐章节 ID 与默认字段，保存统一写当前版本），读到更高版本直接报错、不做向前兼容猜测；视图状态为可选自由 JSON，核心不解释。内部文本一律 LF，`Project::source_text` 可按源换行/编码还原。
- **原子保存**：同目录临时文件 + 原子改名覆盖目标，中途失败不留半个存档；父目录自动创建。
- **自动保存与崩溃恢复**：`Recovery` 会话在配置目录写 `recovery-<pid>-<时间戳>-<id>.ngproj`，拒绝迟到/重复写入；app 层定时触发 `save_recovery`，崩溃后可从恢复文件找回现场（旧版单一 `recovery.ngproj` 路径仅保留兼容）。
- **配置目录**：`config_dir()` 定位 `%APPDATA%\novel-genius`（Windows）/ `~/Library/Application Support/novel-genius`（macOS）/ `~/.config/novel-genius`（其他）；配置变量为空或相对路径时拒绝回退到工作目录写用户数据。
- 批处理（`core::batch`）与 CLI 复用同一 `Project`/`Plan` 序列化，单本与批量行为一致。

## 8. 许可证与法律边界

- **本项目 Apache-2.0**（workspace `license = "Apache-2.0"`）。
- **只用 Arke 的 `third_party` 补丁副本（Apache-2.0），不复制其 AGPL 的 `crates/` 业务代码**。vendored crate 保留各自 `LICENSE-APACHE`，登记于 `THIRD_PARTY_NOTICES.md`；补丁以「原版 crate + patch 序列」形式归档，可审计、可随上游重放（§4.4）。
- **不搬运反编译代码**：txtFormat/EasyPub 为第三方闭源软件，只提取事实性规则、格式规范兼容逻辑与行为规格，全部代码用 Rust 重新实现；定点逆向（de4dot/dnSpyEx、upx -d/Ghidra）仅在行为卡壳时取证用。
- **规则资产只从用户本机导入**：`custreg.txt`/`remove.txt`/`config.xml`/`css/` 是用户与原作者沉淀的资产，仓库只放自研预设；导入的老规则**默认禁用**，由用户显式启用。
- **`reference/` 已 gitignore**（仅保留 README）：老工具实物与对照产物只留本地做兼容基准，不入库；测试样本库只放自研模拟脏文本，**不含受版权保护的小说正文**；含本地样书正文的 mac 探针截图亦仅本地留存（`docs/assets/mac-probe-*.png` 已 gitignore）。

---

里程碑、能力验收、风险应对与后续规划统一见 [history/engineering-plan.md](history/engineering-plan.md)；老工具行为规格与兼容证据细节见 [reference/txtformat-easypub.md](reference/txtformat-easypub.md)。
