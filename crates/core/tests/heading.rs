//! 仅使用自造样本；实书测试显式传入本地路径，仅读取，不输出内容。
use novel_genius_core::{
    heading::{self, Issue, IssueKind::*, NumberStyle::*},
    model::{detect_level, OwnedBook},
};

fn book(text: &str) -> OwnedBook {
    OwnedBook::from_text(text, "测试", None, None).unwrap()
}

fn indices(issues: &[Issue], kind: heading::IssueKind) -> Vec<usize> {
    issues
        .iter()
        .filter(|i| i.kind == kind)
        .map(|i| i.index)
        .collect()
}

#[test]
fn split_protect_and_levels_share_parser() {
    let input = "序章\n  第 两 万 卷\n第 两万 卷 风\n第 １ 回 雪\n第一節 （一）\n卷三 星\nPart 4\nChapter 7: Moon\n番外 春\n后记\n";
    let b = book(input);
    assert_eq!(b.chapters.len(), 9);
    for (c, expected) in b.chapters.iter().zip([1, 0, 1, 2, 0, 0, 1, 1, 1]) {
        assert!(heading::is_heading(c.heading.as_deref().unwrap()));
        assert_eq!(detect_level(&c.title), expected);
    }
    assert_eq!(b.to_text(), input);
    let info = heading::entries(&b);
    assert_eq!(info[2].volume, Some(1));
    let h = info[2].heading.as_ref().unwrap();
    assert_eq!(&input[info[2].range.clone()], h.raw);
    assert_eq!(
        (h.ordinal, h.number, h.suffix, h.name),
        ("１", Some(1), "回", "雪")
    );
}

#[test]
fn ambiguous_lines_are_review_only() {
    for line in [
        "2026 年的冬天",
        "9.99 元",
        "见第9章",
        "第1章 讲的是春天。",
        "Chapter 12th",
    ] {
        assert!(!heading::is_heading(line), "{line}");
    }
    let input = "开篇\n006 标题\n【八、标题】\n第.009.章 标题\n3章 标题\n第7 标题\nChapter 7\n第008章紧接正文\n第十百章 不确定\n第18446744073709551616章 溢出\n";
    let mut b = book(input);
    let issues = heading::analyze(&b);
    let mut low = issues.iter().filter(|i| i.kind == LowConfidence);
    for raw in input.split_inclusive('\n').skip(1) {
        assert!(heading::is_heading(raw));
        assert_eq!(&input[low.next().unwrap().range.clone()], raw);
    }
    assert!(low.next().is_none());
    heading::normalize(&mut b, Chinese).unwrap();
    assert_eq!(b.to_text(), input);
}

#[test]
fn normalize_only_changes_explicit_physical_titles() {
    let input = "自动序\r\n\t第 032 章  ：  远 方（上）  \r\n  正文\t \r\n第０３２章\n第零三二章\n第３２回 （下）\n第 ３２ 節 （大结局）";
    let mut b = book(input);
    let before = b.clone();
    heading::normalize(&mut b, Chinese).unwrap();
    assert_eq!(b.to_text(),"自动序\r\n第三十二章 远 方（上）\r\n  正文\t \r\n第三十二章\n第三十二章\n第三十二回 （下）\n第三十二節 （大结局）");
    for (c, old) in b.chapters.iter().zip(&before.chapters) {
        assert_eq!(c.body, old.body);
        if let Some(raw) = &c.heading {
            assert_eq!(c.title, raw.trim());
        }
    }
    let once = b.clone();
    heading::normalize(&mut b, Chinese).unwrap();
    assert_eq!(b, once);
    heading::normalize(&mut b, FullWidth).unwrap();
    assert_eq!(b.chapters[1].title, "第３２章 远 方（上）");
    heading::normalize(&mut b, Arabic).unwrap();
    assert_eq!(b.chapters[4].title, "第32回 （下）");
    let mut b = book(" 第 004 章 ：雨停了。\n正文\n第5章 求月票（下）");
    heading::normalize(&mut b, Keep).unwrap();
    assert_eq!(b.to_text(), "第004章：雨停了。\n正文\n第5章 求月票（下）");
    // 稳定 ID 每次解析重新分配：跨解析比较内容而非 ID。
    let reparsed = book(&b.to_text());
    assert_eq!(reparsed.to_text(), b.to_text());
    assert_eq!(reparsed.chapters.len(), b.chapters.len());
    for (a, c) in reparsed.chapters.iter().zip(&b.chapters) {
        assert_eq!(a.title, c.title);
        assert_eq!(a.level, c.level);
        assert_eq!(a.body, c.body);
    }
    assert_eq!(indices(&heading::analyze(&b), PossibleAd), [1]);
}

