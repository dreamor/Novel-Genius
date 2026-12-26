# 第三方组件与许可证说明

本项目在选型与验证阶段参考、复用了以下开源组件。发布 `Novel-Genius` 正式版本时，请随安装包或「关于 / 第三方许可」页面保留对应的许可证文本。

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

## 3. 核心功能依赖（Rust crates.io，当前探针使用）

| Crate | 版本（参考） | 用途 | 常见许可证 |
| --- | --- | --- | --- |
| `ropey` | 1.6 | 大文本 Rope 数据结构、行索引 | MIT / Apache-2.0 |
| `pcre2` | 0.2 | PCRE2 正则绑定（支持环视、反向引用、JIT） | MIT |
| `regex` | 1.13 | 线性时间简单正则 | MIT / Apache-2.0 |
| `encoding_rs` | 0.8 | GBK/GB18030/UTF-16 编码识别与转换 | BSD-3-Clause / MIT |

## 4. 原版参考软件（仅作功能对标与格式兼容参考，未内嵌其二进制）

- **txtFormat 文本校对 V2.10**：随附 `remove.txt`、`custreg.txt` 等规则库使用 GB18030 编码；本项目在导入兼容层中支持读取用户本地安装目录中的这些规则文件，不默认打包分发第三方规则文件。
- **EasyPub**：随附 `config.xml`、`ereaders.xml` 和 `css/` 样式模板。本项目在兼容层中支持读取用户的 `config.xml` 正则配置与 CSS 模板；MOBI 转换若调用外部 `kindlegen`（亚马逊已停止分发的工具），由用户自行提供本地二进制，程序不内置分发。
