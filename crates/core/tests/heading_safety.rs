use novel_genius_core::{
    automation::auto_organize,
    heading::{duplicate_exact, normalize, reorder, NumberStyle},
    model::OwnedBook,
};

fn book(text: &str) -> OwnedBook {
    OwnedBook::from_text(text, "测试", None, None).unwrap()
}

/// 内容一致比较：稳定 ID 每次解析重新分配，不参与跨解析比较。
fn same_content(a: &OwnedBook, b: &OwnedBook) -> bool {
    a.title == b.title
        && a.author == b.author
        && a.chapters.len() == b.chapters.len()
        && a.chapters.iter().zip(&b.chapters).all(|(x, y)| {
            x.title == y.title && x.heading == y.heading && x.body == y.body && x.level == y.level
        })
}

#[test]
fn auto_export_and_reopen_preserves_heading_and_body_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("输入.txt");
    let dst = dir.path().join("整理.txt");
    let input = "第2章 出发\n第二章正文\n第1章 开端\n第一章正文";
    std::fs::write(&src, input).unwrap();
    let mut b = book(&std::fs::read_to_string(&src).unwrap());
    auto_organize(&mut b).unwrap();
    std::fs::write(&dst, b.to_text()).unwrap();
    let reopened = book(&std::fs::read_to_string(dst).unwrap());
    assert!(same_content(&reopened, &b));
    assert_eq!(reopened.chapters.len(), 2);
    assert_eq!(reopened.chapters[0].body.trim(), "第一章正文");
    assert_eq!(reopened.chapters[1].body.trim(), "第二章正文");
    let text = reopened.to_text();
    let warnings = novel_genius_core::heading::analyze(&reopened);
    let lines: Vec<_> = warnings
        .iter()
        .filter(|i| i.kind == novel_genius_core::heading::IssueKind::LowConfidence)
        .map(|i| (i.index, text[i.range.clone()].trim()))
        .collect();
    assert_eq!(lines, [(0, "第一章正文"), (1, "第二章正文")]);
    assert_eq!(std::fs::read(src).unwrap(), input.as_bytes());
}

#[test]
fn suppress_only_an_immediate_unseparated_echo_in_default_mode() {
    let input = "第０２回 出发\r\n　\r\n第二回写了什么\r\n";
    let b = book(input);
    assert_eq!(b.chapters.len(), 1);
    assert_eq!(b.to_text(), input);
    for s in [
        "第1章 甲\n第一章 乙",
        "第1章 甲\n第一章：乙",
        "第1章 甲\n第一章（下）",
        "第1章 甲\n第一回紧接",
        "第1章 甲\n第二章紧接",
        "第1章 甲\n一行正文\n第一章紧接",
        "第1章不确定\n第一章紧接",
    ] {
        assert_eq!(book(s).chapters.len(), 2, "{s}");
    }
    for (primary, extra) in [(Some("^第"), None), (None, Some("^第二回"))] {
        let b =
            novel_genius_core::chapter::split_with_additional(input, "测试", None, primary, extra)
                .unwrap();
        assert_eq!(b.chapters.len(), 2);
    }
}

#[test]
fn confirmed_cuts_preserve_prose_that_looks_like_a_heading() {
    let split = |s: &str| OwnedBook::from_text(s, "测试", None, Some("^第[0-9]+章")).unwrap();
    let mut b = split("第2章 出发\n第二章正文\n第1章 开端\n第一章正文");
    assert_eq!(reorder(&mut b).unwrap(), 2);
    assert_eq!(
        b.to_text(),
        "第1章 开端\n第一章正文\n第2章 出发\n第二章正文\n"
    );
    assert!(same_content(&split(&b.to_text()), &b));
}

#[test]
fn sorted_eof_with_empty_body_or_final_section_gets_correct_eol() {
    for eol in ["\n", "\r\n"] {
        for tail in ["", "\n甲", "\n第一节", "\n第一节\n小节正文"] {
            let input = format!("第2章\n乙\n第1章{tail}").replace('\n', eol);
            let expected = format!("第1章{tail}\n第2章\n乙\n").replace('\n', eol);
            let mut b = book(&input);
            assert_eq!(reorder(&mut b).unwrap(), 2);
            assert_eq!(b.to_text(), expected);
            assert!(same_content(&book(&expected), &b));
            assert_eq!(reorder(&mut b).unwrap(), 0);
            assert_eq!(b.to_text(), expected);
        }
    }
}

#[test]
fn uncertain_titles_or_children_anchor_the_entire_subtree() {
    for anchor in ["Chapter 2", "第2章疑似正文", "第2章\n第二节疑似正文"] {
        let input = format!("第3章\n丙\n{anchor}\n乙\n第1章\n甲");
        let mut b = book(&input);
        assert_eq!(reorder(&mut b).unwrap(), 0);
        normalize(&mut b, NumberStyle::Keep).unwrap();
        assert_eq!(b.to_text(), input);
    }
    let mut b = book("第 2 章 ：旧名\n乙\n第1章\n甲");
    b.chapters[0].title = "已手改".into();
    let before = b.clone();
    normalize(&mut b, NumberStyle::Keep).unwrap();
    assert_eq!(reorder(&mut b).unwrap(), 0);
    assert_eq!(b, before);
}

#[test]
fn only_confirmed_nonempty_identical_sibling_leaves_are_deletable() {
    for input in [
        "第一卷\n第1章 开端\n第一节\n甲\n第二卷\n第1章 开端\n第一节\n乙\n",
        "第一卷\n第1章\n甲\n第二卷\n第1章\n甲\n",
        "第1章\n甲\n第一节\n乙\n第1章\n甲\n第一节\n乙\n",
        "第1章\n第一节\n甲\n第2章\n第一节\n甲\n",
        "第1章\n第1章\n",
        "第1章\n甲\n 第1章\n甲\n",
        "第1章不明确\n甲\n第1章不明确\n甲\n",
    ] {
        assert!(duplicate_exact(&book(input)).is_empty(), "{input}");
    }
    let b = book("第1章\n第一节\n甲\n第一节\n甲\n第2章\n乙\n第2章\n乙\n");
    assert_eq!(duplicate_exact(&b), [vec![1, 2], vec![3, 4]]);
}