#[test]
fn chinese_numbers_roundtrip_with_zero_groups() {
    for (n, cn) in [
        (0, "零"),
        (10, "十"),
        (15, "十五"),
        (101, "一百零一"),
        (1010, "一千零一十"),
        (10001, "一万零一"),
        (12_345_678, "一千二百三十四万五千六百七十八"),
        (100_000_010, "一亿零一十"),
    ] {
        let mut b = book(&format!("第{n}章"));
        heading::normalize(&mut b, Chinese).unwrap();
        assert_eq!(b.to_text(), format!("第{cn}章"));
        heading::normalize(&mut b, Arabic).unwrap();
        assert_eq!(b.to_text(), format!("第{n}章"));
    }
    let mut b = book(&format!("第{}章", u64::MAX));
    heading::normalize(&mut b, Chinese).unwrap();
    assert_eq!(heading::parse(&b.to_text()).unwrap().number, Some(u64::MAX));
}

#[test]
fn diagnose_per_volume_deduplicates_before_finding_ranges() {
    let input = "卷一\n第1章 春\n甲\n第3章 夏\n乙\n第二章 春\n丙\n第０３章 夏\n　\t\n第3章 夏\n丁\n第999999999章 末\n戊\n第二卷\n第1章 春\n甲\n第一节\n乙\n第2章 夏\n甲\n第一节\n丙\n";
    let b = book(input);
    let before = b.clone();
    let issues = heading::analyze(&b);
    assert_eq!(before, b);
    assert_eq!(indices(&issues, DuplicateNumber), [2]);
    assert_eq!(indices(&issues, OutOfOrder), [3]);
    assert_eq!(indices(&issues, MissingNumber), [6]);
    assert!(issues.iter().any(|i| i.message.contains("4–999999998")));
    assert_eq!(indices(&issues, DuplicateTitle), [5]);
    assert_eq!(indices(&issues, Empty), [4]);
    assert!(indices(&issues, TooShort).contains(&1));
    let b = book(&format!(
        "第1章\n{}\n第2章\n{}",
        "甲 \t".repeat(20_000),
        "乙".repeat(20_001)
    ));
    assert_eq!(indices(&heading::analyze(&b), TooLong), [1]);
}

#[test]
fn explicit_renumber_and_rename_preserve_boundaries() {
    let mut b = book("前置\r\n第一卷 风\r\n第8回 云（上）\r\n甲\r\n第一节\n楔子\n番外\n后记\n第004章 星\n乙\n第二卷\n第八章 月");
    b.renumber("第", "章");
    assert_eq!(b.to_text(),"前置\r\n第一卷 风\r\n第1回 云（上）\r\n甲\r\n第一节\n楔子\n番外\n后记\n第2章 星\n乙\n第二卷\n第3章 月");
    heading::renumber(&mut b, 7, true).unwrap();
    assert_eq!(b.chapters[2].title, "第7回 云（上）");
    assert_eq!(
        b.chapters.last().unwrap().heading.as_deref(),
        Some("第7章 月")
    );
    let original = b.clone();
    assert!(heading::renumber(&mut b, u64::MAX, false).is_err());
    assert!(b.rename(0, " ").is_err());
    assert!(b.rename(0, "坏\n标题").is_err());
    assert_eq!(b, original);
    b.rename(0, " 序章 ").unwrap();
    b.rename(2, "第七回 云（下）").unwrap();
    assert!(b
        .to_text()
        .starts_with("序章\r\n前置\r\n第一卷 风\r\n第七回 云（下）\r\n甲"));
    let last = b.chapters.len() - 1;
    b.rename(last, "尾声").unwrap();
    assert_eq!(b.chapters[last].heading.as_deref(), Some("尾声"));
}

