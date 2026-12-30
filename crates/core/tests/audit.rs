//! 快速审核（quick_audit / traditional_char_count）黑盒测试。
//! 脏文本全部自造；每类至少一个命中用例 + 干净文本全零 + 性能冒烟。

use novel_genius_core::convert::traditional_char_count;
use novel_genius_core::review::{quick_audit, AuditFinding};

/// 与 docs/reference/txtformat-easypub.md §5.3 一致的 18 个类别名。
const LABELS: [&str; 18] = [
    "防和谐间隔符",
    "半角标点符号",
    "硬回车",
    "繁体字",
    "字母串",
    "含 PS 的行",
    "【】",
    "各种括号",
    "不匹配括号",
    "重复章节名",
    "拼音",
    "干扰符",
    "中文间空格",
    "不常见特殊字符",
    "引号不匹配",
    "不规则标点",
    "HTML 标识",
    "数字串",
];

fn count(findings: &[AuditFinding], label: &str) -> usize {
    findings
        .iter()
        .find(|f| f.label == label)
        .unwrap_or_else(|| panic!("缺少类别 {label}"))
        .count
}

fn samples(findings: &[AuditFinding], label: &str) -> Vec<String> {
    findings
        .iter()
        .find(|f| f.label == label)
        .unwrap()
        .samples
        .clone()
}

#[test]
fn returns_all_18_categories_in_spec_order_even_for_empty_text() {
    let f = quick_audit("");
    assert_eq!(
        f.iter().map(|x| x.label).collect::<Vec<_>>(),
        LABELS.to_vec()
    );
    assert!(f.iter().all(|x| x.count == 0 && x.samples.is_empty()));
}

#[test]
fn clean_text_all_zero() {
    let text =
        "第一章 起风了\n　　夜里的风轻轻吹过，灯火明亮。他说：“你好。”\n　　故事就这样结束了。\n";
    let f = quick_audit(text);
    for x in &f {
        assert_eq!(
            x.count, 0,
            "干净文本类别 {} 应为 0：{:?}",
            x.label, x.samples
        );
        assert!(x.samples.is_empty());
    }
}

#[test]
fn mask_between_han_only() {
    let f = quick_audit("少*妇和甲|乙以及丙^丁\n阿·富\nA*B 和 C|D\n");
    assert_eq!(count(&f, "防和谐间隔符"), 4);
    // 样例带行号。
    assert!(samples(&f, "防和谐间隔符")[0].starts_with("L1: "));
}

#[test]
fn halfwidth_punct_needs_han_neighbor() {
    let f = quick_audit("你好,世界.再见!走了?嗯;好:的\n圆周率是3.14。\n");
    assert_eq!(count(&f, "半角标点符号"), 6);
}

#[test]
fn hard_wrap_heuristic() {
    // 短行无句末标点且下一行非空 → 命中；句末标点/空行/标题/长行豁免。
    let f = quick_audit("他走进了那间屋子\n灯光还亮着。\n");
    assert_eq!(count(&f, "硬回车"), 1);

    let long = "字".repeat(45);
    let f = quick_audit(&format!(
        "{long}\n下一行。\n短行\n\n另一段。\n第一章 出发\n正文第一句。\n"
    ));
    assert_eq!(count(&f, "硬回车"), 0);
}

#[test]
fn traditional_chars() {
    let f = quick_audit("燈光與漢字\n简体字。\n");
    assert_eq!(count(&f, "繁体字"), 3); // 燈/與/漢
}

#[test]
fn letter_runs_and_heading_exemption() {
    let f = quick_audit("这是abcd测试\nabc 短串。\nChapter 12 标题\n");
    assert_eq!(count(&f, "字母串"), 1); // 仅 abcd；Chapter 在标题行豁免
}

#[test]
fn ps_lines_case_insensitive_not_substring() {
    let f = quick_audit("PS：明天更新。\n这是p.s.说明。\nlaptops 不算。\n");
    assert_eq!(count(&f, "含 PS 的行"), 2);
}

#[test]
fn brackets_count_and_mismatch() {
    let f = quick_audit("【广告】标题【推荐】\n（甲）(乙)[丙]《丁》\n");
    assert_eq!(count(&f, "【】"), 4);
    assert_eq!(count(&f, "各种括号"), 8);
    assert_eq!(count(&f, "不匹配括号"), 0);

    // 跨行不配对：上一行未闭合 + 下一行多余闭括号。
    let f = quick_audit("（甲\n乙）\n");
    assert_eq!(count(&f, "不匹配括号"), 2);
}

