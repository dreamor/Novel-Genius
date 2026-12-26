//! 本地实物回归：仅在用户提供原样本后显式运行；不写文件、不输出原文。
//! cargo test --locked -p novel-genius-core --test local_reference -- --ignored --nocapture

use novel_genius_core::{
    diff::UndoStack,
    legacy_import::{parse_custreg, parse_remove},
    rules::{LiteralRemover, Mode, Pipeline},
    text::{decode_strict, decode_strict_with_meta, encode, normalize_to_lf},
};
use std::{fs, path::Path};

#[test]
#[ignore = "需要本地 reference/ 下的用户样本及 txtFormat 配置"]
fn original_book_and_configs() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference");
    let paths = fs::read_dir(&root)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let tool = paths
        .iter()
        .find(|d| d.join("custreg.txt").is_file() && d.join("remove.txt").is_file())
        .ok_or("未找到 txtFormat 配置")?;
    let book = paths
        .iter()
        .find(|p| {
            p.extension().is_some_and(|e| e == "txt")
                && p.metadata().is_ok_and(|m| m.len() == 12_251_070)
        })
        .ok_or("未找到审查样书")?;
    let raw = fs::read(book)?;
    let (source, meta) = decode_strict_with_meta(&raw)?;
    assert!(encode(&source, meta)? == raw, "源编码回写不一致");
    let (cfg, _) = decode_strict(&fs::read(tool.join("custreg.txt"))?)?;
    let rules = parse_custreg(&cfg)?;
    assert_eq!(rules.len(), 21);
    assert_eq!(rules.iter().filter(|r| r.mode == Mode::Delete).count(), 6);
    for rule in &rules {
        rule.compile()?;
    }
    for n in 2..=5 {
        let pieces = ["远山", "清风", "初雪", "灯火", "夜色"];
        let rule = rules[n - 2].compile()?;
        for nl in ["\n", "\r\n"] {
            let s = format!("“{}”", pieces[..n].join(nl));
            assert_eq!(rule.apply(&s)?, format!("“{}”", pieces[..n].concat()));
        }
    }
    let punctuation = rules
        .iter()
        .find(|r| r.name == "连续句号")
        .ok_or("缺少连续句号规则")?
        .compile()?;
    assert_eq!(punctuation.apply("甲。乙。\n")?, "甲，乙。\n");
    let (dictionary, _) = decode_strict(&fs::read(tool.join("remove.txt"))?)?;
    let terms = parse_remove(&dictionary);
    assert_eq!(terms.len(), 1202);
    assert_eq!(terms.iter().filter(|s| s.trim() != s.as_str()).count(), 38);
    assert_eq!(terms.iter().filter(|s| s.chars().count() == 1).count(), 27);
    let remover = LiteralRemover::new(&terms);
    assert_eq!(
        remover.remove_all("他说：你好，世界。"),
        "他说：你好，世界。"
    );
    let pipe = Pipeline::new().with_literal(remover);
    let input = normalize_to_lf(&source);
    let preview = pipe.preview(&input)?;
    let counts = |s: &str| ['。', '，', '：', '”', '！'].map(|c| s.matches(c).count());
    println!(
        "{} bytes; literal hits: {}; punctuation {:?} -> {:?}",
        raw.len(),
        preview.stats().literal_hits,
        counts(&input),
        counts(preview.text())
    );
    assert_eq!(counts(&input), [81519, 248070, 9537, 33607, 20042]);
    assert_eq!(counts(preview.text()), [81350, 247979, 8031, 33566, 20040]);
    assert_eq!(preview.stats().literal_hits, 66756);
    let mut stack = UndoStack::new();
    let after = preview.confirm_apply(&input, &mut stack)?;
    assert!(after == preview.text(), "预览与应用不一致");
    let restored = stack.undo(&after).ok_or("缺少撤销")??;
    assert!(restored == input, "全文撤销不一致");
    assert!(
        stack.redo(&restored).ok_or("缺少重做")?? == after,
        "全文重做不一致"
    );
    assert!(fs::read(book)? == raw, "磁盘原书发生变化");
    Ok(())
}
