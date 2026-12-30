# Kindle 转换器替代评估（历史档案）

> **📜 已归档**：评估写入 2026-12-28，结论供当时决策引用；当前状态见 [STATUS](../STATUS.md)。

- **日期**：2026-12-28
- **性质**：纯评估，未改任何代码。结论供后续决策与验收引用。
- **认知状态分级**（沿用 [history/engineering-plan](engineering-plan.md) 的纪律）：
  - **已核实**：本项目代码/文档实物，或对方仓库源码、README、审计文档原文；
  - **推断**：由已核实事实推出，未经本机实测；
  - **待验证**：需实测、真机或外部平台才能确认。
- 本文所有「对方仓库」结论均于 2026-12-28 通过 GitHub API 读取源码/README 核实，非转述。

---

## 1. 背景与问题定义

### 1.1 本项目现状：从未调用 kindlegen，实际桥接器是 Calibre

| 事实 | 证据 |
| --- | --- |
| MOBI/AZW3 转换经外部 Calibre `ebook-convert` 进程 | `crates/core/src/kindle/calibre.rs`（`--mobi-file-type both/old`，AZW3 走输出插件） |
| 转换后强制容器结构复查，格式不符即拒绝发布 | `crates/core/src/kindle.rs` `inspect()`；`calibre.rs` `convert_epub()` |
| 导出管线：先 `book.epub`，再按 formats 转 `book.mobi`（Dual）/`book-legacy.mobi`（Mobi7）/`book.azw3`（Kf8） | `crates/core/src/publication.rs` |
| CLI 暴露 `--format mobi(默认双格式)/epub/mobi7/azw3/all` 与 `--converter` | `crates/core/src/bin/ng-book.rs` |
| kindlegen_v2.9.exe 为 Windows PE，macOS 不能运行（Rosetta 2 也不行） | `docs/DESIGN.md` §4.2、`docs/history/engineering-plan.md` 开篇、`docs/reference/txtformat-easypub.md` §16 |
| kindlegen 高级选项（strip/sync/periodical/ASIN）为延后项，「以 Calibre 替代」 | `docs/history/engineering-plan.md` §2.2、§6.3 |
| Calibre 由用户自备，不随仓库分发；无 Calibre 时优雅失败保留 EPUB | `THIRD_PARTY_NOTICES.md` §4、`docs/history/engineering-plan.md` §2.2 |

**因此真正的问题是：Epub3-Kindle 能否替换 Calibre 桥接层**（即现在 kindlegen 的替代者），而不是替换一个本项目从未调用的 kindlegen。Epub3-Kindle README 中「改名成 kindlegen.exe 顶替老脚本」的玩法对本项目无意义。

### 1.2 kindlegen 与 EasyPub 的关系（回答「kindlegen 是 EasyPub 用的吗」）

**是。** EasyPub（Windows 版）的 MOBI 输出走其随附 kindlegen v2.9：

- `config.xml`：`kindlegenexe = kindlegen_v2.9.exe`、`kindlegencompress = 1`、`kindlegenoption` 空（`docs/reference/txtformat-easypub.md` §12 配置对照表）；
- 随附 `bin/kindlegen_v2.9.exe`（7.9 MB，Windows PE）（`docs/reference/txtformat-easypub.md` §16）；
- 两份 MOBI 样本 EXTH 204/205/206 = 200/2/9，与 kindlegen v2.9 生成器元数据吻合（`docs/reference/txtformat-easypub.md` §14.2）。

**分工**：EasyPub 自己做 EPUB2 打包（DotNetZip 推断），kindlegen 只承担 EPUB→MOBI 一步。这也解释了本项目的对齐策略：EPUB2 打包对齐 EasyPub，MOBI 桥接另选原生方案。

**证据边界**（`docs/reference/txtformat-easypub.md` §16 原文）：未捕获 EasyPub 实际调用 kindlegen 的进程命令行；`mobistrip/mobisync/mobiperiodical` 不能直接翻译成 `-strip/-sync/-periodical`；压缩开关映射与 `kindlegenoption` 透传方式均未证实。

---

## 2. Epub3-Kindle 详评

仓库：<https://github.com/cbz-tools/Epub3-Kindle>（crates.io：`epub3-kindle`）

