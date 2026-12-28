use novel_genius_core::{
    automation::Plan,
    model::OwnedBook,
    preset::{FormatCounts, FormatOptions, Punctuation},
};

#[test]
fn independent_widths_round_trip_and_protect_titles_and_urls() {
    let src = "第2章 Ab３\n甲!乙 AzｂＣ９0 3.14 éα https://Example.org/a2?X=4 &#28783;";
    for (digits, letters, expected) in [
        ("Chinese", "Keep", "AzｂＣ９０ ３.１４"),
        ("Keep", "Ascii", "AzbC９0 3.14"),
        ("Ascii", "Chinese", "ＡｚｂＣ90 3.14"),
    ] {
        let json = format!(r#"{{"digits":"{digits}","letters":"{letters}"}}"#);
        let plan: Plan = serde_json::from_str(&json).unwrap();
        let mut book = OwnedBook::from_text(src, "书1A", None, None).unwrap();
        assert_eq!(plan.apply(&mut book).unwrap(), 1);
        assert_eq!(book.to_text(), src.replace("AzｂＣ９0 3.14", expected));
        assert_eq!(book.title, "书1A");
        assert_eq!(plan.apply(&mut book).unwrap(), 0);
    }
}

#[test]
fn punctuation_stays_stable_after_widening_letters_and_digits() {
    let options = FormatOptions {
        digits: Punctuation::Chinese,
        letters: Punctuation::Chinese,
        punctuation: Punctuation::Chinese,
        normalize_quotes: true,
        ..Default::default()
    };
    let preview = options.preview("甲!乙 3.14 A\"B C\"D").unwrap();
    assert_eq!(preview.text(), "甲！乙 ３.１４ Ａ\"Ｂ Ｃ\"Ｄ");
    assert!(options.preview(preview.text()).unwrap().edits().is_empty());
}

#[test]
fn counts_explain_merged_edits_and_non_whitespace_delta() {
    let options = FormatOptions {
        decode_han: true,
        normalize_ellipsis: true,
        normalize_dash: true,
        normalize_quotes: true,
        restore_mask: true,
        join_after: Some(3),
        indent: Some("　"),
        split_sentences: true,
        ..Default::default()
    };
    let src = "甲乙丙丁\n戊&#28783;...己---庚*辛说\"好。\"明天…啊。";
    let preview = options.preview(src).unwrap();
    assert_eq!(
        preview.text(),
        "　甲乙丙丁戊灯……己——庚辛说“好。”\n　明天……啊。"
    );
    let counts = preview.counts;
    assert_eq!(
        counts,
        FormatCounts {
            decoded: 1,
            ellipsis: 2,
            dash: 1,
            quotes: 2,
            masks: 1,
            indents: 2,
            joined: 1,
            entity_delta: -7,
            ellipsis_delta: 0,
            dash_delta: -1,
        }
    );
    let len = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count() as i64;
    assert_eq!(
        len(preview.text()) - len(src),
        counts.entity_delta + counts.ellipsis_delta + counts.dash_delta - counts.masks as i64
    );
    assert_eq!(
        options.preview(preview.text()).unwrap().counts,
        FormatCounts::default()
    );
}
