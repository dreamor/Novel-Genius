//! 性能验收 harness（只读计时，不写任何文件）。
//!
//! 用法：`cargo run --release --example perf_harness -- [书稿.txt]`
//! 缺省读 `NOVEL_GENIUS_REFERENCE_TXT`，再缺省用自造样本。
//! 分别计时：20 规则 + auto_plan 整理、全书统计扫描（对应桌面 refresh）、
//! 字级简繁、词组简繁。release 下运行；debug 显著更慢，报告中注明。
use novel_genius_core::{
    automation, convert, heading,
    model::OwnedBook,
    rulelib::{RuleEntry, RuleLibrary},
    text::{decode_strict, normalize_to_lf},
    workflow::Workflow,
};
use std::{env, fs, time::Instant};

/// 20 条代表性规则（替换/删除/审阅混合），全部启用。
fn twenty_rules() -> RuleLibrary {
    let specs: &[(&str, &str, Option<&str>)] = &[
        ("网址", r"https?://\S+", Some("")),
        ("邮箱", r"[\w.]+@[\w.]+", Some("")),
        ("求票", r"求月票|求推荐|求收藏", Some("")),
        ("未完提示", r"本章未完", Some("")),
        ("下一页", r"点击下一页", Some("")),
        ("继续阅读", r"继续阅读", Some("")),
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

/// 复现桌面 refresh 的全书统计扫描（只读）。
fn stats_pass(book: &OwnedBook) -> (usize, usize, usize, usize) {
    let issues = heading::analyze(book);
    let dups = heading::duplicate_exact(book);
    let (mut chars, mut han, mut lines) = (0usize, 0usize, 0usize);
    for c in &book.chapters {
        for s in [c.heading.as_deref().unwrap_or_default(), &c.body] {
            lines += s.lines().count();
            for ch in s.chars() {
                chars += 1;
                han += usize::from(matches!(ch, '\u{4e00}'..='\u{9fff}'));
            }
        }
    }
    (issues.len() + dups.len(), chars, han, lines)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .or_else(|| env::var_os("NOVEL_GENIUS_REFERENCE_TXT").map(std::path::PathBuf::from));
    let input = match &path {
        Some(file) => decode_strict(&fs::read(file)?)?.0,
        None => "第1章 起\n甲 乙 丙。\n第2章 承\n丁 戊。\n".repeat(2000),
    };
    let text = normalize_to_lf(&input);
    let book = OwnedBook::from_text(&text, "性能样书", None, None)?;
    let body_chars: usize = book
        .chapters
        .iter()
        .flat_map(|c| c.body.chars())
        .filter(|c| !c.is_whitespace())
        .count();
    println!(
        "输入：{}（{} 章，非空白正文 {} 字）",
        path.map(|p| p.display().to_string())
            .unwrap_or_else(|| "自造样本".into()),
        book.chapters.len(),
        body_chars
    );

    // 1. 20 规则 + auto_plan 整理（不含简繁）。
    let lib = twenty_rules();
    let plan = automation::auto_plan();
    let start = Instant::now();
    let flow = Workflow::new(&plan, &lib, Vec::new())?;
    let outcome = flow.run(book.clone())?;
    println!(
        "整理（20 规则 + auto_plan）：{:?}，变更 {} 章，告警 {}",
        start.elapsed(),
        outcome.report.formatting.changed,
        outcome
            .report
            .after
            .issues
            .values()
            .map(Vec::len)
            .sum::<usize>()
    );

    // 2. 全书统计扫描（对应桌面 refresh 的同步重负载）。
    let start = Instant::now();
    let (issues, chars, han, lines) = stats_pass(&book);
    println!(
        "统计扫描：{:?}（{issues} 告警/重复，{chars} 字符，{han} 汉字，{lines} 行）",
        start.elapsed()
    );

    // 3. 字级简→繁（全书正文）。
    let whole = book.to_text();
    let start = Instant::now();
    let trad = convert::to_traditional(&whole);
    println!(
        "字级简→繁：{:?}（{} 字）",
        start.elapsed(),
        trad.chars().count()
    );

    // 4. 词组简→繁（全书正文）。
    let start = Instant::now();
    let phrased = convert::to_traditional_phrased(&whole);
    println!(
        "词组简→繁：{:?}（与字级差异 {} 字）",
        start.elapsed(),
        trad.chars()
            .zip(phrased.chars())
            .filter(|(a, b)| a != b)
            .count()
    );

    // 5. 仅 auto_plan（无规则）整理，隔离规则开销。
    let start = Instant::now();
    let flow = Workflow::new(&plan, &RuleLibrary::default(), Vec::new())?;
    let outcome = flow.run(book)?;
    println!(
        "仅 auto_plan（无规则）：{:?}，变更 {} 章",
        start.elapsed(),
        outcome.report.formatting.changed
    );

    println!("完成（只读计时，未写入任何文件）");
    Ok(())
}
