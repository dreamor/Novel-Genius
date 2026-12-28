//! 性能验收回归：仅在提供实书样本后显式运行（release 下计时最有意义）。
//! cargo test --release -p novel-genius-core --test perf -- --ignored --nocapture
//! 环境变量 NOVEL_GENIUS_REFERENCE_TXT 指向本地 UTF-8/可解码书稿；只读，不写文件、不输出原文。
//! 上限刻意宽松（debug 亦可通过）；release 实测远小于此（见 docs/02 §4.5）。

use novel_genius_core::{
    automation, convert, heading,
    model::OwnedBook,
    rulelib::{RuleEntry, RuleLibrary},
    text::{decode_strict, normalize_to_lf},
    workflow::Workflow,
};
use std::{env, fs, time::Instant};

fn twenty_rules() -> RuleLibrary {
    let specs: &[(&str, &str, Option<&str>)] = &[
        ("网址", r"https?://\S+", Some("")),
        ("邮箱", r"[\w.]+@[\w.]+", Some("")),
        ("求票", r"求月票|求推荐|求收藏", Some("")),
        ("多空格", r"[ \t]{2,}", Some(" ")),
        ("省略号", r"\.{3,}", Some("……")),
        ("破折号", r"—{2,}", Some("——")),
        ("直引号", r#""([^"]*)""#, Some("“$1”")),
        ("半角逗号", r",", Some("，")),
        ("半角问号", r"\?", Some("？")),
        ("半角感叹", r"!", Some("！")),
        ("半角括号", r"\(([^)]*)\)", Some("（$1）")),
        ("分隔线", r"[-=]{4,}", Some("")),
        ("重复字", r"(.)\1{2,}", Some("$1$1")),
        ("章号审阅", r"第[0-9]+章", None),
        ("数字审阅", r"[0-9]+", None),
        ("英文审阅", r"[a-zA-Z]+", None),
        ("尾空白", r"[ \t]+\n", Some("\n")),
        ("未完提示", r"本章未完", Some("")),
        ("下一页", r"点击下一页", Some("")),
        ("继续阅读", r"继续阅读", Some("")),
    ];
    let mut lib = RuleLibrary::default();
    for (i, (name, pattern, repl)) in specs.iter().enumerate() {
        lib.rules.push(RuleEntry {
            name: format!("{name}{i}"),
            pattern: (*pattern).to_owned(),
            replacement: repl.map(|s| (*s).to_owned()),
            enabled: true,
            legacy: false,
        });
    }
    lib
}

#[test]
#[ignore = "需要 NOVEL_GENIUS_REFERENCE_TXT 实书样本（release 下运行）"]
fn real_book_within_generous_budget() -> Result<(), Box<dyn std::error::Error>> {
    let path = env::var_os("NOVEL_GENIUS_REFERENCE_TXT").expect("设置 NOVEL_GENIUS_REFERENCE_TXT");
    let input = decode_strict(&fs::read(path)?)?.0;
    let text = normalize_to_lf(&input);
    let book = OwnedBook::from_text(&text, "性能样书", None, None)?;
    let body_chars: usize = book
        .chapters
        .iter()
        .flat_map(|c| c.body.chars())
        .filter(|c| !c.is_whitespace())
        .count();
    eprintln!(
        "样书：{} 章，非空白正文 {body_chars} 字",
        book.chapters.len()
    );
    assert!(body_chars > 100_000, "样本太小，不足以验收性能");

    let plan = automation::auto_plan();

    let start = Instant::now();
    let flow = Workflow::new(&plan, &twenty_rules(), Vec::new())?;
    let _ = flow.run(book.clone())?;
    let organize = start.elapsed();
    eprintln!("整理（20 规则 + auto_plan）：{organize:?}");
    assert!(organize.as_secs_f64() < 20.0, "整理超时：{organize:?}");

    let start = Instant::now();
    let _ = heading::analyze(&book);
    let _ = heading::duplicate_exact(&book);
    let mut chars = 0usize;
    for c in &book.chapters {
        for s in [c.heading.as_deref().unwrap_or_default(), &c.body] {
            chars += s.chars().count();
        }
    }
    let stats = start.elapsed();
    eprintln!("统计扫描：{stats:?}（{chars} 字符）");
    assert!(stats.as_secs_f64() < 10.0, "统计超时：{stats:?}");

    let whole = book.to_text();
    let start = Instant::now();
    let trad = convert::to_traditional(&whole);
    let char_conv = start.elapsed();
    eprintln!("字级简→繁：{char_conv:?}");
    assert!(char_conv.as_secs_f64() < 5.0, "字级简繁超时：{char_conv:?}");

    let start = Instant::now();
    let _ = convert::to_traditional_phrased(&whole);
    let phrase_conv = start.elapsed();
    eprintln!("词组简→繁：{phrase_conv:?}");
    assert!(
        phrase_conv.as_secs_f64() < 10.0,
        "词组简繁超时：{phrase_conv:?}"
    );

    assert_eq!(trad.chars().count(), whole.chars().count());
    Ok(())
}
