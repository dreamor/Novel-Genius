//! # novel-genius-core
//!
//! Novel-Genius 的纯 Rust 业务核心，**零 UI 依赖**，跨平台（Windows + macOS），
//! 可独立单测与 CLI 调用。是 txtFormat V2.10 与 EasyPub v1.50 的现代化整合平替内核。
//!
//! 模块一览（见 `docs/DESIGN.md`、`docs/reference/txtformat-easypub.md`）：
//! - [`text`]：编码探测、严格编解码和换行处理。
//! - [`rules`]：PCRE2（可选 JIT）、字面删除、并行及顺序执行。
//! - [`rulelib`]：规则库（内置预设 + 导入 custreg/remove），导入默认禁用。
//! - [`legacy_import`]：txtFormat custreg/remove/审阅词典导入、EasyPub config.xml/ereaders.xml 只读解析。
//! - [`preset`]：按帮助文档整理的原生格式预设及候选名表。
//! - [`automation`]：可序列化整理方案 [`automation::Plan`]，单本/批处理/CLI 共用。
//! - [`diff`]：字节区间编辑、事务撤销/重做、行级 diff。
//! - [`document`]：唯一权威书籍状态，版本化增量撤销，全文编辑映射到章/体。
//! - [`heading`]：统一标题解析/规范化/重编号/诊断（含拼音审阅、行内多标题检测与辅助断行）。
//! - [`chapter`]：按标题行分章、无损书籍模型、附加表达式分章。
//! - [`model`]：可编辑书籍模型（合并/拆分/排序/改名/重编号/多级目录）。
//! - [`epub`] / [`epub_style`]：EPUB2/EPUB3、NCX/nav 多级目录、文字/图片封面、样式、字体嵌入。
//! - [`font`]：按用字子集化 TTF/TTC/OTF（allsorts）。
//! - [`convert`]：简繁字级转换（OnceLock 查表）+ 保守词组消歧（curated，部分覆盖，仅简→繁）。
//! - [`review`]：错字/敏感词替换对解析、拼音建议、用户词表拼音还原（精确命中）。
//! - [`kindle`]：Calibre 桥接及独立的 Kindle 容器结构检查。
//! - [`publication`]：本地保守元数据建议与无 UI 成书导出（桌面与 CLI 共享）。
//! - [`project`] / [`batch`]：工程序列化/自动恢复、批处理调度。
//! - [`workflow`]：单本/批处理/桌面共用的整理流水线（规则→词对→拼音→方案→去重/重排/重编号）。
//!
//! ## 关键兼容约定
//! - 内部文本以 **LF** 为规范换行；txtFormat 规则在共享 CRLF 视图中执行，
//!   匹配区间映射回原文。导出时按源换行还原。
//! - 光标/选区/高亮一律 **UTF-8 字节偏移**，仅在最外层与 IME/平台交互做 UTF-16 换算。
//! - 法律边界：只复用事实性规则/格式/行为规格，全部代码 Rust 重写，不搬运反编译代码。

pub mod automation;
pub mod batch;
pub mod chapter;
pub mod convert;
pub mod diff;
pub mod document;
pub mod epub;
pub mod epub_style;
pub mod font;
pub mod heading;
pub mod kindle;
pub mod legacy_import;
pub mod model;
pub mod preset;
pub mod project;
pub mod publication;
pub mod review;
pub mod rulelib;
pub mod rules;
pub mod search;
pub mod service;
pub mod text;
pub mod verify;
pub mod workflow;

/// 核心库统一错误类型。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// 正则编译失败（含来源规则名与 PCRE2 诊断）。
    #[error("规则 `{rule}` 正则编译失败: {message}")]
    RegexCompile { rule: String, message: String },

    /// 匹配期间失败、取消或超时，不返回部分编辑。
    #[error("规则 `{rule}` 执行失败: {message}")]
    RegexRun { rule: String, message: String },

    /// 老工具配置文件解析失败。
    #[error("导入解析失败 ({format}): {message}")]
    Import { format: String, message: String },

    /// 编码解码失败。
    #[error("编码处理失败: {0}")]
    Encoding(String),

    /// 编辑事务冲突（重叠/乱序/越界/非字符边界）。
    #[error("编辑事务冲突: {0}")]
    Edit(String),

    #[error("成书失败: {0}")]
    Book(String),

    #[error("EPUB 打包失败: {0}")]
    Zip(#[from] zip::result::ZipError),

    /// I/O 错误。
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// 核心库统一 Result 别名。
pub type Result<T> = std::result::Result<T, Error>;
