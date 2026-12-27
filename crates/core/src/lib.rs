//! # novel-genius-core
//!
//! Novel-Genius 的纯 Rust 业务核心，**零 UI 依赖**，跨平台（Windows + macOS），
//! 可独立单测与 CLI 调用。是 txtFormat V2.10 与 EasyPub v1.50 的现代化整合平替内核。
//!
//! 模块路线图（见 `docs/03-架构设计与开发规划.md` §3、`docs/05-老工具兼容规格.md` §4）：
//! - [`text`]：编码探测、严格编解码和换行处理。Rope 编辑缓冲待接入。
//! - [`rules`]：PCRE2（可选 JIT）、字面删除、并行及顺序执行。
//! - [`legacy_import`]：txtFormat custreg/remove 导入。其余格式待验证。
//! - [`preset`]：按帮助文档整理的原生预设及候选名表，并非老工具全部预设。
//! - [`diff`]：字节区间编辑、事务撤销/重做、行级 diff。
//! - [`chapter`]：按标题行分章和无损书籍模型；卷章树待接入。
//! - [`epub`]：EPUB2、NCX、目录和文字封面；EPUB3 待实现。
//! - [`kindle`]：Calibre 桥接及独立的 Kindle 容器结构检查。
//! - [`publication`]：本地保守元数据建议与无 UI 成书导出（桌面与 CLI 共享）。
//! - `project` / `batch`：工程序列化、批处理调度。（M2/M3，待建）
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
pub mod text;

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