### 2.1 项目概况（已核实：仓库源码 / README / CHANGELOG / 审计文档）

| 项 | 值 |
| --- | --- |
| 定位 | EPUB → AZW3（纯 KF8）/ MOBI（极简 KF7 兼容段 + KF8 阅读内容）转换器，Rust 库 + CLI |
| 版本 | v0.5.5（2026-12-20）；首发 2026-09-07，维护活跃（pushed 2026-12-19） |
| 许可 | MIT |
| MSRV / edition | 1.85 / 2024 |
| 依赖 | flate2（rust_backend）、image 0.25（仅 jpeg/png）、quick-xml、thiserror 2、unicode-normalization、zip 2.2；build-dep winresource（Windows）。0.5.2 起无 C 依赖 |
| API | Memory API（EPUB 字节 → MOBI/AZW3 字节）、File API（路径→路径，临时文件序列化成功后才替换目标）；`convert_with_warnings` 变体；无全局可变状态，可并发 |
| CLI | `epub3-kindle <input.epub> [-o out.azw3|out.mobi] [-c0|-c1]`；`-dont_append_source`/`-donotaddsource` 为兼容 no-op；`-c2`（HUFF/CDIC）明确不支持 |
| 验证纪律 | IDPF EPUB3 语料逐条审计（EPC-001~018，含 E2E 追溯）、与 kindlegen 同输入对照、真机 Kindle 照片对比（`docs/EPUB3_COMPATIBILITY_AUDIT.md`、`docs/CONVERSION_AUDIT.md`） |
| 性能宣称 | 17.9 MB EPUB：2.75 s（kindlegen 90.17 s，约 32.7x）；输出体积小约 43%（README 单方数据，未本机复测） |
| 社区 | 9 stars，基本单一维护者（cbz-tools） |

### 2.2 输出结构与本项目 `inspect()` 的兼容性

本项目 `kindle.rs` `inspect()` 的判定条件（已核实代码）：

- **Dual**：存在独占一条记录的 `BOUNDARY`；首头 version < 8；EXTH 121 = BOUNDARY 记录号 + 1 且指向 version 8 的 KF8 头；两头 text_records 范围合法。
- **Kf8（AZW3）**：无 BOUNDARY、无 EXTH 121（或 121 = 0xFFFFFFFF 哨兵），首头 version 8。
- **Mobi7**：无 BOUNDARY、无 EXTH 121，首头 version 1–7。

Epub3-Kindle 源码核对（已核实）：

- Dual MOBI 写独立 `BOUNDARY` 记录、FLIS/FCIS、KF7 段用 stub HTML，EXTH 121 = KF8 record 0 = BOUNDARY + 1（`src/mobi/layout.rs` 287–341 行附近）——**与 `inspect()` 的 Dual 条件逐条对应**；
- KF8-only 路径未见写 EXTH 121（121 仅出现在 Dual 的 legacy 段）——AZW3 应被判为 Kf8。

**结论（推断，待实测确认）**：Dual 与 AZW3 输出大概率直接通过现有 `inspect()`，无需改复查逻辑。

### 2.3 工程契合度（已核实双方 Cargo.toml / 源码）

| 维度 | 结论 |
| --- | --- |
| MSRV | 1.85 ≤ 工作区 1.88 ✓ |
| 许可 | MIT 与 Apache-2.0 兼容 ✓；引入需在 `THIRD_PARTY_NOTICES.md` 补声明 |
| 依赖重叠 | thiserror 2 同款；zip 2.2 与项目 2.4.2 semver 兼容可统一；其余为新增纯 Rust 依赖，无 C 绑定 ✓ |
| 集成形态 | 库 API 进程内调用，`calibre.rs` 的「临时文件 + 不覆盖 + inspect 复查 + 格式一致才发布」流程可原样保留 |
| 跨平台 | 原生 macOS/Windows/Linux；消除「用户须装 Calibre」这一最大外部依赖，同时解决 M4 Windows 发布的转换器问题 |
| 批处理 | 无共享状态、可并发，契合 `batch.rs`/rayon |
| 预编译矩阵 | Win x64 / Linux x64 / macOS **仅 ARM**（走库集成则不受此限；Intel Mac 需源码构建） |

### 2.4 功能缺口与风险

