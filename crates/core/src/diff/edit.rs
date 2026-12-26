//! 字节区间编辑、事务应用、增量撤销/重做。

use crate::{Error, Result};

/// 一处编辑：把原文 `[start, end)` 字节区间替换为 `new`。
/// 区间须落在 UTF-8 字符边界。`start == end` 为插入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub new: String,
}

impl Edit {
    pub fn new(start: usize, end: usize, new: impl Into<String>) -> Self {
        Edit {
            start,
            end,
            new: new.into(),
        }
    }
    /// 原区间长度（字节）。
    pub fn old_len(&self) -> usize {
        self.end - self.start
    }
}

/// 把一组**已排序、互不重叠**的编辑作为单事务应用到文本，返回新文本。
/// 重叠/乱序/越界报错（调用方须先做冲突合并，见 [`crate::rules::pipeline`]）。
pub fn apply_edits(text: &str, edits: &[Edit]) -> Result<String> {
    apply_edit_refs(text, edits.iter())
}

/// 预览时直接借用候选中的编辑，不复制替换串。
pub(crate) fn apply_edit_refs<'a>(
    text: &str,
    edits: impl Iterator<Item = &'a Edit>,
) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut prev_end = 0usize;
    for (i, e) in edits.enumerate() {
        if e.start > e.end {
            return Err(Error::Edit(format!(
                "编辑 {i}: start {} > end {}",
                e.start, e.end
            )));
        }
        if e.end > text.len() {
            return Err(Error::Edit(format!(
                "编辑 {i}: end {} 越界 (len {})",
                e.end,
                text.len()
            )));
        }
        if !text.is_char_boundary(e.start) || !text.is_char_boundary(e.end) {
            return Err(Error::Edit(format!("编辑 {i}: 区间不在字符边界")));
        }
        if e.start < prev_end {
            return Err(Error::Edit(format!(
                "编辑 {i}: 与前一编辑重叠 (start {} < prev_end {})",
                e.start, prev_end
            )));
        }
        out.push_str(&text[prev_end..e.start]);
        out.push_str(&e.new);
        prev_end = e.end;
    }
    out.push_str(&text[prev_end..]);
    Ok(out)
}

/// 一条已解析的撤销记录：正向编辑（区间在 before 文本）+ 逆向编辑（区间在 after 文本）。
/// 只存编辑片段与其原文，不存整本快照。
#[derive(Debug, Clone)]
struct UndoRecord {
    forward: Vec<Edit>,
    inverse: Vec<Edit>,
}

impl UndoRecord {
    fn build(before: &str, edits: Vec<Edit>) -> Result<(String, UndoRecord)> {
        let after = apply_edits(before, &edits)?;
        let mut inverse = Vec::with_capacity(edits.len());
        let mut delta = 0isize;
        for e in &edits {
            let post_start = (e.start as isize + delta) as usize;
            let post_end = post_start + e.new.len();
            inverse.push(Edit::new(post_start, post_end, &before[e.start..e.end]));
            delta += e.new.len() as isize - e.old_len() as isize;
        }
        Ok((
            after,
            UndoRecord {
                forward: edits,
                inverse,
            },
        ))
    }
}

/// 阶段坐标相对上一阶段的输出；撤销时逆序回放。
type Transaction = Vec<UndoRecord>;

fn replay<'a>(current: &str, stages: impl Iterator<Item = &'a [Edit]>) -> Result<String> {
    let mut text = std::borrow::Cow::Borrowed(current);
    for edits in stages {
        text = std::borrow::Cow::Owned(apply_edits(&text, edits)?);
    }
    Ok(text.into_owned())
}

/// 增量撤销/重做栈（LIFO）。
///
/// `apply` 记录事务；`undo` 用逆向编辑还原；`redo` 用正向编辑重做。
/// 新 `apply` 清空 redo 分支。要求调用方按 LIFO 顺序传入对应的当前文本。
#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<Transaction>,
    redo: Vec<Transaction>,
}

impl UndoStack {
    pub fn new() -> Self {
        Self::default()
    }

    /// 应用事务并压栈，返回新文本。
    pub fn apply(&mut self, text: &str, edits: &[Edit]) -> Result<String> {
        self.apply_stages(text, [edits.to_vec()])
    }

    /// 每阶段的编辑都相对于该阶段输入。全部成功才提交一条事务，空阶段不入栈。
    pub fn apply_stages(
        &mut self,
        text: &str,
        stages: impl IntoIterator<Item = Vec<Edit>>,
    ) -> Result<String> {
        let mut current = std::borrow::Cow::Borrowed(text);
        let mut transaction = Vec::new();
        for edits in stages {
            if edits.is_empty() {
                continue;
            }
            let (after, record) = UndoRecord::build(&current, edits)?;
            current = std::borrow::Cow::Owned(after);
            transaction.push(record);
        }
        if !transaction.is_empty() {
            self.undo.push(transaction);
            self.redo.clear();
        }
        Ok(current.into_owned())
    }

