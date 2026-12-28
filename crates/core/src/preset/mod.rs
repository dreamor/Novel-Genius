//! 内置预设库（doc 05 §2.5、doc 03 §3）。
//!
//! - [`builtin`]：按 txtFormat 帮助文档编号 2–32 整理的 31 条 LF 预设。
//!   其中 #23–27 需先用 [`BuiltInPreset::instantiate`] 指定字面串。
//! - [`catalog`]：过滤后的下拉候选名，非完整配对。#1「广告及其它问题」等
//!   仅列为候选，不能据此推断正则和替换已实现。
//!
//! 法律边界：仅嵌入事实性规则数据（正则模式/替换），不搬运反编译代码。

pub mod builtin;
pub mod catalog;
pub mod format;

pub use format::{FormatCounts, FormatOptions, FormatPreview, Punctuation};

pub use builtin::{builtin_presets, BuiltInPreset, Category, Kind, PresetError};
pub use catalog::{catalog_entries, CatalogEntry, PairStatus};