| # | 项 | 级别 | 说明 |
| --- | --- | --- | --- |
| 1 | **纯 MOBI7 产不出** | 功能缺口 | `--format mobi7`（book-legacy.mobi）无对应输出。选项：保留 Calibre 作 mobi7 回退，或砍掉该选项（目标设备为 Kindle Touch 之前的古董机，去留需决策） |
| 2 | **Dual 语义降级** | 行为差异 | Calibre `both` 产完整 KF7+KF8 双渲染；Epub3-Kindle 的 KF7 段仅为识别 stub，**不支持 Kindle Touch（第 4 代）之前设备**。现代 Kindle 无影响，但与 EasyPub/kindlegen 的「真双格式」非逐字节等价，须写入黑盒差分对照文档 |
| 3 | **EPUB2 输入不承诺完整兼容** | 待验证 | 项目默认导出 EPUB2（`epub.rs` `epub2_default`）；对方仅承诺「OPF version 2.0 不作为单独拒绝理由」（审计 EPC-017），NCX 解析存在（`src/epub/navigation.rs` `parse_ncx`）。两条路：实测项目 EPUB2 产物；或 Kindle 管线改喂 EPUB3（项目已支持 `epub3_default`，带 nav + cover-image，更贴合其输入假设） |
| 4 | 0.x API 不稳定 | 工程风险 | 0.5.0 有破坏性变更（移除旧顶层函数）；引入应钉住版本（`=0.5.x`），升级需回归 |
| 5 | 成熟度 / bus factor | 工程风险 | 项目仅 3 个月历史、9 stars、单一维护者；验证重心为**日文竖排**，中文横排小说在支持范围内但非重点，必须按本项目方法论跑差分验收（分章/目录/封面/字体嵌入/标点等），不能只信 README |
| 6 | AZW3 无书库封面缩略图 | 已知限制 | MOBI 有、AZW3 无（README 明示）；与 Calibre AZW3 侧载行为大体相当，非回归 |
| 7 | kindlegen 高级选项 | 无回归 | strip/sync/periodical/ASIN 本项目本就延后、Calibre 亦未复刻，对方同样不支持 |

---

## 3. 外部开源替代清单逐条核对

背景：另一工具给出的「两平台可用开源替代」排序（Calibre > epub3-kindle > InkFerry > Kindling，附 KindleUnpack / pandoc / epubcheck / Kindle Previewer）。逐条核对如下，**核对依据为对方仓库原文，非转述**。

### 3.1 Calibre ebook-convert（原清单第 1）

基本事实正确（三平台官方包、CLI+GUI、成熟），但对本项目有三点补充：

1. **GPLv3 + Python，只能外部进程调用，不能嵌入为库**——这正是现有 `calibre.rs` 的形态。它是「现状」，不是「替代方案」；
2. `--output-profile kindle_pw3` 主要影响图片缩放/压缩，对纯文本小说几乎无感；EPUB→Kindle 真正关键的是 `--mobi-file-type`（项目已在用）；
3. 「格式还原度最高、多数电子书工具的底层引擎」表述过头：Calibre 会大幅重写 HTML/CSS；Epub3-Kindle 的设计目标恰是 kindlegen 级保真并逐条审计。

项目已用 Calibre 9.21.0 实测三格式 + 回转 EPUB（`docs/history/engineering-plan.md` §4.3，2026-12-27），成熟度无需再证。**定位：保留为可选回退（mobi7）与差分对照基线。**

### 3.2 epub3-kindle（原清单第 2）

与本文 §2 源码级核实一致（32x、竖排/ruby/字体/PalmDOC、改名顶替、不支持老设备、无 -c2）。原清单漏掉对本项目最重要的几点：

- **有 Rust 库 API（Memory/File）可直接嵌入**（原清单只提预编译 CLI）；
- MOBI 是「KF7 识别 stub + KF8」，非完整双渲染；**产不出纯 MOBI7**；
- EPUB2 输入只是「不单独拒绝」，不承诺完整兼容；
- 0.x API 有过破坏性变更；预编译 macOS 仅 ARM。

**定位：首选替代，库集成。**

### 3.3 InkFerry（原清单第 3）

