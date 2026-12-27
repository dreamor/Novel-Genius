//! review 模块黑盒测试。

use novel_genius_core::review::{parse_pairs, pinyin_suggestions};

fn owned(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

#[test]
fn tab_format_with_bom_and_crlf() {
    let p = parse_pairs("\u{feff}错\t正\r\n甲\t乙\r\n");
    assert_eq!(p, owned(&[("错", "正"), ("甲", "乙")]));
}

#[test]
fn equals_format() {
    assert_eq!(
        parse_pairs("错=正\n甲=乙"),
        owned(&[("错", "正"), ("甲", "乙")])
    );
}

#[test]
fn space_format_half_and_full_width() {
    assert_eq!(
        parse_pairs("错 正\n甲\u{3000}乙"),
        owned(&[("错", "正"), ("甲", "乙")])
    );
}

#[test]
fn two_line_groups() {
    assert_eq!(
        parse_pairs("错\n正\n甲\n乙\n"),
        owned(&[("错", "正"), ("甲", "乙")])
    );
}

#[test]
fn mixed_formats_in_one_file() {
    let src = "错=正\n甲\t乙\n丙 丁\n戊\n己\n";
    assert_eq!(
        parse_pairs(src),
        owned(&[("错", "正"), ("甲", "乙"), ("丙", "丁"), ("戊", "己")])
    );
}

#[test]
fn skips_bom_blank_and_comment() {
    let src = "\u{feff}\n# 注释\n\n错\t正\n  \n#另一条\n甲=乙\n";
    assert_eq!(parse_pairs(src), owned(&[("错", "正"), ("甲", "乙")]));
}

#[test]
fn rejects_empty_and_identity() {
    // 空错/空正（等号两侧）、相同错正、两行一组的相同词均跳过。
    // 制表符属空白会被 trim，故空侧用等号测试。
    let src = "=正\n错=\n灯=灯\n甲 甲\n乙\n乙\n有效=对\n";
    assert_eq!(parse_pairs(src), owned(&[("有效", "对")]));
}

#[test]
fn trimmed_tab_lines_fall_back_to_two_line_group() {
    // "错\t" 与 "\t正" 去首尾空白后成为单词，按两行一组处理。
    let p = parse_pairs("错\t\n\t正\n");
    assert_eq!(p, owned(&[("错", "正")]));
}

#[test]
fn dedup_first_wins_over_duplicate_and_conflict() {
    let src = "错=正\n错=正\n错=误\n甲\t乙\n甲\t乙\n";
    assert_eq!(parse_pairs(src), owned(&[("错", "正"), ("甲", "乙")]));
}

#[test]
fn ambiguous_and_dangling_skipped() {
    // 三个词歧义；悬挂单行；单行后接行内对不被吞并。
    let src = "甲 乙 丙\n丁\n戊=己\n庚\n";
    assert_eq!(parse_pairs(src), owned(&[("戊", "己")]));
}

#[test]
fn right_side_keeps_literal_separator_and_space() {
    let p = parse_pairs("错\t正=副\n甲\t乙 丙\n");
    assert_eq!(p, owned(&[("错", "正=副"), ("甲", "乙 丙")]));
}

#[test]
fn empty_and_comment_only_input() {
    assert!(parse_pairs("").is_empty());
    assert!(parse_pairs("\u{feff}\n\n# only comment\n").is_empty());
}

#[test]
fn pinyin_suggests_toned_syllables_in_mixed_text() {
    let text = "海*dēng，sè";
    let s = pinyin_suggestions(text);
    assert_eq!(s.len(), 2);
    assert_eq!(&text[s[0].0.clone()], "dēng");
    assert!(s[0].1.starts_with('灯'));
    assert!(s[0].1.contains("需人工确认"));
    assert_eq!(&text[s[1].0.clone()], "sè");
    assert!(s[1].1.starts_with('色'));
    assert!(s[1].1.contains("需人工确认"));
}

#[test]
fn pinyin_xing_and_umlaut() {
    let s = pinyin_suggestions("xìng");
    assert_eq!(s.len(), 1);
    assert!(s[0].1.starts_with('性'));

    let s = pinyin_suggestions("nǚ");
    assert_eq!(s.len(), 1);
    assert!(s[0].1.starts_with('女'));
}

#[test]
fn pinyin_multiple_occurrences_keep_order() {
    let text = "sè 和 dēng 再 sè";
    let s = pinyin_suggestions(text);
    assert_eq!(s.len(), 3);
    assert!(s[0].1.starts_with('色'));
    assert!(s[1].1.starts_with('灯'));
    assert!(s[2].1.starts_with('色'));
    assert!(s[0].0.start < s[1].0.start);
    assert!(s[1].0.start < s[2].0.start);
}

#[test]
fn pinyin_ignores_plain_english_neutral_and_partial() {
    assert!(pinyin_suggestions("").is_empty());
    assert!(pinyin_suggestions("你好，世界。").is_empty());
    assert!(pinyin_suggestions("hello world the quick brown fox").is_empty());
    // 轻声 ma 在表内但不触发（必须含声调）。
    assert!(pinyin_suggestions("ma ma ma").is_empty());
    // 非完整音节：与英文字母粘连则整体不命中对照表。
    assert!(pinyin_suggestions("adēng dēngs").is_empty());
    // 未收录的带声调音节也不建议。
    assert!(pinyin_suggestions("zhuāng").is_empty());
}
