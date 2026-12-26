# 04 macOS 跨平台可行性验证

> 验证日期：2026-12-26
> 验证机器：Apple Silicon Mac，macOS 27.3.1，Xcode 26（Metal Toolchain 27C47），Rust 1.101.0
> 结论：**Windows + macOS 双平台完全可行**。本仓库的「只做 Windows」是范围决策，不是技术限制。
> 本文档记录在 `mac-feasibility-probe` 分支上把 `gpui-probe` 实际移植到 macOS 并运行成功的全过程。

---

## 1. 结论摘要

| 验证项 | 结果 |
| --- | --- |
| Arke 补丁版 `gpui-pre 0.3.14` 在 macOS 编译 | ✅ 通过（补丁本身平台中立） |
| 探针窗口打开、中文文本渲染 | ✅ 通过（PingFang SC） |
| 虚拟滚动列表 / 行号 / 章节标题 | ✅ 通过 |
| PCRE2 全文搜索 + 中文高亮（UTF-16↔UTF-8 边界） | ✅ 通过，84 处命中高亮正确，无 panic |
| 非法正则错误兜底 | ✅ 状态栏友好报错，不闪退 |
| 自动基准（`--auto-bench`） | ✅ 载入 9.0 ms / 索引 5.9 ms / 全文扫描 ~28 ms（21.5 万字样本） |
| 中文输入法（IME） | ⏳ 平台层 `NSTextInputClient` 已完整实现（与 Zed 相同路径），探针 `EntityInputHandler` 协议跨平台，**待人工手测** |

实测截图（含本地样书正文，仅存于原探针工作区，不随开发分支分发）：

- `docs/assets/mac-probe-rendering.png` —— macOS 上渲染 3960 行中文小说列表
- `docs/assets/mac-probe-search-highlight.png` —— 搜索「武魂」84 处命中、黄色高亮、扫描 29.4 ms

---

## 2. 移植过程发现的三个真实阻塞点（均已解决）

### 2.1 Arke 补丁 0033 与未打补丁的 Apple 后端 trait 不兼容（唯一的框架层阻塞）

`patches/gpui-pre/0033-atlas-images-apart.patch`（移植自上游已合并的 zed#67659）给共享层 trait 加了**无默认实现的必需方法**：

- `PlatformAtlas::remove_where` / `PlatformAtlas::texture_bytes`
- `AtlasBackend::insert` 增加 `is_image: bool` 参数、新增 `texture_bytes`

而 crates.io 的 `gpui-pre-apple 0.3.14`（Metal 渲染器所在 crate，Arke 只维护 Windows 后端，未适配 Apple）没有这些实现，macOS 编译报 3 个错误（E0046 ×2、E0050 ×1）。

**修复**：把 `gpui-pre-apple 0.3.14` 也 vendor 进来（`gpui-probe/vendor/gpui-pre-apple/`），在 `metal_atlas.rs` 补齐约 30 行：

- `MetalAtlas::remove_where` / `texture_bytes` 直接委托给补丁已提供实现的 `AtlasState`；
- `MetalAtlasTextures::insert` 接受 `_is_image`（暂忽略图片分页优化，保持补丁前分配行为）；
- `MetalAtlasTextures::texture_bytes` 按纹理宽高 × 每像素字节数计算。

其余 43 个共享层补丁逐一审查过：要么平台中立、要么新增 trait 方法带默认实现（如 0007 `drag_threshold`、0018 `on_hit_test_window_control_at`、0023 `set_activation_token`）、要么有 `cfg` 门禁（0010/0024/0025 等），**不构成跨平台阻塞**。

### 2.2 macOS 后端必须显式启用 `font-kit` feature（最隐蔽的坑）

`gpui-pre-platform` 以 `default-features = false` 引用 `gpui-pre-macos`；不启用 `font-kit` 时 CoreText 字体系统被整个编译掉，**窗口能开、四边形能画，但所有文字静默不渲染**，只有一条 WARN 日志：

```
gpui_macos was compiled without the `font-kit` feature, so no text will be rendered.
```

对照实验证实：不打任何 Arke 补丁的干净 `gpui-pre 0.3.14` 同样不渲染文字——即此坑与 Arke 补丁无关，是 GPUI 上游的 feature 传播设计。

**修复**：`gpui-probe/Cargo.toml` 增加目标门禁依赖：

```toml
[target.'cfg(target_os = "macos")'.dependencies]
gpui-pre-macos = { version = "=0.3.14", features = ["font-kit"] }
```

### 2.3 探针应用层的 Windows 硬编码（小改动）