已核实仓库 `lllll081926i/inkferry`（Go，MIT，约 18 MB 单文件，Win x64/ARM64、Linux x64、macOS ARM 的 GUI+CLI）。原清单「MOBI/AZW3 输出实际还是调用 Calibre 的组件」**属实**——其 README 格式表明示：内置引擎只管 EPUB/PDF/DOCX/TXT，MOBI/AZW3 需可选「安装 Calibre」桥接组件（装于 `%APPDATA%\InkFerry` 等配置目录）。

**对本项目无增量价值**：只是套了 GUI 的 Calibre；本项目有自己的 GPUI 界面，需要的是引擎不是另一个 GUI。且仅 1 star、macOS 包未签名未公证。**定位：不适合。**

### 3.4 Kindling（原清单第 4）

原清单「偏库/研究性质」**低估/偏旧**。已核实仓库 `open-greek/kindling`（Rust，MIT，70 stars，crates.io 有 `kindling-mobi`）：单文件静态二进制，Mac Intel+ARM / Linux x86_64 / Win x86_64，主打**词典**（orth index、headword+屈折查询、宣称词典场景比 kindlegen 快约 7000x）、漫画、StarDict 导出，另有 EPUB/OPF→MOBI 成书路径。

强项在词典而非小说排版；成书路径的 EPUB3 语义覆盖未见 epub3-kindle 式逐条审计（待验证）。**定位：观察名单；词典/漫画场景才值得考虑。**

### 3.5 补充项核对

| 项 | 核对 |
| --- | --- |
| KindleUnpack | 正确：反向（MOBI/AZW3→EPUB）解包，可作校验补充；本项目已有 `kindle::inspect()` 容器复查，非必需 |
| pandoc | **输出不了 MOBI/AZW3**，对 Kindle 管线无关；项目已自研 EPUB 写出，亦不需要 pandoc 产 EPUB |
| epubcheck | 与本项目待办「EPUBCheck 零 error」验收项对应（`docs/history/engineering-plan.md` §2.3，需 Java），值得留用 |
| Kindle Previewer 内置 kindlegen | 「可以合法使用」表述过宽，见下 |

**Kindle Previewer 的准确边界**：

- 随 KP 用于预览/转换自己的书没问题；**抽取 kindlegen 二进制再分发违反 EULA**（本项目本就坚持不随仓库分发 kindlegen，见 `THIRD_PARTY_NOTICES.md`）；
- 那份 kindlegen 不是受支持的无头 CLI；Apple Silicon 上为 x86 走 Rosetta 2，大文件慢且有 OOM 风险（Kindling README 记录词典场景 12 小时+极端案例）；
- 新版 KP 是否仍带可独立调用的 kindlegen：**待确认**；
- **对本项目不构成可用的程序化桥接方案。**

---

## 4. 本项目语境下的排序与集成建议

原清单面向「一般用户找 kindlegen 替代」；对 Novel-Genius 这个 Rust 工程，排序应为：

| 排序 | 方案 | 角色 |
| --- | --- | --- |
| 1 | **epub3-kindle（库集成，钉住 =0.5.x）** | 默认转换引擎，替换 Calibre 桥接的 Dual/AZW3 路径 |
| 2 | **Calibre ebook-convert（现有桥接保留）** | 可选回退：mobi7 纯旧格式；差分对照基线；用户显式 `--converter` 指定 |
| 3 | Kindling | 观察名单（词典/漫画场景） |
| 4 | InkFerry / KP 内置 kindlegen | 不适合本项目 |
| 辅 | epubcheck / KindleUnpack | EPUB 校验待办 / 可选反向 cross-check |

**推荐理由**：MIT 可嵌入、纯 Rust 无 C 依赖、MSRV 兼容、进程内转换（性能宣称比 kindlegen 快一个量级以上，Calibre 为 Python 进程更慢）、消除用户安装 Calibre 的负担、原生覆盖 Windows 发布（M4）、容器复查层可复用。

**建议落地路径**（未实施，供决策）：

