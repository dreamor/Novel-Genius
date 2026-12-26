//! 字面删除阶段：Aho-Corasick 一次扫描，取最左、同起点最长的非重叠命中。
//! 正则阶段看到的是删除后的文本，包括删除拼接出来的新匹配。

use aho_corasick::{AhoCorasick, MatchKind};

use crate::diff::Edit;

/// 字面删除器（构建一次，可重复用于多文件批处理）。
#[derive(Debug, Clone)]
pub struct LiteralRemover {
    ac: AhoCorasick,
    // 忽略空串后仍能定位到调用方提供的词条。
    indices: Vec<usize>,
}

impl LiteralRemover {
    /// 由字面串列表构建（空串自动忽略）。
    pub fn new(patterns: &[String]) -> Self {
        let indices: Vec<_> = (0..patterns.len())
            .filter(|&i| !patterns[i].is_empty())
            .collect();
        let ac = AhoCorasick::builder()
            .match_kind(MatchKind::LeftmostLongest)
            .build(indices.iter().map(|&i| &patterns[i]))
            .expect("Aho-Corasick 构建失败");
        LiteralRemover { ac, indices }
    }

    pub fn len(&self) -> usize {
        self.indices.len()
    }
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// 原词条下标及相对原文的删除编辑。
    pub(super) fn deletions<'a>(
        &'a self,
        text: &'a str,
    ) -> impl Iterator<Item = (usize, Edit)> + 'a {
        self.ac.find_iter(text).map(|m| {
            let index = self.indices[m.pattern().as_usize()];
            (index, Edit::new(m.start(), m.end(), ""))
        })
    }

    /// 删除全文中所有字面命中，返回新文本。
    pub fn remove_all(&self, text: &str) -> String {
        if self.is_empty() {
            return text.to_owned();
        }
        self.ac.replace_all(text, &vec![""; self.len()])
    }

    /// 按删除策略统计非重叠命中。
    pub fn count(&self, text: &str) -> usize {
        self.ac.find_iter(text).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_literals() {
        let pats = vec!["uu看书.uukanshu".to_string(), "720p、1080p、4k".to_string()];
        let r = LiteralRemover::new(&pats);
        let src = "正文 uu看书.uukanshu 中段 720p、1080p、4k 结尾";
        assert_eq!(r.remove_all(src), "正文  中段  结尾");
        assert_eq!(r.count(src), 2);
    }

    #[test]
    fn leftmost_longest() {
        let pats = vec!["广告".to_string(), "".to_string(), "广告后缀".to_string()];
        let r = LiteralRemover::new(&pats);
        assert_eq!(r.remove_all("x广告后缀y"), "xy");
        assert_eq!(
            r.deletions("x广告后缀y").collect::<Vec<_>>(),
            [(2, Edit::new(1, 13, ""))]
        );
    }

    #[test]
    fn empty_patterns_noop() {
        let r = LiteralRemover::new(&[]);
        assert!(r.is_empty());
        assert_eq!(r.remove_all("不变"), "不变");
    }
}