#[test]
fn moving_final_chapter_does_not_glue_lines() {
    let mut crlf = book("第1章\r\n甲\r\n第2章");
    crlf.move_chapter(1, 0).unwrap();
    assert_eq!(crlf.to_text(), "第2章\r\n第1章\r\n甲\r\n");
    for (from, to) in [(0, 1), (1, 0)] {
        for (ending, expected) in [("", ""), ("\n乙", "乙\n")] {
            let mut b = book(&format!("第1章\n甲\n第2章{ending}"));
            b.move_chapter(from, to).unwrap();
            assert_eq!(b.to_text(), format!("第2章\n{expected}第1章\n甲\n"));
        }
    }
}

#[test]
fn spacing_is_separate_idempotent_and_handles_empty_neighbors() {
    let mut b = book("\n第1章\n \n  正文  \n\n\n第2章\n\n第3章\n第4章");
    heading::set_spacing(&mut b, 2, 1).unwrap();
    assert_eq!(
        b.to_text(),
        "第1章\n\n  正文  \n\n\n第2章\n\n\n第3章\n\n\n第4章"
    );
    let once = b.clone();
    heading::set_spacing(&mut b, 2, 1).unwrap();
    assert_eq!(b, once);
    heading::set_spacing(&mut b, 0, 0).unwrap();
    assert_eq!(b.to_text(), "第1章\n  正文  \n第2章\n第3章\n第4章");
}

#[test]
#[ignore = "设置 NOVEL_GENIUS_REFERENCE_TXT 为本地 UTF-8 样本路径"]
fn reference_diagnostics() {
    // 缺环境变量时打印说明后跳过，与其他 ignored 用例一致，不 unwrap 崩溃。
    let Some(path) = std::env::var_os("NOVEL_GENIUS_REFERENCE_TXT") else {
        eprintln!("跳过：未设置 NOVEL_GENIUS_REFERENCE_TXT");
        return;
    };
    let input = std::fs::read_to_string(path).unwrap();
    let text = input.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let b = book(&text);
    assert_eq!(b.chapters.len(), 1578);
    assert!(b.chapters[0].heading.is_none());
    let issues = heading::analyze(&b);
    let entries = heading::entries(&b);
    let number = |i: usize| entries[i].heading.as_ref().unwrap().number.unwrap();
    let distinct = (1..entries.len())
        .map(number)
        .collect::<std::collections::BTreeSet<_>>();
    assert!(distinct.into_iter().eq(1..=1571));
    for i in indices(&issues, DuplicateNumber) {
        let j = (i + 1..entries.len())
            .find(|&j| number(j) == number(i))
            .unwrap();
        assert!(b.chapters[i].body != b.chapters[j].body);
    }
    assert_eq!(
        indices(&issues, DuplicateNumber)
            .into_iter()
            .map(number)
            .collect::<Vec<_>>(),
        [42, 43, 407, 423, 434, 459]
    );
    let reversals = indices(&issues, OutOfOrder);
    assert_eq!(reversals.len(), 1);
    assert_eq!((number(reversals[0] - 1), number(reversals[0])), (43, 42));
    assert_eq!(indices(&issues, Empty), [408, 425, 437, 463]);
    assert!(indices(&issues, MissingNumber).is_empty());
    assert!(indices(&issues, DuplicateTitle).is_empty());
    assert_eq!(
        entries
            .iter()
            .skip(1)
            .filter(|e| number(e.index) == 459)
            .map(|e| e.chars)
            .collect::<Vec<_>>(),
        [3116, 3068]
    );
    assert!(b.to_text() == text);
}

