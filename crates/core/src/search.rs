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
        // NG-163（五轮）：非末章的**结构性换行**（protect_boundaries 补齐的
        // 章末边界）不参与查找——替换吃掉它后核心层又补回，补回的换行恰好
        // 从插入区间末尾开始，被自动续查当作下一处命中（\n→X 连续替换
        // 无限扩写）。
        let structural_newline_end = structural_trailing_newline_end(book, chapter);
        for r in rule.find_ranges(&c.body)? {
            let range = r.start..r.end;
            if structural_newline_end == range.start {
                continue;
            }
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

/// NG-163（五轮）：非末章末尾结构性换行的起始字节（该换行由
/// `protect_boundaries` 保证存在，属于章界而非用户正文）；末章或无换行
/// 返回 usize::MAX（不排除任何命中）。
fn structural_trailing_newline_end(book: &OwnedBook, chapter: usize) -> usize {
    let is_last = chapter + 1 == book.chapters.len();
    match (!is_last, book.chapters.get(chapter)) {
        (true, Some(c)) if c.body.ends_with('\n') => c.body.len() - 1,
        _ => usize::MAX,
    }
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
        // NG-144（四轮）：替换后结构完整性校验——替换文本拼出残缺语法（如把
        // `]` 换进图片描述）会被指纹捕获并拒绝整次操作；合法替换不改变指纹
        //（图片引用按路径归一、alt 不计入）。与 replace_in_selection 同一约束。
        let violations = crate::epub::structure_fingerprint(&body)
            .diff_count(&crate::epub::structure_fingerprint(&out));
        if violations > 0 {
            return Err(Error::Edit(format!(
                "替换会破坏 {violations} 处图片引用/链接结构，已拒绝；请调整替换内容后重试"
            )));
        }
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

/// NG-109：选区内替换的结果——选区区域替换后的文本与应用处数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionReplacement {
    pub text: String,
    pub count: usize,
}

/// NG-109/D02：基于**整章全文**做结构保护判断的选区内替换，供桌面编辑器
/// 草稿层使用（不 clone 整书、不触碰章节边界；撤销语义由调用方保持）。
///
/// 仅应用「完全落在选区内」（与 [`SearchScope::Selection`] 同一包含判定）
/// 且不与受保护结构（[`crate::epub::protected_path_ranges`]：图片引用路径/
/// URL/HTML 标签）重叠的编辑。保护区间按全文坐标计算——只扫描选区子串
/// 无法判断 `a.png` 是否处于 `![](path)` 结构内，必须以全文为基准再裁剪。
/// 选区端点非字符边界返回 [`Error::Edit`]。count=0 时 text 为选区原文。
pub fn replace_in_selection(
    body: &str,
    rule: &CompiledRule,
    selection: Range<usize>,
) -> Result<SelectionReplacement> {
    if selection.start > selection.end
        || selection.end > body.len()
        || !body.is_char_boundary(selection.start)
        || !body.is_char_boundary(selection.end)
    {
        return Err(Error::Edit("选区端点不是有效的字符边界".into()));
    }
    let protected = crate::epub::protected_path_ranges(body);
    let edits: Vec<_> = rule
        .collect_edits(body)?
        .into_iter()
        .filter(|e| e.start >= selection.start && e.end <= selection.end)
        .filter(|e| !crate::epub::overlaps_protected(&protected, &(e.start..e.end)))
        .collect();
    if edits.is_empty() {
        return Ok(SelectionReplacement {
            text: body[selection.clone()].to_owned(),
            count: 0,
        });
    }
    let count = edits.len();
    let mut text = String::with_capacity(selection.end - selection.start);
    let mut pos = selection.start;
    for e in &edits {
        text.push_str(&body[pos..e.start]);
        text.push_str(&e.new);
        pos = e.end;
    }
    text.push_str(&body[pos..selection.end]);
    // NG-132（三轮）：替换后结构完整性校验——替换文本拼出残缺语法（如把 `]`
    // 换进图片描述）会被指纹捕获并拒绝应用。合法的描述转换不改变指纹（图片
    // 引用按路径归一、alt 不计入指纹）；新增受保护结构同样计入差异（保守拒绝，
    // 与成书门禁同一口径）。
    let new_body = format!(
        "{}{}{}",
        &body[..selection.start],
        text,
        &body[selection.end..]
    );
    let violations = crate::epub::structure_fingerprint(body)
        .diff_count(&crate::epub::structure_fingerprint(&new_body));
    if violations > 0 {
        return Err(Error::Edit(format!(
            "替换会破坏 {violations} 处图片引用/链接结构，已拒绝；请调整替换内容后重试"
        )));
    }
    Ok(SelectionReplacement { text, count })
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
    // NG-163（五轮）：非末章末尾的结构性换行不得替换——吃掉后核心层补回，
    // 补回区间恰好衔接插入末尾，自动续查将其当作下一处命中（\n→X 无限扩写）。
    if structural_trailing_newline_end(book, chapter) == edit.start {
        return Err(Error::Edit(
            "命中位于章节结构性换行（非用户正文），已跳过".into(),
        ));
    }
    let mut next = book.clone();
    let inserted = edit.start..edit.start + edit.new.len();
    let before_body = next.chapters[chapter].body.clone();
    next.chapters[chapter]
        .body
        .replace_range(edit.start..edit.end, &edit.new);
    // NG-143（四轮）：单处替换后结构完整性校验——替换文本拼出残缺语法（如
    // `![[甲]](x.svg)`）会被指纹捕获并拒绝提交；合法替换不改变指纹。与
    // replace_in_selection / replace_scoped 同一约束。
    let violations = crate::epub::structure_fingerprint(&before_body).diff_count(
        &crate::epub::structure_fingerprint(&next.chapters[chapter].body),
    );
    if violations > 0 {
        return Err(Error::Edit(format!(
            "替换会破坏 {violations} 处图片引用/链接结构，已拒绝；请调整替换内容后重试"
        )));
    }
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
        // NG-163（五轮）：非末章的结构性换行不参与查找（防止补回换行衔接
        // 插入区间被续查当作下一处命中无限扩写）——章 0 只有一个换行且即
        // 结构边界，查找须无命中；单处替换同口径拒绝。
        let ms = find(&b, &Rule::highlight("查找", r"\n").compile().unwrap()).unwrap();
        assert!(
            !ms.iter().any(|m| m.chapter == 0),
            "章 0 的唯一换行是结构边界，不得作为命中"
        );
        let nl_end = b.chapters[0].body.len() - 1;
        let rejected = replace_match(&b, &del, 0, nl_end..nl_end + 1);
        assert!(rejected.is_err(), "结构性换行的单处替换须拒绝（章界稳定）");
        // 末章的换行是用户正文（无后续章），仍可正常查找替换。
        assert!(ms.iter().any(|m| m.chapter == 1));
    }

    /// NG-109/D02：选区替换按整章全文坐标做结构保护——图片引用内路径不可
    /// 改、alt 可改、选区外命中不计入、非字符边界报错。
    #[test]
    fn replace_in_selection_skips_protected_inside_selection() {
        let body = "甲 ![alt](a.png) 乙";
        let rule = Rule::replace("替换", "a", "b").compile().unwrap();
        // 全选：alt 内命中可替换，路径内命中跳过。
        let rep = replace_in_selection(body, &rule, 0..body.len()).unwrap();
        assert_eq!(rep.count, 1, "仅 alt 内的命中可替换，路径内命中须跳过");
        assert_eq!(rep.text, "甲 ![blt](a.png) 乙");
        // 选区只覆盖路径（a.png）：无法脱离全文判断结构——保护区命中全部跳过。
        let start = body.find("a.png").unwrap();
        let rep = replace_in_selection(body, &rule, start..start + 5).unwrap();
        assert_eq!(rep.count, 0, "路径选区内的命中须跳过");
        assert_eq!(rep.text, "a.png");
        // 选区只覆盖 alt：选区内命中可替换。
        let start = body.find("alt").unwrap();
        let rep = replace_in_selection(body, &rule, start..start + 3).unwrap();
        assert_eq!(rep.count, 1);
        assert_eq!(rep.text, "blt");
        // 选区外命中不计入。
        let jia = body.find("甲").unwrap();
        let rep = replace_in_selection(body, &rule, jia..jia + 3).unwrap();
        assert_eq!(rep.count, 0, "选区外命中不计入");
        assert_eq!(rep.text, "甲");
        // 端点非字符边界报错（「甲」占 3 字节，中间切断）。
        assert!(replace_in_selection(body, &rule, 0..2).is_err());
        // 区间越界/倒置报错。
        assert!(replace_in_selection(body, &rule, 0..body.len() + 1).is_err());
        let len = body.len();
        assert!(replace_in_selection(body, &rule, len..0).is_err());
    }

    /// NG-109：选区替换保留捕获组/模板语义；count=0 时返回选区原文。
    #[test]
    fn replace_in_selection_supports_captures() {
        let rule = Rule::replace("替换", r"(甲)(乙)", "$2$1")
            .compile()
            .unwrap();
        let body = "xx甲乙yy甲乙zz";
        // rep.text 只覆盖选区区间（调用方用它整体替换选区）。
        let rep = replace_in_selection(body, &rule, 2..8).unwrap();
        assert_eq!(rep.count, 1);
        assert_eq!(rep.text, "乙甲");
        // 选区含前缀原文：选区内编辑间与首尾原文保留。
        let rep = replace_in_selection(body, &rule, 0..8).unwrap();
        assert_eq!(rep.text, "xx乙甲");
        assert_eq!(rep.count, 1);
        // 第二组命中在选区外，不计入。
        let rep = replace_in_selection(body, &rule, 0..10).unwrap();
        assert_eq!(rep.text, "xx乙甲yy");
        // 无命中：选区原文返回。
        let rep = replace_in_selection(body, &rule, 0..2).unwrap();
        assert_eq!(rep.count, 0);
        assert_eq!(rep.text, "xx");
    }
}
