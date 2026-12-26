//! 行级 diff（Dry-Run 差异预览）。基于 `similar` 的 Myers 差分。
//!
//! 大文本（12MB）全量 diff 较重，UI 侧应按需/分块计算；此处提供基础能力与统计。

use similar::TextDiff;

/// 变更类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeTag {
    Equal,
    Delete,
    Insert,
}

/// 一行变更。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub tag: ChangeTag,
    pub value: String,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
}

/// diff 统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffStat {
    pub equal: usize,
    pub inserted: usize,
    pub deleted: usize,
}

/// 计算行级 diff（保留换行符在 value 中）。
pub fn diff_lines(old: &str, new: &str) -> Vec<Change> {
    let diff = TextDiff::from_lines(old, new);
    diff.iter_all_changes()
        .map(|c| {
            let tag = match c.tag() {
                similar::ChangeTag::Equal => ChangeTag::Equal,
                similar::ChangeTag::Delete => ChangeTag::Delete,
                similar::ChangeTag::Insert => ChangeTag::Insert,
            };
            Change {
                tag,
                value: c.value().to_owned(),
                old_line: c.old_index(),
                new_line: c.new_index(),
            }
        })
        .collect()
}

/// 由 diff 结果汇总统计。
pub fn stat(changes: &[Change]) -> DiffStat {
    let mut s = DiffStat::default();
    for c in changes {
        match c.tag {
            ChangeTag::Equal => s.equal += 1,
            ChangeTag::Insert => s.inserted += 1,
            ChangeTag::Delete => s.deleted += 1,
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_basic() {
        let old = "甲\n乙\n丙\n";
        let new = "甲\n乙改\n丙\n";
        let changes = diff_lines(old, new);
        let s = stat(&changes);
        assert_eq!(s.deleted, 1);
        assert_eq!(s.inserted, 1);
        assert_eq!(s.equal, 2);
    }

    #[test]
    fn diff_insert_delete() {
        let old = "a\nb\nc\n";
        let new = "a\nc\nd\n";
        let s = stat(&diff_lines(old, new));
        assert_eq!(s.deleted, 1); // b
        assert_eq!(s.inserted, 1); // d
        assert_eq!(s.equal, 2); // a, c
    }

    #[test]
    fn identical_no_change() {
        let s = stat(&diff_lines("x\ny\n", "x\ny\n"));
        assert_eq!(
            s,
            DiffStat {
                equal: 2,
                inserted: 0,
                deleted: 0
            }
        );
    }
}
