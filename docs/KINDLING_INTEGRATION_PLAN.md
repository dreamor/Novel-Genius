# Kindling 集成评估与待办计划

> **状态**：待办（评估完成，尚未实施，不改代码）。
> **评估日期**：2026-12-31。上游核实基于 `open-greek/kindling` main 分支（`kindling-mobi` v0.46.4，2026-12-16 发版，pushed 2026-12-29）。
> 认知分级沿用 [history/kindle-converter-evaluation](history/kindle-converter-evaluation.md) 的纪律：**已核实**（本项目代码/文档或上游源码、README 原文）／**推断**／**待验证**（需本机实测或真机确认）。

---

## 1. 结论摘要

**可行，且值得纳入开发计划。** Kindling 是 MIT 许可、纯 Rust、可作为库直接编译进 `novel-genius-core` 的 Kindle MOBI/AZW3 构建器，替换的是当前 `kindle/calibre.rs` 的外部 `ebook-convert` 进程桥接（本项目从未调用 kindlegen，kindlegen 只是 EasyPub 的对标物）。收益：消除「用户必须安装 Calibre」这一最大外部依赖，同时原生覆盖 Windows 发布的转换器缺口。

**但有 1 个必须先修的实质冲突**：本项目 `kindle::inspect()` 会把 Kindling 带 HD 图片容器的产物误判为非法（见 §5-K1）。另有无纯 MOBI7 输出、库无条件写 stderr、无取消钩子三项设计差异，以及预发布依赖 `lightningcss` 与单人维护的成熟度风险。

---

## 2. 现状与目标

| 事实 | 证据 |
| --- | --- |
| MOBI/AZW3 现由外部 Calibre `ebook-convert` 转换，转换后 `inspect()` 强制容器复查、格式一致才发布 | `crates/core/src/kindle/calibre.rs`、`crates/core/src/kindle.rs` |
| 导出管线先写 `book.epub`，再按 `formats` 转 `book.mobi`（Dual）/`book-legacy.mobi`（Mobi7）/`book.azw3`（Kf8） | `crates/core/src/publication.rs` `filename` / `write_outputs` |
| 无 Calibre 时：预检、批量、导出面板、`convert_epub*` 一律报「未找到 Calibre」 | `crates/core/src/service.rs:212`、`crates/core/src/batch.rs:218`、`crates/app/src/main.rs` `converter_status`、`crates/app/src/export_panel.rs` |
| 用户可显式指定转换器路径（CLI `--converter` / 桌面「Calibre 转换器路径」） | `crates/core/src/bin/ng-book.rs`、`crates/app/src/state.rs` `converter_field` |

**目标**：把转换层抽象为可替换的引擎，Kindling 作为库集成成为默认实现；Calibre 保留为可选回退（mobi7 与对照基线）。

---

## 3. Kindling 上游核实事实（2026-12-31，源码/README 原文）

