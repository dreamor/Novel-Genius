# 第三方组件与许可证说明

本项目在选型与验证阶段参考、复用了以下开源组件。发布 `Novel-Genius` 正式版本时，请随安装包或「关于 / 第三方许可」页面保留对应的许可证文本。本文件的依赖清单来自 workspace `Cargo.toml` / `crates/*/Cargo.toml`，精确版本以 `Cargo.lock` 为准。

## 1. GPUI（`gpui-pre` / `gpui-pre-platform` / `gpui-pre-windows` 0.3.14）

- 上游项目：Zed Industries — GPUI（`https://github.com/zed-industries/zed`）
- 包名：`gpui-pre` 0.3.14、`gpui-pre-windows` 0.3.14（Zed 每周预发布快照，`gpui_platform` 为对应平台启动封装）
- 许可证：**Apache License 2.0**（`gpui-probe/vendor/*/LICENSE-APACHE`）

## 2. Arke 对 GPUI 的补丁与 `third_party` 副本

- 来源项目：Arke（`https://github.com/Koimsurai/Arke`）
- 参考与复制版本：commit `87fbe97`（2026-12-25，`Merge pull request #2800 ... integ/0.15.1`）
- 复制路径：`third_party/gpui-pre`、`third_party/gpui-pre-windows`，以及 `third_party/patches/` 下对应补丁序列（已归档到本仓库 `patches/` 目录）
- **许可证说明**：
  - Arke 应用自身的源码（其仓库 `crates/`、`tools/` 等）使用 **AGPL-3.0**。
  - Arke 仓库 `third_party/README.md` 明确声明：`third_party/` 下的补丁 crate 副本“keep their own license (`LICENSE-APACHE`)”，即 **Apache-2.0**。
  - 本仓库 `gpui-probe/vendor/` 中的内容逐字节来自 Arke 的 `third_party/` 副本，遵循 **Apache-2.0**。
  - **边界约定**：后续开发仅参考 Arke 的设计思路或修改 `vendor/` 内 Apache-2.0 的 GPUI 平台代码；不要将 Arke `crates/` 下的 AGPL-3.0 业务代码（例如 `text_input.rs` 整段源码）复制进本项目，以免整个项目被 AGPL 传染。若确需引用 Arke 应用层源码片段，应先评估开源协议影响。

## 3. 核心功能依赖（Rust crates.io，当前 workspace 使用）

| Crate | 版本（参考） | 用途 | 常见许可证 |
| --- | --- | --- | --- |
| `pcre2` | 0.2 | PCRE2 正则绑定（支持环视、反向引用、JIT） | Unlicense OR MIT |
| `regex` | 1.13 | 线性时间简单正则 | MIT / Apache-2.0 |
| `aho-corasick` | 1.1 | 多模式字面量预筛 | Unlicense / MIT |
| `rayon` | 1.10 | 规则并行执行 | MIT / Apache-2.0 |
| `similar` | 2 | 行级 diff 与增量差异 | Apache-2.0 |
| `encoding_rs` | 0.8 | GBK/GB18030/UTF-16 编码识别与转换 | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| `zip` | 2.4 | EPUB2/EPUB3 容器写入与回读 | MIT |
| `tempfile` | 3.x | 同目录暂存与禁止覆盖的输出发布 | MIT / Apache-2.0 |
| `roxmltree` | 0.21 | 解析 OPF、NCX 和 XHTML | MIT / Apache-2.0 |
| `allsorts` | 0.17 | 字体解析与按用字子集化 | Apache-2.0 |
| `serde` / `serde_json` | 1 | 项目存档、规则库与报告序列化 | MIT / Apache-2.0 |
| `thiserror` | 2 | 统一错误类型 | MIT / Apache-2.0 |
| `rfd` | 0.15 | 桌面原生文件对话框 | MIT |
| `embed-resource` | 3 | Windows 资源与图标嵌入（构建期） | MIT |

> 其他传递依赖（含 `zopfli` 等）以 `Cargo.lock` 为准；正式分发时须随产物附实际编译版本的许可证文本。

## 4. 原版参考软件（仅作功能对标与格式兼容参考，未内嵌其二进制）

- **txtFormat 文本校对 V2.10**：随附 `remove.txt`、`custreg.txt` 等规则库使用 GB18030 编码；本项目在导入兼容层中支持读取用户本地安装目录中的这些规则文件，不默认打包分发第三方规则文件。
- **EasyPub**：仅对照配置和本机产物。EPUB2 打包与排版样式由本项目实现，未集成 EasyPub、kindlegen 或其样式模板。
- **Calibre**：`ng-book` 调用用户提供的外部 `ebook-convert` 程序，未把 Calibre 打包进本项目。程序和源代码见 https://calibre-ebook.com/ 。

## 5. PCRE2 原生库

根工作区默认通过 `pcre2-sys` 静态构建其随附的 PCRE2，不要求用户安装 Homebrew 的动态库。发布二进制时应附上所用版本的 PCRE2 许可证及所启用组件的许可声明（含 JIT / SLJIT）；不能仅列 Rust 绑定的许可证。
