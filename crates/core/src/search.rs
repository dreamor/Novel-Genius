//! 查找/替换定位：与规则引擎共用同一 PCRE2 编译，按章返回命中位置。
//! 查找、规则命中与词典扫描共用这一定位结构（章节 + 正文字节区间 + 上下文），
//! 供桌面逐处跳转、高亮与单个替换。只搜索正文，不搜索章节标题。

use crate::{model::OwnedBook, rules::CompiledRule, Error, Result};
use std::ops::Range;

/// 一处查找命中：章节下标 + 该章正文内的字节区间 + 命中文本与上下文摘录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub chapter: usize,
    pub range: Range<usize>,
    pub matched: String,
    /// 命中前后各约 24 字的上下文，命中本身以【】标出；换行显示为 ↵。
    pub excerpt: String,
}

fn clip(s: &str) -> String {
    s.replace('\n', "↵").replace('\t', "⇥")
}

fn excerpt(body: &str, range: &Range<usize>) -> String {
    let before: String = body[..range.start]
        .chars()
        .rev()
        .take(24)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let matched: String = body[range.clone()].chars().take(48).collect();
    let after: String = body[range.end..].chars().take(24).collect();
    format!("{}【{}】{}", clip(&before), clip(&matched), clip(&after))
}

/// 按章顺序返回全部命中。空查询由调用方拒绝；编译失败原样返回引擎错误。
pub fn find(book: &OwnedBook, rule: &CompiledRule) -> Result<Vec<SearchMatch>> {
    let mut out = Vec::new();
    for (chapter, c) in book.chapters.iter().enumerate() {
        for r in rule.find_ranges(&c.body)? {
            let range = r.start..r.end;
            out.push(SearchMatch {
                chapter,
                matched: c.body[range.clone()].to_owned(),
                excerpt: excerpt(&c.body, &range),
                range,
            });
        }
    }
    Ok(out)
}

/// 只替换指定的一处命中，捕获组/模板语义与全部替换完全一致。
/// 命中已过期（该区间不再是匹配）时报错且不修改书籍，由调用方重新查找。
pub fn replace_match(
    book: &OwnedBook,
    rule: &CompiledRule,
    chapter: usize,
    range: Range<usize>,
) -> Result<OwnedBook> {
    let c = book
        .chapters
        .get(chapter)
        .ok_or_else(|| Error::Book("章节索引越界".into()))?;
    let edits = rule.collect_edits(&c.body)?;
    let edit = edits
        .iter()
        .find(|e| e.start == range.start && e.end == range.end)
        .ok_or_else(|| Error::Edit("命中已过期，请重新查找".into()))?;
    let mut next = book.clone();
    next.chapters[chapter]
        .body
        .replace_range(edit.start..edit.end, &edit.new);
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Rule;

    fn book() -> OwnedBook {
        OwnedBook::from_text(
            "第1章 起\n只见张三丰缓缓走来。\n第2章 承\n此事还需张三丰主持。\n张三丰说。\n",
            "书",
            None,
            None,
        )
        .unwrap()
    }

    #[test]
    fn find_locates_every_match_with_chapter_and_excerpt() {
        let rule = Rule::highlight("查找", "张三丰").compile().unwrap();
        let matches = find(&book(), &rule).unwrap();
        assert_eq!(matches.len(), 3);
        assert_eq!(matches[0].chapter, 0);
        assert_eq!(matches[1].chapter, 1);
        assert_eq!(matches[2].chapter, 1);
        assert_eq!(matches[0].matched, "张三丰");
        assert!(matches[0].excerpt.contains("【张三丰】"));
        let b = book();
        let r = &matches[0].range;
        assert_eq!(&b.chapters[0].body[r.clone()], "张三丰");
        // 标题不参与查找。
        let titled =
            OwnedBook::from_text("张三丰传\n第1章 张三丰\n正文。\n", "书", None, None).unwrap();
        let ms = find(&titled, &rule).unwrap();
        assert!(ms
            .iter()
            .all(|m| titled.chapters[m.chapter].body[m.range.clone()] == *"张三丰"));
    }

    #[test]
    fn replace_match_changes_only_the_selected_hit() {
        let b = book();
        let find_rule = Rule::highlight("查找", "张三丰").compile().unwrap();
        let matches = find(&b, &find_rule).unwrap();
        let rule = Rule::replace("替换", "张三丰", "张真人").compile().unwrap();
        let next = replace_match(&b, &rule, matches[1].chapter, matches[1].range.clone()).unwrap();
        assert_eq!(next.chapters[0].body, b.chapters[0].body);
        assert!(next.chapters[1].body.contains("此事还需张真人主持"));
        assert!(next.chapters[1].body.contains("张三丰说"));
        // 过期命中（区间已不匹配）拒绝修改。
        let stale = replace_match(&next, &rule, matches[1].chapter, matches[1].range.clone());
        assert!(stale.is_err());
    }

    #[test]
    fn replace_match_supports_captures_and_deletion() {
        let b = OwnedBook::from_text("第1章\n甲123乙456丙\n", "书", None, None).unwrap();
        let rule = Rule::replace("替换", r"(\d+)", "[$1]").compile().unwrap();
        let ms = find(&b, &Rule::highlight("查找", r"\d+").compile().unwrap()).unwrap();
        let next = replace_match(&b, &rule, 0, ms[0].range.clone()).unwrap();
        assert_eq!(next.chapters[0].body, "甲[123]乙456丙\n");
        let del = Rule::delete("删除", r"\d+").compile().unwrap();
        let ms = find(&next, &Rule::highlight("查找", r"\d+").compile().unwrap()).unwrap();
        // [123] 中的 123 仍是数字命中；删除第二处（456）。
        let next = replace_match(&next, &del, 0, ms[1].range.clone()).unwrap();
        assert_eq!(next.chapters[0].body, "甲[123]乙丙\n");
    }
}