| 项 | 核实结果 |
| --- | --- |
| 定位 | 「The missing Kindle toolkit」，主打词典、漫画、成书；库 crate 名 `kindling`（发布名 `kindling-mobi`） |
| 版本 / 活跃度 | v0.46.4（2026-12-16）；仓库 2026-04-06 创建，2026-12-29 仍在提交；71 star / 11 fork / 1 open issue，基本单一维护者 |
| 许可 / 工具链 | MIT；edition 2024，rust-version **1.88**（工作区 MSRV 1.92，兼容） |
| 输出形态 | 默认 **KF8-only `.azw3`**；`--legacy-mobi` 产**真双格式** KF7+KF8（KF7 正文由 `build_text_content` 生成，不是识别 stub）；**没有纯 MOBI7 输出** |
| 库 API | `pub mod mobi`：`build_mobi(opf_path, output_path, …)`、`build_mobi_from_extracted_with_fonts(&ExtractedEpub, …)`；`pub mod epub::extract_epub` 可自行解包；另有 `validate`（KDP 预检）、`repair`、`mobi_rewrite`、`mobi_check`、`mobi_dump`、`font_injection` 等公开模块 |
| 双格式容器 | KF7 头 version=6，独占记录 `BOUNDARY`，EXTH 121 指向 KF8 Record 0；KF8-only 无 EXTH 121、头 version=8 —— 与本项目 `inspect()` 判定基本对应（除 §5-K1） |
| 中文/排版相关 | 层级目录（卷/章）按 kindlegen 的 NCX 布局生成；`zh-CN` → LCID 0x0804；无嵌入字体时剥离 `font-family` 让 Kindle Aa 菜单生效；清单内 TTF/OTF 嵌为 KF8 FONT 记录并解 IDPF/Adobe 混淆；书内链接解析为 `filepos` / `kindle:pos` |
| 依赖 | clap 4、scraper 0.26（连带 ego-tree 0.11）、lightningcss **1.0.0-alpha.71**（预发布）、zip 9.3.0、image 0.25、quick-xml 0.41、ttf-parser 0.25.1、flate2、memchr、regex、rayon、anyhow。本仓库 `Cargo.lock` 已有 zip 9.10.1、image 0.25.10、quick-xml 0.41.0、ttf-parser 0.25.1、flate2、memchr、regex、rayon、anyhow、clap；**新增主要为 scraper 与其 html5ever 依赖树、lightningcss 预发布版** |
| 测试 | 号称作 1000+；CI 跑 fmt + 全测 + epubcheck 作业；与 kindlegen 做字段级 parity 对比；但有 `--no-validate`、`--no-self-check` 等旁路 |
| 稳定性 | 0.x 曾有破坏性变更；`ExtractedEpub::from_epub_path` 仍挂 `#[allow(dead_code)]` 未被 CLI 使用 |

---

## 4. 集成形态

| 方案 | 结论 |
| --- | --- |
| **A. 作为库编译进 `novel-genius-core`（推荐）** | MIT 兼容；无外部进程、无用户安装负担；复用现有「暂存 → `inspect` 复查 → 格式一致才发布」流程；直接解决 Windows 发布转换器问题 |
| B. 随仓库分发 `kindling-cli` 二进制 | 不推荐：引入多平台二进制分发/签名/公证负担，与 `THIRD_PARTY_NOTICES.md` 不打包第三方程序的立场冲突 |
| C. 仅文档指引用户自行安装 `kindling-cli` 并用 `--converter` 指定 | 不推荐作为主方案，可作过渡手段验证 |

**推荐 A**。新增 `crates/core/src/kindle/kindling.rs`，与 `calibre.rs` 并列；`crates/core/src/kindle.rs` 顶层抽转换器选择接口（目标抽象：`locate` / `convert` / 取消与超时）。`Dual` → `kf8_only=false`；`Kf8` → `kf8_only=true`；`Mobi7` → 仍走 Calibre 回退（或按决策移除，见 §7-1）。

---

## 5. 必须先处理的问题与风险

