//! 性能验收回归：仅在提供实书样本后显式运行（release 下计时最有意义）。
//! cargo test --release -p novel-genius-core --test perf -- --ignored --nocapture
//! 环境变量 NOVEL_GENIUS_REFERENCE_TXT 指向本地 UTF-8/可解码书稿；只读，不写文件、不输出原文。
//! 上限刻意宽松（debug 亦可通过）；release 实测远小于此（见 docs/history/engineering-plan.md §4.5）。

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
            id: novel_genius_core::rulelib::fresh_rule_id(),
            name: format!("{name}{i}"),
            pattern: (*pattern).to_owned(),
            replacement: repl.map(|s| (*s).to_owned()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
    }
    lib
}

#[test]
#[ignore = "需要 NOVEL_GENIUS_REFERENCE_TXT 实书样本（release 下运行）"]
fn real_book_within_generous_budget() -> Result<(), Box<dyn std::error::Error>> {
    // 缺环境变量时打印说明后跳过，与其他 ignored 用例一致，不 expect 崩溃。
    let path = match env::var_os("NOVEL_GENIUS_REFERENCE_TXT") {
        Some(p) => p,
        None => {
            eprintln!("跳过：未设置 NOVEL_GENIUS_REFERENCE_TXT");
            return Ok(());
        }
    };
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

/// 合成小说：n 章，每章约 chars_per_chapter 字（含空格/实体/省略号，触发排版）。
fn synthetic(n_chapters: usize, chars_per_chapter: usize) -> String {
    let sentence = "他走进房间，看见桌上放着一封信。  窗外下着雨，#28783; 光透过玻璃照进来……\n";
    let per = sentence.chars().count();
    let reps = (chars_per_chapter / per).max(1);
    let mut s = String::with_capacity(n_chapters * chars_per_chapter * 3);
    for i in 1..=n_chapters {
        s.push_str(&format!("第{i}章 标题{i}\n"));
        for _ in 0..reps {
            s.push_str(sentence);
        }
    }
    s
}

/// 合成大书基准：分章逐字保真 + 自动整理 + 告警分析计时。上限刻意宽松（debug 可过）。
fn run_synthetic(label: &str, target_mb: usize) {
    let chars = target_mb * 1_000_000 / 3;
    let per_chapter = 3000;
    let n = chars / per_chapter;
    let text = synthetic(n, per_chapter);
    eprintln!("{label}: {} 章 · {:.1} MB", n, text.len() as f64 / 1e6);

    let start = Instant::now();
    let book = OwnedBook::from_text(&text, "合成书", None, None).unwrap();
    let split = start.elapsed();
    eprintln!("分章：{split:?}");
    assert_eq!(book.chapters.len(), n);
    assert_eq!(book.to_text(), text, "分章丢字");

    let start = Instant::now();
    let outcome = Workflow::new(&automation::auto_plan(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(book.clone())
        .unwrap();
    let organize = start.elapsed();
    eprintln!("自动整理：{organize:?}");
    assert!(outcome.report.after.chapters >= n);

    let start = Instant::now();
    let _ = heading::analyze(&outcome.book);
    let analyze = start.elapsed();
    eprintln!("告警分析：{analyze:?}");

    assert!(split.as_secs() < 120, "分章超时：{split:?}");
    assert!(organize.as_secs() < 600, "整理超时：{organize:?}");
    assert!(analyze.as_secs() < 120, "告警分析超时：{analyze:?}");
}

#[test]
#[ignore = "合成大书基准：cargo test --release -p novel-genius-core --test perf -- --ignored --nocapture"]
fn synthetic_10mb() {
    run_synthetic("10MB", 10);
}

#[test]
#[ignore = "合成大书基准：cargo test --release -p novel-genius-core --test perf -- --ignored --nocapture"]
fn synthetic_30mb() {
    run_synthetic("30MB", 30);
}

#[test]
#[ignore = "合成大书基准：cargo test --release -p novel-genius-core --test perf -- --ignored --nocapture"]
fn synthetic_100mb() {
    run_synthetic("100MB", 100);
}