- `font("Microsoft YaHei")` 硬编码 ×5 → 改为 `UI_FONT` 常量（macOS 用 `PingFang SC`，Windows 不变）；
- 崩溃诊断代码（`MessageBoxW` / dbghelp 符号化 / SEH filter，约 170 行）→ 逐项加 `#[cfg(windows)]`，`main()` 中条件调用；
- 新增 `--search=<正则>` 启动参数，便于无 UI 自动化条件下驱动高亮渲染路径（CI 可用）。

以上改动对 Windows 构建零影响（cfg 门禁 + 仅 mac crate 的 vendor 补丁）。

---

## 3. 环境要求（macOS 侧）

- Rust **1.101+**（`gpui-pre-macos` 用了 1.101 稳定的 `Option::map_or_default`；1.97 编译报 E0658）。
- Xcode 26 起 Metal 着色器编译器是独立组件：`xcodebuild -downloadComponent MetalToolchain`（约 840 MB），否则 `gpui-pre-apple` build script 失败。
- 本机 cargo 镜像（aliyun）若落后于锁文件版本，可用 `--config 'source.aliyun.registry="sparse+https://rsproxy.cn/index/"'` 临时切换，不改全局配置。

## 4. macOS 实测性能（21.5 万字 / 3960 行 / 120 章样本）

| 指标 | macOS 实测 | 说明 |
| --- | --- | --- |
| 载入 | 9.0 ms | 与 Windows 同级 |
| 行索引 | 5.9 ms | 与 Windows 同级 |
| 全文统计 | 39.4 ms | 与 Windows 同级 |
| regex / PCRE2 全文扫描 | 26–31 ms | 环视 / 反向引用均正常 |
| 可见行元素构建 | 0.11 ms 平均 | UI 构建极快 |
| 滚动帧间隔 | p50 33.33 ms（≈30 fps） | **vsync 锁定到显示器刷新节奏**，非处理延迟；p99 33.77 ms，>50 ms 仅首帧 1 帧 |

注：Windows 探针跑出 240 fps 是因为 DirectX 后端帧调度不受同样 vsync 约束；macOS 的 33.33 ms 是显示刷新间隔（测试时显示器处于低刷新率状态），滚动期间 ProMotion 会升频。两端「处理耗时」都是亚毫秒级，体感流畅度无差异。

## 5. 为什么 macOS 反而比 Windows 省心

1. **IME 不是问题**：Windows 上最大的坑（TSF 候选窗定位）在 macOS 不存在——`gpui-pre-macos` 完整实现 `NSTextInputClient`（`firstRectForCharacterRange` / `insertText` / `setMarkedText`），就是 Zed 每天在 mac 上处理中日韩输入的同一条路径。探针的 `EntityInputHandler`（UTF-16 协议）跨平台通用。
2. **macOS 是 Zed/GPUI 的第一平台**：Metal + CoreText 后端成熟度最高，Arke 补丁只针对 Windows 短板。
3. **核心库 100% 可移植**：`ropey` / `pcre2` / `regex` / `encoding_rs` / `zip` 全是跨平台 crate，规划中的 `crates/core` 无需任何平台代码。

## 6. 正式双平台发布的剩余工作

| 工作项 | 量级 |
| --- | --- |
| 把本分支的 vendor/feature/cfg 改动合入正式 workspace | 小（已完成原型） |
| macOS 中文 IME 人工手测（微软拼音 mac 版 / 搜狗 / 原生拼音） | 小 |
| 多行编辑器 `bounds_for_range` 在 mac 的候选窗定位验证 | 小 |
| 快捷键约定（Cmd vs Ctrl，GPUI keymap 已抽象） | 小 |
| mac 打包：.app bundle + 签名 + 公证（notarization） | 中 |
| `kindlegen` 桥接在 mac 上改用 Kindle Previewer CLI | 小 |
| CI 增加 `macos-latest` runner（Windows 已有规划） | 小 |
| 跟随上游升级：zed#67659 已合并，未来 gpui-pre 新版本会自带 atlas 改动，届时可撤掉本分支的 apple vendor 补丁，只保留 Arke Windows IME 补丁 | 维护期 |

## 7. 对原方案决策的建议

- 文档 01/03 的「首版只做 Windows」作为**范围决策**依然合理（先聚焦核心用户群），但架构上应按双平台预留：`crates/core` 零 UI 依赖的规划已经做对了。
- 风险清单中「Arke 停更」一项可补充：macOS 侧不依赖 Arke（只需上游 gpui-pre + font-kit feature），Windows 侧才依赖其 IME 补丁——双平台反而分散了单点维护风险。
- 若未来决定双平台同步首发，本分支证明额外成本主要是 mac 打包签名与 IME 手测，而非框架移植。