| # | 问题 | 级别 | 证据与说明 |
| --- | --- | --- | --- |
| K1 | **`inspect()` 误杀带 HD 图片容器的产物**。Kindling 在存在「>128 KB 被压小但保留原图」的图片时，于 EOF 之后追加 HD 容器（`BOUNDARY` + `CONT` + `CRES`… + `CONTBOUNDARY` + `EOF`），该容器第一条记录也是 `BOUNDARY`。`crates/core/src/kindle.rs:89-95` 对全文件扫描独占 `BOUNDARY`，出现第二个即报 `InconsistentBoundary`；KF8-only 带 HD 容器时同样落进 `_` 分支报错。带一张 >128 KB 封面即可命中 | **阻断** | 上游 `src/mobi.rs` `HdContainer::into_records()`；本项目 `crates/core/src/kindle.rs:89-95`。**推断，待 Phase 0 实测确认** |
| K2 | **产不出 `KindleFormat::Mobi7`**（`book-legacy.mobi`，Calibre `--mobi-file-type old`）。枚举、CLI `--format mobi7`、桌面导出面板都暴露了它 | 功能缺口 | `crates/core/src/kindle.rs:11`、`crates/core/src/bin/ng-book.rs`、`crates/app/src/state.rs` |
| K3 | **库无条件写 stderr**（`src/mobi.rs` 中约 74 处 `eprintln!`，含 “Detected book content…”、“Wrote … bytes”）。进程内调用会把英文进度混入 CLI / 批处理 stderr，可能影响既有输出约定与测试断言 | 中 | 上游源码统计 |
| K4 | **无超时/取消钩子**。`build_book_mobi` 为同步一次性调用，无回调、无取消点；现有 `convert_epub_controlled(cancel, timeout)` 的协作取消语义无法在进程内等价实现 | 中 | 上游函数签名；`crates/core/src/kindle/calibre.rs:105` |
| K5 | 依赖风险：`lightningcss` 为预发布版（`1.0.0-alpha.71`），MSRV 兼容性与编译耗时未实测；scraper/html5ever 会显著增加编译树 | 中 | 上游 `Cargo.toml`；本项目 `Cargo.lock` 无 scraper/lightningcss |
| K6 | 成熟度：6 个月新项目、单一维护者、0.x API；验证重心为词典/漫画/日文竖排，**中文横排小说不在其重点测试面** | 中 | 仓库元数据、README |
| K7 | 双格式 `book.mobi` 体积翻倍、PalmDB 65535 记录上限折半（上游 README 明确提示） | 低 | 上游 README |

---

## 6. 分阶段开发计划（每阶段有验收门槛）

### Phase 0 冒烟验证（零仓库代码改动）
- 用 `kindling-cli` 官方 release 转换为本项目样本（默认 EPUB2；另测 `epub3_default`）的 Dual 与 AZW3。
- 过现有 `kindle::inspect()`；**重点构造一张 >128 KB 封面验证 K1 是否复现**。
- 中文横排回归：分章、层级目录（卷/章）、首行缩进、标点、嵌入字体与 Aa 菜单、零宽空格；与 Calibre 产物做结构化 diff。
- 计时：4,235,000 字级样本的耗时与内存峰值；不引 README 单方宣称的性能数字。
- **门槛**：所有差异有记录且可接受；K1 复现则先修再进入 Phase 2。

### Phase 1 抽象转换层（纯重构，行为不变）
- 抽 `KindleConverter` 接口（定位 / 转换 / 取消与超时），先以 Calibre 为唯一实现接入。
- 现有测试全绿（`cargo test --workspace`、clippy、fmt）。
- 产出决策：`Mobi7` 去留（§7-1）。

### Phase 2 引入 Kindling 库并修 `inspect()`
- 在 `crates/core/Cargo.toml` 引入 `kindling-mobi = "=0.46.x"`（钉死版本）；`THIRD_PARTY_NOTICES.md` 补 MIT 声明（含内嵌 `ordt_greek.bin` 来源说明）。
- 实现 `crates/core/src/kindle/kindling.rs`；Dual/Kf8 默认走 Kindling，Mobi7 走 Calibre 回退（或已移除）。
- 修 `crates/core/src/kindle.rs` `inspect()` 的 `BOUNDARY` 判定：只认首个分版标记，允许 EOF 之后的 HD 容器再次出现 `BOUNDARY`；补 HD 容器形态单测。
- K3 stderr：先接受（GUI 不展示）；若破坏 CLI/批处理断言，优先向上游提 PR 加静默开关，不在本地劫持进程级 stderr。
- K4 取消：推荐最小可行——Keep kindling 路径以「超时下限 + 线程隔离」实现，并在 `docs/CLI.md` 写明「Kindling 路径不支持中途取消」；保留 Calibre 回退可取消。
- **门槛**：冒烟样本落成 `#[ignore]` 门控集成测试（沿用现有环境变量门控纪律，新增如 `NOVEL_GENIUS_KINDLING`），三格式 + 容器复查通过。

