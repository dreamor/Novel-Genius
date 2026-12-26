//! 差异与事务（doc 03 §3.1/§5）。
//!
//! - [`edit`]：字节区间编辑 [`Edit`]、非重叠事务应用 [`apply_edits`]、增量撤销/重做
//!   [`UndoStack`]（只存编辑片段，不整本快照，适配 12MB 大文本）。
//! - [`lines`]：行级 diff（Dry-Run 差异预览，基于 `similar` Myers）。
//!
//! 偏移约定：一律 UTF-8 字节偏移，且须落在字符边界。

pub mod edit;
pub mod lines;

pub use edit::{apply_edits, Edit, UndoStack};
pub use lines::{diff_lines, stat, Change, ChangeTag, DiffStat};
