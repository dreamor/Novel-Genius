//! 直引号→弯引号规范化（txtFormat 第 3/11 项标点相关）：保守配对、例外与幂等。
use novel_genius_core::{
    automation::Plan,
    model::OwnedBook,
    preset::{FormatOptions, Punctuation},
};

fn book(src: &str) -> OwnedBook {
    OwnedBook::from_text(src, "样书", None, None).unwrap()
}

fn quotes_plan() -> Plan {
    Plan {
        normalize_quotes: true,
        ..Plan::default()
    }
}

/// 应用一次得到期望文本，再应用一次变更必须为 0（幂等）。
fn stable(plan: &Plan, b: &mut OwnedBook, expected: &str) {
    assert!(plan.apply(b).unwrap() > 0);
    assert_eq!(b.to_text(), expected);
    let once = b.clone();
    assert_eq!(plan.apply(b).unwrap(), 0);
    assert_eq!(*b, once);
}

#[test]
fn paired_double_quotes_alternate_and_heading_survives() {
    let mut b = book("第1章 \"题\"\n甲说\"你好\"啊\n\"甲\"乙\"丙\"丁");
    stable(
        &quotes_plan(),
        &mut b,
        "第1章 \"题\"\n甲说“你好”啊\n“甲”乙“丙”丁",
    );
}

#[test]
fn unpaired_odd_and_cross_line_quotes_are_untouched() {
    // 行内落单、奇数个（无法判定哪一处落单，整行保守不动）、跨行不配对。
    let src = "第1章 题\n甲\"乙\n\"丙\n丁\"戊\"己\"庚";
    let mut b = book(src);
    assert_eq!(quotes_plan().apply(&mut b).unwrap(), 0);
    assert_eq!(b.to_text(), src);
}

#[test]
fn single_quotes_need_cjk_neighbor_and_skip_english() {
    let mut b =
        book("第1章 题\n甲'乙'丙\nsay 'hello' now\ndon't it's 'em\n甲说'好'的\n甲\"他说'好'吧\"对");
    stable(
        &quotes_plan(),
        &mut b,
        "第1章 题\n甲‘乙’丙\nsay 'hello' now\ndon't it's 'em\n甲说‘好’的\n甲“他说‘好’吧”对",
    );
}

#[test]
fn url_and_word_internal_quotes_are_untouched() {
    let mut b = book("第1章 题\n看 http://a.b/\"q\" 甲\"乙\"丙 A\"B ok");
    stable(
        &quotes_plan(),
        &mut b,
        "第1章 题\n看 http://a.b/\"q\" 甲“乙”丙 A\"B ok",
    );
}

#[test]
fn combines_with_chinese_punctuation_and_sentence_split() {
    let plan = Plan {
        normalize_quotes: true,
        punctuation: Punctuation::Chinese,
        split_sentences: true,
        ..Plan::default()
    };
    let mut b = book("第1章 题\n甲说\"好!\"停.乙说\"好。\"再见。");
    stable(
        &plan,
        &mut b,
        "第1章 题\n甲说“好！”停。\n乙说“好。”\n再见。",
    );
}

#[test]
fn protected_title_lines_skip_conversion_in_preview() {
    let opts = FormatOptions {
        normalize_quotes: true,
        ..Default::default()
    };
    let src = "第1章 \"甲\"\n乙\"丙\"丁\n序章 \"戊\"\n己\"庚\"辛";
    let p = opts.preview(src).unwrap();
    assert_eq!(p.text(), "第1章 \"甲\"\n乙“丙”丁\n序章 \"戊\"\n己“庚”辛");
    assert!(opts.preview(p.text()).unwrap().edits().is_empty());
}

#[test]
fn old_plan_json_defaults_to_off_and_roundtrips() {
    let old: Plan =
        serde_json::from_str(r#"{"trim_trailing":true,"punctuation":"Chinese"}"#).unwrap();
    assert!(!old.normalize_quotes);
    assert_eq!(
        old,
        Plan {
            trim_trailing: true,
            punctuation: Punctuation::Chinese,
            ..Plan::default()
        }
    );
    // 旧方案不含本开关：直引号原样保留。
    let mut b = book("第1章 题\n甲\"乙\"丙");
    assert_eq!(old.apply(&mut b).unwrap(), 0);
    assert_eq!(b.to_text(), "第1章 题\n甲\"乙\"丙");
    let plan = quotes_plan();
    assert_eq!(
        serde_json::from_str::<Plan>(&serde_json::to_string(&plan).unwrap()).unwrap(),
        plan
    );
}

#[test]
fn default_and_standard_plans_leave_quotes_alone() {
    let src = "第1章 题\n甲\"乙\"丙\n甲'乙'丙";
    for plan in [Plan::default(), Plan::standard()] {
        let mut b = book(src);
        assert_eq!(plan.apply(&mut b).unwrap(), 0);
        assert_eq!(b.to_text(), src);
    }
}