    /// 撤销最近事务：`current` 须为该事务应用后的文本。返回还原文本。
    pub fn undo(&mut self, current: &str) -> Option<Result<String>> {
        let record = self.undo.pop()?;
        let result = replay(
            current,
            record.iter().rev().map(|stage| stage.inverse.as_slice()),
        );
        if result.is_ok() {
            self.redo.push(record);
        } else {
            self.undo.push(record); // 还原失败，保持栈不变
        }
        Some(result)
    }

    /// 重做：`current` 须为撤销后的文本。返回重做文本。
    pub fn redo(&mut self, current: &str) -> Option<Result<String>> {
        let record = self.redo.pop()?;
        let result = replay(current, record.iter().map(|stage| stage.forward.as_slice()));
        if result.is_ok() {
            self.undo.push(record);
        } else {
            self.redo.push(record);
        }
        Some(result)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_multiple() {
        let text = "abcdefgh";
        let edits = vec![Edit::new(1, 3, "X"), Edit::new(5, 6, "YY")];
        assert_eq!(apply_edits(text, &edits).unwrap(), "aXdeYYgh");
    }

    #[test]
    fn insert_and_delete() {
        let text = "甲乙丙";
        // 在「乙」前插入（字节 3），删除「丙」（字节 6..9）
        let edits = vec![Edit::new(3, 3, "丁"), Edit::new(6, 9, "")];
        assert_eq!(apply_edits(text, &edits).unwrap(), "甲丁乙");
    }

    #[test]
    fn overlap_rejected() {
        let edits = vec![Edit::new(0, 5, "x"), Edit::new(3, 8, "y")];
        assert!(matches!(
            apply_edits("abcdefgh", &edits),
            Err(Error::Edit(_))
        ));
    }

    #[test]
    fn unsorted_rejected() {
        let edits = vec![Edit::new(5, 6, "x"), Edit::new(0, 1, "y")];
        assert!(apply_edits("abcdefgh", &edits).is_err());
    }

    #[test]
    fn non_char_boundary_rejected() {
        let edits = vec![Edit::new(1, 2, "x")]; // 「甲」=3字节，1/2 非边界
        assert!(apply_edits("甲乙", &edits).is_err());
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut stack = UndoStack::new();
        let t0 = "第一章\n正文\n";
        let edits = vec![Edit::new(0, 9, "第二章")]; // 替换「第一章」(9字节)
        let t1 = stack.apply(t0, &edits).unwrap();
        assert_eq!(t1, "第二章\n正文\n");
        assert!(stack.can_undo());
        let back = stack.undo(&t1).unwrap().unwrap();
        assert_eq!(back, t0);
        assert!(stack.can_redo());
        let again = stack.redo(&back).unwrap().unwrap();
        assert_eq!(again, t1);
    }

    #[test]
    fn undo_multiple_edits_with_shift() {
        let mut stack = UndoStack::new();
        let t0 = "aaa bbb ccc";
        let edits = vec![
            Edit::new(0, 3, "X"),
            Edit::new(4, 7, "YY"),
            Edit::new(8, 11, "ZZZ"),
        ];
        let t1 = stack.apply(t0, &edits).unwrap();
        assert_eq!(t1, "X YY ZZZ");
        assert_eq!(stack.undo(&t1).unwrap().unwrap(), t0);
    }

    #[test]
    fn transaction_keeps_only_changed_spans() {
        let mut stack = UndoStack::new();
        let first = vec![Edit::new(1, 2, ""), Edit::new(2, 3, "")];
        let second = vec![Edit::new(1, 2, "中文")];
        let out = stack.apply_stages("abcde", [first, second]).unwrap();
        assert_eq!(out, "a中文e");
        assert_eq!(stack.undo_len(), 1);
        let stages = &stack.undo[0];
        assert_eq!(stages.len(), 2);
        assert_eq!(
            stages[0].inverse,
            [Edit::new(1, 1, "b"), Edit::new(1, 1, "c")]
        );
        assert_eq!(stages[1].inverse, [Edit::new(1, 7, "d")]);
        assert_eq!(stack.undo(&out).unwrap().unwrap(), "abcde");
        assert_eq!(stack.redo("abcde").unwrap().unwrap(), out);
    }

    #[test]
    fn invalid_late_stage_and_empty_transaction_preserve_redo() {
        let mut stack = UndoStack::new();
        let out = stack.apply("abc", &[Edit::new(0, 1, "A")]).unwrap();
        stack.undo(&out).unwrap().unwrap();
        let stages = [vec![Edit::new(0, 2, "")], vec![Edit::new(0, 2, "!")]];
        assert!(stack.apply_stages("abc", stages).is_err());
        assert_eq!(stack.apply_stages("abc", [vec![]]).unwrap(), "abc");
        assert!(!stack.can_undo());
        assert_eq!(stack.redo("abc").unwrap().unwrap(), out);
    }

    #[test]
    fn new_apply_clears_redo() {
        let mut stack = UndoStack::new();
        let t1 = stack.apply("abc", &[Edit::new(0, 1, "X")]).unwrap();
        stack.undo(&t1).unwrap().unwrap();
        assert!(stack.can_redo());
        stack.apply("abc", &[Edit::new(0, 1, "Y")]).unwrap();
        assert!(!stack.can_redo());
    }
}