### Phase 3 入口与界面
- `service.rs` / `batch.rs` / `main.rs` 的「未找到 Calibre」提示与预检改为「Kindle 转换内置（无需安装）」，仅 `--converter` 显式指定时走 Calibre 回退。
- `export_panel.rs` 的「Calibre 转换器 · MOBI/AZW3 需要」改为「可选：Calibre 回退路径」；`state.rs` 文档注释同步。
- CLI `--format` 语义、`--converter` 对 Kindling 的措辞更新；默认格式是否从 `mobi` 改 `azw3` 依 §7-2 决策。

### Phase 4 文档与发布验证
- 同步：`docs/DESIGN.md` §4.2、`docs/STATUS.md`、`docs/INSTALL.md`、`docs/TROUBLESHOOTING.md`、`docs/CLI.md`、`README.md`、`CHANGELOG.md`、`docs/history/kindle-converter-evaluation.md`（追加复核结论，不改历史正文）。
- Windows `desktop-windows` 跑一次无 Calibre 的三格式导出；Kindle 真机验收仍列外部验收（`docs/STATUS.md` §5）。

---

## 7. 待决策项（开工前需拍板）

1. **`KindleFormat::Mobi7` 是否保留**？若不保留：Kindling 路径统一、可彻底去 Calibre 依赖；若保留：Calibre 作为 mobi7 可选回退，用户仍需装 Calibre 才能导出旧格式。
2. **默认 Kindle 格式是否从 `mobi`（Dual）改为 `azw3`（KF8-only）**？Kindling 官方默认 KF8-only；Dual 仅作 `--legacy-mobi` 选项。
3. **能否接受库直接写 stderr 英文进度**？不接受则先向上游提 PR 提供静默开关，或延后 Phase 2。

---

## 8. 验证清单（冒烟标准，零代码改动可执行）

| # | 验证项 | 通过标准 |
| --- | --- | --- |
| 1 | EPUB2 接受度（默认导出）→ Dual + AZW3 | 转换成功；警告逐条记录 |
| 2 | EPUB3 接受度（`epub3_default`）→ Dual + AZW3 | 同上 |
| 3 | 容器结构：输出过 `kindle::inspect()` | Dual 判 Dual、AZW3 判 Kf8；HD 容器样本 §5-K1 单独确认 |
| 4 | 与 Calibre 产物差分（目录/封面/字体/分章/标点/缩进） | 差异逐条记录且有结论 |
| 5 | 中文横排回归（自造脏文本样本，不用受版权正文） | 无丢字/误删；样式语义保留 |
| 6 | 性能（对标 423.5 万字目标样本） | 记录实测值，不引用 README 宣称 |
| 7 | KDP 预检（`validate`）对项目样本的报错 | 逐条评估是否需在导出前展示 |

---

## 9. 参考证据

- 上游：<https://github.com/open-greek/kindling>（README、`Cargo.toml`、`src/lib.rs`、`src/mobi.rs`、`src/extracted.rs`、`src/opf.rs`；GitHub API 元数据与 releases；核实日期 2026-12-31）
- 本项目：`crates/core/src/kindle.rs`、`crates/core/src/kindle/calibre.rs`、`crates/core/src/publication.rs`、`crates/core/src/workflow.rs`、`crates/core/src/service.rs`、`crates/core/src/batch.rs`、`crates/core/src/bin/ng-book.rs`、`crates/app/src/main.rs`、`crates/app/src/state.rs`、`crates/app/src/export_panel.rs`、`Cargo.toml`、`Cargo.lock`
- 相关历史：`docs/history/kindle-converter-evaluation.md`（2026-12-28 将 Kindling 列为观察名单）、`docs/reference/txtformat-easypub.md` §16
