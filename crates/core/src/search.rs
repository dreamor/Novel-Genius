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

/// 查找/替换作用范围（P0-01）：全书正文 / 单章正文 / 章内选区。
/// 标题始终不参与查找替换；如需改标题请使用章节改名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchScope {
    All,
    Chapter(usize),
    Selection { chapter: usize, range: Range<usize> },
}

impl SearchScope {
    fn contains(&self, chapter: usize, range: &Range<usize>) -> bool {
        match self {
            Self::All => true,
            Self::Chapter(i) => *i == chapter,
            Self::Selection {
                chapter: i,
                range: r,
            } => *i == chapter && range.start >= r.start && range.end <= r.end,
        }
    }

    fn chapters(&self, book: &OwnedBook) -> Vec<usize> {
        match self {
            Self::All => (0..book.chapters.len()).collect(),
            Self::Chapter(i) | Self::Selection { chapter: i, .. } => {
                if *i < book.chapters.len() {
                    vec![*i]
                } else {
                    Vec::new()
                }
            }
        }
    }
}

/// 按章顺序返回指定范围内的全部命中。空查询由调用方拒绝；编译失败原样返回引擎错误。
pub fn find_scoped(
    book: &OwnedBook,
    rule: &CompiledRule,
    scope: &SearchScope,
) -> Result<Vec<SearchMatch>> {
    let mut out = Vec::new();
    for chapter in scope.chapters(book) {
        let c = &book.chapters[chapter];
        // NG-040：查找跳过受保护结构（图片路径/URL/HTML）内的命中，与审核同一
        // 口径——用户不能定位/替换会破坏图片引用/链接/标签的位置。alt 仍可改。
        let protected = crate::epub::protected_path_ranges(&c.body);
        for r in rule.find_ranges(&c.body)? {
            let range = r.start..r.end;
            if !scope.contains(chapter, &range) {
                continue;
            }
            if crate::epub::overlaps_protected(&protected, &range) {
                continue;
            }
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

/// 按章顺序返回全部命中（全书范围）。
pub fn find(book: &OwnedBook, rule: &CompiledRule) -> Result<Vec<SearchMatch>> {
    find_scoped(book, rule, &SearchScope::All)
}

/// 每章替换统计：供预览展示「影响哪些章、各替换多少处」（P0-01）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterReplace {
    pub chapter: usize,
    pub title: String,
    pub count: usize,
}

/// 在指定范围内全部替换，返回新书与逐章统计。捕获组/模板语义与单处替换一致。
/// 非末章末尾的结构性换行不会被替换删除（P1-02）：统一补齐边界。
pub fn replace_scoped(
    book: &OwnedBook,
    rule: &CompiledRule,
    scope: &SearchScope,
) -> Result<(OwnedBook, Vec<ChapterReplace>)> {
    let mut next = book.clone();
    let mut stats = Vec::new();
    for chapter in scope.chapters(book) {
        let body = next.chapters[chapter].body.clone();
        // NG-040：替换跳过受保护结构内的命中（与查找同一口径）。
        let protected = crate::epub::protected_path_ranges(&body);
        let edits: Vec<_> = rule
            .collect_edits(&body)?
            .into_iter()
            .filter(|e| scope.contains(chapter, &(e.start..e.end)))
            .filter(|e| !crate::epub::overlaps_protected(&protected, &(e.start..e.end)))
            .collect();
        if edits.is_empty() {
            continue;
        }
        let count = edits.len();
        let mut out = String::with_capacity(body.len());
        let mut pos = 0;
        for e in &edits {
            out.push_str(&body[pos..e.start]);
            out.push_str(&e.new);
            pos = e.end;
        }
        out.push_str(&body[pos..]);
        next.chapters[chapter].body = out;
        stats.push(ChapterReplace {
            chapter,
            title: next.chapters[chapter].title.clone(),
            count,
        });
    }
    next.protect_boundaries();
    Ok((next, stats))
}

/// 只替换指定的一处命中，捕获组/模板语义与全部替换完全一致。
/// 命中已过期（该区间不再是匹配）时报错且不修改书籍，由调用方重新查找。
pub fn replace_match(
    book: &OwnedBook,
    rule: &CompiledRule,
    chapter: usize,
    range: Range<usize>,
) -> Result<OwnedBook> {
    replace_match_located(book, rule, chapter, range).map(|(b, _)| b)
}

/// NG-085：单处替换并返回**实际插入文本**的字节区间（模板展开后的真实长度，
/// 而非替换模板字符串长度），供界面按真实结束坐标继续查找下一处。
pub fn replace_match_located(
    book: &OwnedBook,
    rule: &CompiledRule,
    chapter: usize,
    range: Range<usize>,
) -> Result<(OwnedBook, Range<usize>)> {
    let c = book
        .chapters
        .get(chapter)
        .ok_or_else(|| Error::Book("章节索引越界".into()))?;
    let edits = rule.collect_edits(&c.body)?;
    let edit = edits
        .iter()
        .find(|e| e.start == range.start && e.end == range.end)
        .ok_or_else(|| Error::Edit("命中已过期，请重新查找".into()))?;
    // NG-040：单处替换同样不得改写受保护结构（图片路径/URL/HTML）。
    let protected = crate::epub::protected_path_ranges(&c.body);
    if crate::epub::overlaps_protected(&protected, &(edit.start..edit.end)) {
        return Err(Error::Edit(
            "命中位于受保护结构（图片路径/URL/HTML）内，已跳过".into(),
        ));
    }
    let mut next = book.clone();
    let inserted = edit.start..edit.start + edit.new.len();
    next.chapters[chapter]
        .body
        .replace_range(edit.start..edit.end, &edit.new);
    // 单处替换同样不得删除非末章的结构性换行（P1-02）。
    next.protect_boundaries();
    Ok((next, inserted))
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

    /// P0-01 回归：仅当前章查找/替换不得波及其他章。
    #[test]
    fn scoped_find_and_replace_respect_current_chapter() {
        let b = book();
        let find_rule = Rule::highlight("查找", "张三丰").compile().unwrap();
        let scope = SearchScope::Chapter(1);
        let ms = find_scoped(&b, &find_rule, &scope).unwrap();
        assert_eq!(ms.len(), 2);
        assert!(ms.iter().all(|m| m.chapter == 1));
        let rule = Rule::replace("替换", "张三丰", "张真人").compile().unwrap();
        let (next, stats) = replace_scoped(&b, &rule, &scope).unwrap();
        assert_eq!(next.chapters[0].body, b.chapters[0].body);
        assert!(!next.chapters[1].body.contains("张三丰"));
        assert_eq!(stats.len(), 1);
        assert_eq!(stats[0].chapter, 1);
        assert_eq!(stats[0].count, 2);
        // 全书范围与逐章统计。
        let (next, stats) = replace_scoped(&b, &rule, &SearchScope::All).unwrap();
        assert!(!next.to_text().contains("张三丰"));
        assert_eq!(stats.iter().map(|s| s.count).sum::<usize>(), 3);
    }

    #[test]
    fn selection_scope_limits_matches_to_range() {
        let b = book();
        let find_rule = Rule::highlight("查找", "张三丰").compile().unwrap();
        let all = find(&b, &find_rule).unwrap();
        let sel = SearchScope::Selection {
            chapter: 1,
            range: all[1].range.start..all[1].range.end,
        };
        let ms = find_scoped(&b, &find_rule, &sel).unwrap();
        assert_eq!(ms.len(), 1);
        let rule = Rule::replace("替换", "张三丰", "张真人").compile().unwrap();
        let (next, stats) = replace_scoped(&b, &rule, &sel).unwrap();
        assert_eq!(stats[0].count, 1);
        assert!(next.chapters[1].body.contains("张三丰说"));
    }

    /// P1-02 回归：替换删除非末章末尾换行时，结构性换行被保留。
    #[test]
    fn replace_keeps_structural_trailing_newline() {
        let b = OwnedBook::from_text("第1章\n甲乙\n第2章\n丙\n", "书", None, None).unwrap();
        let del = Rule::delete("删除", r"\n").compile().unwrap();
        let (next, _) = replace_scoped(&b, &del, &SearchScope::Chapter(0)).unwrap();
        assert!(next.chapters[0].body.ends_with('\n'));
        assert!(!next.to_text().contains("甲乙第2章"));
        let ms = find(&b, &Rule::highlight("查找", r"\n").compile().unwrap()).unwrap();
        let last_nl = ms.iter().find(|m| m.chapter == 0).unwrap();
        let next = replace_match(&b, &del, 0, last_nl.range.clone()).unwrap();
        assert!(next.chapters[0].body.ends_with('\n'));
    }
}
