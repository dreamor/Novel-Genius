//! 内置预设库（doc 05 §2.5、doc 03 §3）。
//!
//! - [`builtin`]：按 txtFormat 帮助文档编号 2–32 整理的 31 条 LF 预设，
//!   以及核实补全的 ng 预设 33–51（[`ng_presets`]，18 固定 + 1 模板）。
//!   其中 #23–27、#51 需先用 [`BuiltInPreset::instantiate`] 指定字面串。
//!   [`all_presets`] 为两者之并，是默认规则库的来源。
//! - [`catalog`]：过滤后的下拉候选名，非完整配对；每条附核实结论
//!   （covered/implemented/deferred）。#1「广告及其它问题」等复合规则
//!   仅列为候选，不能据此推断正则和替换已实现。
//!
//! 法律边界：仅嵌入事实性规则数据（正则模式/替换），不搬运反编译代码。

pub mod builtin;
pub mod catalog;
pub mod format;

pub use format::{FormatCounts, FormatOptions, FormatPreview, Punctuation};

pub use builtin::{
    all_presets, builtin_presets, ng_presets, BuiltInPreset, Category, Kind, PresetError,
};
pub use catalog::{catalog_entries, CatalogEntry, PairStatus, Verdict, VerdictClass};
