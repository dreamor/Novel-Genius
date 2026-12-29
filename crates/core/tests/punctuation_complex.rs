//! 复杂组合标点实际样本回归（报告 §8.1/第四阶段「中文标点及复杂校对规则扩充」）。
//!
//! 覆盖：省略号变体（单个 …/3 个以上/点号混用）、破折号变体（单个 —/――/混用/--）、
//! 点号叠用（。！/，。/。：等）；标准写法（……/——/？！/！？）与英文语境豁免。
//! 审计只提示不改写；规范化 synergy 用 FormatOptions 预览验证。

use novel_genius_core::preset::format::FormatOptions;
use novel_genius_core::review::{audit_fixes, quick_audit};

fn irreg(text: &str) -> usize {
    quick_audit(text)
        .iter()
        .find(|f| f.label == "不规则标点")
        .expect("18 类审计须含不规则标点")
        .count
}

#[test]
fn standard_and_english_samples_not_flagged() {
    for s in [
        "甲说：“你好。”然后走了。",
        "他等了很久……终于来了。",
        "这是——唯一的办法。",
        "什么？！他居然走了。",
        "真的！？太好了。",
        "价格是3.14元。",
        "well-known fact",
        "He paused… then left.",
        "Visit http://example.com/a.b for info.",
        "甲·乙是人名间隔符。",
        "甲-乙是连接号写法。",
        "第1章 起",
    ] {
        assert_eq!(irreg(s), 0, "误报：{s}");
    }
}

#[test]
fn ellipsis_variants_flagged_once_per_run() {
    for s in [
        "他等了好久…终于来了。",
        "他等了好久………终于来了。",
        "甲…。乙",
        "甲.…乙",
        "甲...乙",
        "甲．．．乙",
    ] {
        assert_eq!(irreg(s), 1, "漏报：{s}");
    }
    // 同 line 两个独立 run 按段计 2。
    assert_eq!(irreg("甲…乙…丙"), 2);
}

#[test]
fn dash_variants_flagged_once_per_run() {
    for s in [
        "这是—唯一的办法。",
        "这是――唯一的办法。",
        "这是—－唯一的办法。",
        "甲--乙",
        "甲─乙",
    ] {
        assert_eq!(irreg(s), 1, "漏报：{s}");
    }
    assert_eq!(irreg("甲—乙—丙"), 2);
}

#[test]
fn terminal_stacking_flagged_but_expressive_pairs_exempt() {
    for s in ["甲。！乙", "甲！。乙", "甲，。乙", "甲。：乙", "甲：，乙"] {
        assert_eq!(irreg(s), 1, "漏报：{s}");
    }
    // 同字符连续重复仍由原规则计数。
    assert_eq!(irreg("甲！！乙"), 1);
    assert_eq!(irreg("甲。。乙"), 1);
}

#[test]
fn audit_label_set_unchanged_and_fix_suggested() {
    let findings = quick_audit("甲...乙\n");
    assert_eq!(findings.len(), 18);
    let f = findings.iter().find(|f| f.label == "不规则标点").unwrap();
    assert!(f.count > 0 && !f.samples.is_empty());
    let fixes = audit_fixes(&findings);
    assert!(fixes.iter().any(|x| x.label == "不规则标点"));
}

#[test]
fn normalization_resolves_dot_and_dash_variants() {
    let opts = FormatOptions {
        normalize_ellipsis: true,
        normalize_dash: true,
        ..Default::default()
    };
    let p = opts.preview("甲...乙\n丙－－丁\n").unwrap();
    let fixed = p.text();
    assert!(fixed.contains("甲……乙"));
    assert!(fixed.contains("丙——丁"));
    assert_eq!(irreg(fixed), 0);
    // 单个 — 与 ―― 不在规范化字符集内：审计仍提示，交由人工复核（保守）。
    assert_eq!(irreg("甲—乙"), 1);
    assert_eq!(irreg("甲――乙"), 1);
}