#[test]
fn pinyin_is_review_only_and_ignores_plain_english() {
    let spans = novel_genius_core::heading::pinyin_spans("海*dēng，sè 和 xìng；hello world abc");
    let text = "海*dēng，sè 和 xìng；hello world abc";
    let got: Vec<&str> = spans.iter().map(|r| &text[r.clone()]).collect();
    assert_eq!(got, ["dēng", "sè", "xìng"]);
    let mut b = book("第1章 起\n甲 dēng 乙\n第2章 承\n丙\n");
    let issues = heading::analyze(&b);
    assert!(issues.iter().any(|i| i.kind == heading::IssueKind::Pinyin));
    // 审阅不改正文。
    let before = b.to_text();
    heading::normalize(&mut b, heading::NumberStyle::Keep).unwrap();
    assert_eq!(b.to_text(), before);
}

#[test]
fn reorder_fixes_out_of_order_without_losing_any_body() {
    let text = "第40章 甲\n四十\n第41章 乙\n四十一\n第42章 丙\n四十二\n第43章 丁\n四十三\n第42章 戊\n四十二下\n第43章 己\n四十三下\n";
    let mut b = book(text);
    assert_eq!(
        heading::analyze(&b)
            .iter()
            .filter(|i| i.kind == OutOfOrder)
            .count(),
        1
    );
    let mut bodies_before: Vec<String> = b.chapters.iter().map(|c| c.body.clone()).collect();
    bodies_before.sort();
    let moved = heading::reorder(&mut b).unwrap();
    assert!(moved > 0);
    let titles: Vec<&str> = b.chapters.iter().map(|c| c.title.trim()).collect();
    assert_eq!(
        titles,
        [
            "第40章 甲",
            "第41章 乙",
            "第42章 丙",
            "第42章 戊",
            "第43章 丁",
            "第43章 己",
        ]
    );
    let mut bodies_after: Vec<String> = b.chapters.iter().map(|c| c.body.clone()).collect();
    bodies_after.sort();
    assert_eq!(bodies_before, bodies_after);
    assert_eq!(
        heading::analyze(&b)
            .iter()
            .filter(|i| i.kind == OutOfOrder)
            .count(),
        0
    );
}

#[test]
fn reorder_keeps_anchors_and_sections_with_their_chapter() {
    let text = "卷一 风\n序 引子\n引\n第2章 乙\n乙正文\n第二节 小\n小正文\n第1章 甲\n甲正文\n番外 春\n春正文\n";
    let mut b = book(text);
    let before: Vec<(String, String)> = b
        .chapters
        .iter()
        .map(|c| (c.title.clone(), c.body.clone()))
        .collect();
    heading::reorder(&mut b).unwrap();
    let after: Vec<(String, String)> = b
        .chapters
        .iter()
        .map(|c| (c.title.clone(), c.body.clone()))
        .collect();
    assert_eq!(before.len(), after.len());
    let titles: Vec<&str> = b.chapters.iter().map(|c| c.title.trim()).collect();
    assert_eq!(titles[0], "卷一 风");
    assert_eq!(titles[1], "序 引子");
    assert_eq!(titles[2], "第1章 甲");
    assert_eq!(titles[3], "第2章 乙");
    assert_eq!(titles[4], "第二节 小");
    assert_eq!(titles[5], "番外 春");
    assert_eq!(before.iter().filter(|s| s.1.contains("小正文")).count(), 1);
}

#[test]
fn export_list_marks_suspicious_and_detects_exact_duplicates_only() {
    let text = "第1章 甲\n正文甲\n第2章 乙\n正文乙\n第2章 乙\n正文乙\n第4章 丁\n\n";
    let b = book(text);
    assert_eq!(heading::duplicate_exact(&b), vec![vec![1, 2]]);
    let list = heading::export_list(&b);
    assert!(list.starts_with("顺序\t标题\t字数\t检查\n"));
    assert!(list.contains("???"));
    assert!(list.contains("完全重复的章（第 2、3 项）"));
    assert!(list.contains("缺号：3"));
}