1. **零代码冒烟验证**（见 §5）：先用官方 CLI/release 二进制实测，不动仓库代码；
2. 验证通过后，把 `kindle/calibre.rs` 抽象为转换器接口：epub3-kindle 为默认实现，Calibre 保留为 mobi7 回退（或按决策移除 mobi7 选项）；`inspect()` 复查、临时文件、不覆盖、格式一致才发布的流程不变；
3. 文档同步：`docs/history/engineering-plan.md` 能力对照表中「以 Calibre 替代」表述更新；「KF7 stub、老设备不支持」写入差分对照边界；`THIRD_PARTY_NOTICES.md` 补 MIT 声明；
4. 若 EPUB2 实测不过：Kindle 管线改喂 EPUB3（`epub3_default`），EPUB2 导出保持不变（对齐 EasyPub 的验收不受影响）。

---

## 5. 冒烟验证清单（下一步，零代码改动）

| # | 验证项 | 方法 | 通过标准 |
| --- | --- | --- | --- |
| 1 | EPUB2 接受度 | 项目现有 EPUB2 产物（默认导出）→ epub3-kindle CLI 转 dual + azw3 | 转换成功；警告逐条记录 |
| 2 | EPUB3 接受度 | `epub3_default` 产物同上 | 同上 |
| 3 | 容器结构 | 输出过本项目 `inspect()`（可用现有测试/探针，不改仓库代码） | Dual 判 Dual、AZW3 判 Kf8 |
| 4 | 真机/预览器 | Kindle Previewer（Win/mac）或真机：目录、封面、字体嵌入、分章、标点、首行缩进 | 与 Calibre 产物差分对照，差异逐条记录 |
| 5 | 中文横排回归 | 自造脏文本样本（沿用 M1/M3 样本库纪律，不用受版权正文） | 无丢字/误删；样式语义保留 |
| 6 | 性能 | 大样本（对标 423.5 万字性能目标）计时 | 记录实测值，不引用 README 宣称 |
| 7 | mobi7 决策 | 确认是否仍需纯旧格式输出 | 决策记录：保留 Calibre 回退 / 移除选项 |

---

## 6. 证据与参考附录

### 6.1 对方仓库（核实日期 2026-12-28）

| 仓库 | 核实内容 |
| --- | --- |
| <https://github.com/cbz-tools/Epub3-Kindle> | README、CHANGELOG（至 0.5.5）、Cargo.toml（MIT/1.85/依赖）、`src/mobi/layout.rs`（BOUNDARY/EXTH 121）、`src/epub/navigation.rs`（parse_ncx）、`docs/EPUB3_COMPATIBILITY_AUDIT.md`（EPC-017 等）、GitHub API 元数据（9 stars、pushed 2026-12-19） |
| <https://github.com/lllll081926i/inkferry> | README 格式表与「安装 Calibre」桥接说明、已知边界（HUFF 不支持、macOS 未签名） |
| <https://github.com/open-greek/kindling> | README（词典/漫画/成书、静态二进制、平台矩阵、kindlegen 现状描述）、GitHub API 元数据（70 stars、MIT） |

### 6.2 本项目引用

- `crates/core/src/kindle.rs`（inspect 判定逻辑）、`crates/core/src/kindle/calibre.rs`（桥接流程）
- `crates/core/src/publication.rs`（导出管线与文件名）、`crates/core/src/bin/ng-book.rs`（--format/--converter）
- `crates/core/src/epub.rs`（epub2_default / epub3_default）
- `Cargo.toml`（workspace：Apache-2.0、rust-version 1.88、zip 2.4.2、thiserror 2）
- `docs/DESIGN.md` §4.2、`docs/history/engineering-plan.md`（开篇边界、§2.2、§2.3、§4.3、§6.3）、`docs/reference/txtformat-easypub.md`（§12、§14.2、§16、§17）
- `THIRD_PARTY_NOTICES.md` §4（Calibre/kindlegen 分发边界）

### 6.3 待验证汇总（本文所有未闭环项）

1. epub3-kindle 对项目 EPUB2/EPUB3 产物的实际接受度与警告（§2.4-3、§5-1/2）；
2. 其 Dual/AZW3 输出过 `inspect()` 的实测确认（§2.2 为推断）；
3. 中文横排真机还原度差分（§5-4/5）；
4. 性能实测（§5-6，README 32x 为对方单方数据）；
5. 新版 Kindle Previewer 是否仍含可独立调用的 kindlegen（§3.5）；
6. Kindling 成书路径的 EPUB3 语义覆盖（§3.4）。