#[test]
fn duplicate_titles_count_extra_occurrences() {
    let f = quick_audit("第一章 同名\n正文。\n第一章 同名\n正文。\n第一章 同名\n正文。\n");
    assert_eq!(count(&f, "重复章节名"), 2); // 3 次出现记 2
    let s = samples(&f, "重复章节名");
    assert!(s[0].starts_with("L3: "));
    assert!(s[1].starts_with("L5: "));
}

#[test]
fn pinyin_reuses_suggestions() {
    let f = quick_audit("海dēng和sè彩。\n");
    assert_eq!(count(&f, "拼音"), 2);
}

#[test]
fn jam_chars_between_han() {
    let f = quick_audit("甲▂乙和丙▃丁\nA▂B 不算。\n");
    assert_eq!(count(&f, "干扰符"), 2);
}

#[test]
fn han_spaces_half_and_full_width_heading_exempt() {
    let f = quick_audit("甲 乙和丙　丁\n第一章 起风了\n");
    assert_eq!(count(&f, "中文间空格"), 2);
}

#[test]
fn special_chars_conservative_set() {
    let f = quick_audit("他★来了♀\n");
    assert_eq!(count(&f, "不常见特殊字符"), 2);
}

#[test]
fn quote_mismatch_curly_and_straight() {
    // 未闭合弯双引号、多余闭弯引号、奇数直双引号各 1。
    let f = quick_audit("他说：“你好。\n甲”乙\n他说\"你好\n");
    assert_eq!(count(&f, "引号不匹配"), 3);
    // 纯英文行的撇号不做直单引号奇偶校验。
    let f = quick_audit("don't panic\n");
    assert_eq!(count(&f, "引号不匹配"), 0);
    // 含汉字行的奇数直单引号会计入（保守）。
    let f = quick_audit("甲'乙\n");
    assert_eq!(count(&f, "引号不匹配"), 1);
}

#[test]
fn irregular_punct_runs_exclude_ellipsis_and_dash() {
    let f = quick_audit("好的，，走吧。。\n……和——合法。\n");
    assert_eq!(count(&f, "不规则标点"), 2);
}

#[test]
fn html_tags_and_entities() {
    let f = quick_audit("正文<br>和&nbsp;残留以及&#28783;实体\na<3>b 不算。\n");
    assert_eq!(count(&f, "HTML 标识"), 3);
}

#[test]
fn digit_runs_and_heading_exemption() {
    let f = quick_audit("电话13812345678联系\n编号12345。\n第1章 123456789012 标题\n");
    assert_eq!(count(&f, "数字串"), 1);
}

#[test]
fn samples_capped_at_three_distinct_lines_and_truncated() {
    let long = format!("{}*{}", "甲".repeat(60), "乙");
    let text = format!("{long}\n").repeat(5);
    let f = quick_audit(&text);
    assert_eq!(count(&f, "防和谐间隔符"), 5);
    let s = samples(&f, "防和谐间隔符");
    assert_eq!(s.len(), 3);
    assert!(s[0].starts_with("L1: "));
    assert!(s[1].starts_with("L2: "));
    assert!(s[2].starts_with("L3: "));
    for x in &s {
        assert!(x.ends_with('…'));
        // "L1: " + 40 字符 + 省略号。
        assert!(x.chars().count() <= 4 + 40 + 1);
    }
}

#[test]
fn audit_1mb_text_smoke() {
    let para = "　　夜里的风轻轻吹过，灯火明亮。他说：“你好。”故事就这样结束了。\n";
    let text = para.repeat(16_000);
    assert!(text.len() > 1_000_000);
    let start = std::time::Instant::now();
    let f = quick_audit(&text);
    // 只断言在宽裕上限内完成（防 O(n²) 回归），不断言具体毫秒。
    assert!(
        start.elapsed() < std::time::Duration::from_secs(10),
        "1MB 审核耗时异常：{:?}",
        start.elapsed()
    );
    assert!(f.iter().all(|x| x.count == 0));
}

#[test]
fn traditional_count_100k_chars_fast() {
    let text = "燈光與漢字，風起雲湧。".repeat(10_000); // 11 万字符
    let start = std::time::Instant::now();
    let n = traditional_char_count(&text);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "10 万字繁体计数耗时异常：{:?}",
        start.elapsed()
    );
    // 每段命中 燈/與/漢/風/雲/湧 共 6 字。
    assert_eq!(n, 60_000);
}