#[test]
fn inline_titles_detects_two_clear_chapters() {
    let line = "第1章 起 第2章 承";
    let spans = heading::detect_inline_titles(line);
    assert_eq!(spans.len(), 2);
    assert_eq!(&line[spans[0].clone()], "第1章");
    assert_eq!(&line[spans[1].clone()], "第2章");
    assert!(heading::has_inline_titles(line));
}

#[test]
fn inline_titles_three_chapters() {
    let line = "第1章 起 第2章 承 第3章 转";
    let spans = heading::detect_inline_titles(line);
    assert_eq!(spans.len(), 3);
    assert_eq!(&line[spans[2].clone()], "第3章");
}

#[test]
fn inline_titles_ignores_prose_references() {
    assert!(heading::detect_inline_titles("见第1章或第2章").is_empty());
    assert!(heading::detect_inline_titles("他读了第1章和第2章").is_empty());
    assert!(!heading::has_inline_titles("见第1章或第2章"));
}

#[test]
fn inline_titles_single_heading_not_flagged() {
    let line = "第1章 这是一个标题";
    assert_eq!(heading::detect_inline_titles(line).len(), 1);
    assert!(!heading::has_inline_titles(line));
}

#[test]
fn inline_titles_skips_low_confidence_candidates() {
    // 裸数字候选 clear=false，不参与行内检测，避免误判正文。
    assert!(heading::detect_inline_titles("1. 甲 2. 乙").is_empty());
}

#[test]
fn inline_titles_leading_whitespace_offsets_correct() {
    let line = "  第1章 起 第2章 承";
    let spans = heading::detect_inline_titles(line);
    assert_eq!(spans.len(), 2);
    assert_eq!(&line[spans[0].clone()], "第1章");
    assert_eq!(&line[spans[1].clone()], "第2章");
}

#[test]
fn analyze_reports_inline_titles_in_body_only() {
    let text = "第1章 甲\n正文甲\n待续 第2章 乙 第3章 丙\n正文丙\n";
    let b = book(text);
    let issues = heading::analyze(&b);
    let inline = indices(&issues, InlineTitles);
    assert_eq!(inline, vec![0]);
    // 仅报告，不改变原文。
    assert_eq!(b.to_text(), text);
}

#[test]
fn break_inline_titles_only_inserts_newlines() {
    let text = "第1章 甲\n正文甲\n待续 第2章 乙 第3章 丙\n正文丙\n";
    let broken = heading::break_inline_titles(text);
    // 去掉所有换行后逐字一致：未删除/替换任何原有字符。
    assert_eq!(broken.replace('\n', ""), text.replace('\n', ""));
    assert_ne!(broken, text);
    // 第2章/第3章 成为独立行首。
    assert!(broken.contains("\n第2章 乙"));
    assert!(broken.contains("\n第3章 丙"));
}

#[test]
fn break_inline_titles_leaves_normal_lines_untouched() {
    let text = "第1章 这是一个标题\n正文段落。\n见第1章或第2章\n";
    assert_eq!(heading::break_inline_titles(text), text);
}

#[test]
fn break_inline_titles_no_leading_blank_for_line_start_heading() {
    let text = "第1章 起 第2章 承\n";
    let broken = heading::break_inline_titles(text);
    assert_eq!(broken, "第1章 起 \n第2章 承\n");
    assert!(!broken.starts_with('\n'));
}

#[test]
fn break_inline_titles_then_split_preserves_all_body() {
    let text = "第1章 甲\n正文甲\n待续 第2章 乙 第3章 丙\n正文丙\n";
    let broken = heading::break_inline_titles(text);
    let split = book(&broken);
    assert_eq!(split.chapters.len(), 3);
    // 重新合并后去掉换行与原文一致（无字符损失）。
    assert_eq!(split.to_text().replace('\n', ""), text.replace('\n', ""));
}
