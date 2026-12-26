//! 黑盒调用 core 的公共 API。所有正文均为自造样本，不依赖本地 reference。
use novel_genius_core::{
    diff::{apply_edits, UndoStack},
    legacy_import::{parse_custreg, parse_remove},
    rules::{adapt_crlf_pattern, ByteRange, LiteralRemover, Pipeline, Rule, ScanOptions},
    Error,
};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn compile(config: &str) -> novel_genius_core::rules::CompiledRule {
    parse_custreg(config).unwrap().remove(0).compile().unwrap()
}

#[test]
fn quote_join_keeps_every_character_in_lf_and_crlf() {
    for count in 2..=5 {
        let pieces = ["今夜", "春水", "😊流过", "一座", "小桥。"];
        let pattern = format!(
            r#"(“[^”“\n]*)[^”。！？…]\n{}([^”“\n]*”)"#,
            r"([^”“\n]*)[^”。！？…]\n".repeat(count - 2)
        );
        let repl: String = (1..=count).map(|n| format!("${n}")).collect();
        let rule = compile(&format!("接行\r\n{pattern}\r\n{repl}\r\n"));
        for nl in ["\n", "\r\n"] {
            let prefix = format!("序🙂{nl}{nl}");
            let quote = format!("“{}”", pieces[..count].join(nl));
            let text = format!("{prefix}{quote}{nl}尾");
            let expected = format!("{prefix}“{}”{nl}尾", pieces[..count].concat());
            assert_eq!(rule.apply(&text).unwrap(), expected);
            let ranges = rule.find_ranges(&text).unwrap();
            assert_eq!(
                ranges,
                [ByteRange {
                    start: prefix.len(),
                    end: prefix.len() + quote.len()
                }]
            );
            assert!(rule.is_match(&text).unwrap());
        }
    }
}

#[test]
fn legacy_newline_capture_maps_to_source_offsets() {
    let r = compile("改章\n(第[一二]) (.+?)(\\r\\n)\n$1章 $2$3\n");
    let newline = compile("换行\n\\n\n\\r\\n\n");
    for nl in ["\n", "\r\n"] {
        let src = format!("序{nl}第一 初见{nl}第二 春雨{nl}");
        assert_eq!(
            r.apply(&src).unwrap(),
            format!("序{nl}第一章 初见{nl}第二章 春雨{nl}")
        );
        assert_eq!(newline.apply(&src).unwrap(), src);
        for m in newline.find_ranges(&src).unwrap() {
            assert_eq!(&src[m.start..m.end], nl);
        }
    }
    assert_eq!(adapt_crlf_pattern(r"a\r\nb\rc\\r\n"), r"a\nb\rc\\r\n");
}

#[test]
fn captured_virtual_cr_never_creates_an_extra_line() {
    let line = compile("行尾\n^(.+)$\n$1。\n");
    assert_eq!(line.apply("甲\n乙\r\n").unwrap(), "甲。\n乙。\r\n");
    let identity = compile("保留\n([^\\n]+\\n)\n$1\n");
    assert!(identity.collect_edits("甲\n乙\r\n").unwrap().is_empty());
}

#[test]
fn legacy_han_range_and_native_character_classes() {
    let r = compile("标点\n([\\x4e00-\\x9fa5]+)。([\\x4e00-\\x9fa5]+。.*\\n)\n$1，$2\n");
    assert_eq!(r.apply("甲。乙。\n").unwrap(), "甲，乙。\n");
    assert_eq!(r.apply("A。B。\n").unwrap(), "A。B。\n");
    assert!(Rule::highlight("原生", r"\x4e00")
        .compile()
        .unwrap()
        .is_match("N00")
        .unwrap());
    assert_eq!(
        compile("字面\n\\\\x4e00\n字面\n").apply(r"\x4e00").unwrap(),
        "字面"
    );
}

#[test]
fn numeric_named_and_optional_captures_with_or_without_jit() {
    let rule = Rule::replace("交换", r"(?<first>甲)(乙)(丙)?", r"\2${first}$3$$");
    for jit in [false, true] {
        let r = rule.compile_with_jit(jit).unwrap();
        assert_eq!(r.apply("甲乙甲乙丙").unwrap(), "乙甲$乙甲丙$");
    }
    for repl in ["$3", "${missing}", "$999999999999999999999999999999"] {
        assert!(Rule::replace("错误组", "(甲)", repl).compile().is_err());
    }
    assert!(matches!(
        Rule::delete("错误模式", "([").compile(),
        Err(Error::RegexCompile { .. })
    ));
}

#[test]
fn unicode_zero_width_and_highlight() {
    let r = Rule::replace("标记", "(?=.)", "·").compile().unwrap();
    assert_eq!(r.apply("甲😊乙").unwrap(), "·甲·😊·乙");
    let h = Rule::highlight("重复", r"^(.{2,}\n)\1").compile().unwrap();
    let src = "序\n甲乙\n甲乙\n";
    assert_eq!(
        h.find_ranges(src).unwrap(),
        [ByteRange {
            start: 4,
            end: src.len()
        }]
    );
    assert_eq!(h.apply(src).unwrap(), src);
}

#[test]
fn selection_cancellation_and_deadline_do_not_partially_apply() {
    let r = Rule::delete("选区", "乙").compile().unwrap();
    let src = "乙甲乙";
    let opts = ScanOptions {
        scope: Some(ByteRange { start: 3, end: 9 }),
        ..Default::default()
    };
    assert_eq!(
        apply_edits(src, &r.collect_edits_with(src, opts).unwrap()).unwrap(),
        "乙甲"
    );
    let cancelled = AtomicBool::new(true);
    for bad in [
        ScanOptions {
            cancelled: Some(&cancelled),
            ..opts
        },
        ScanOptions {
            deadline: Some(Instant::now()),
            ..opts
        },
        ScanOptions {
            scope: Some(ByteRange { start: 1, end: 3 }),
            ..opts
        },
    ] {
        assert!(r.collect_edits_with(src, bad).is_err());
    }
}

#[test]
fn preview_stops_without_committing_partial_results() {
    let cancelled = AtomicBool::new(true);
    let p = Pipeline::new()
        .with_literal(LiteralRemover::new(&["广".into()]))
        .push(Rule::delete("删除", "告").compile().unwrap());
    assert!(p
        .preview_with_limits("广告", Some(&cancelled), None)
        .is_err());
    assert!(p
        .preview_with_limits("广告", None, Some(std::time::Duration::ZERO))
        .is_err());
    assert_eq!(p.preview("广告").unwrap().text(), "");
}

#[test]
fn preview_legacy_offsets_and_incremental_undo() {
    let terms = parse_remove("　。\r\n　，\r\n　：\r\n[推广]\r\n");
    let pipeline = Pipeline::new()
        .with_literal(LiteralRemover::new(&terms))
        .push(compile(
            "修正\n(“[^”“\\n]*)[^”。！？…]\\n([^”“\\n]*”)\n$1$2\n",
        ));
    let before = "序[推广]\n他说：“从前\n有座山，你好。”\n";
    let preview = pipeline.preview(before).unwrap();
    let mut undo = UndoStack::new();
    assert_eq!(preview.text(), "序\n他说：“从前有座山，你好。”\n");
    assert!(preview.confirm_apply("过期", &mut undo).is_err());
    assert!(!undo.can_undo());
    let after = preview.confirm_apply(before, &mut undo).unwrap();
    assert_eq!(undo.undo_len(), 1);
    assert_eq!(undo.undo(&after).unwrap().unwrap(), before);
    assert_eq!(undo.redo(before).unwrap().unwrap(), after);
}
