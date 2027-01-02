//! 自造书稿，验证排版、结构和批处理结果，不依赖 Calibre。
use novel_genius_core::{
    automation::Plan,
    batch::{self, BatchJob},
    diff::UndoStack,
    document,
    epub::ExportOptions,
    epub_style::StyleOptions,
    heading::NumberStyle,
    model::OwnedBook,
    preset::{FormatOptions, Punctuation},
    rulelib::{RuleEntry, RuleLibrary},
};
use std::{fs, io::Read, path::Path};

fn book(src: &str) -> OwnedBook {
    OwnedBook::from_text(src, "样书", None, None).unwrap()
}

fn stable(plan: &Plan, b: &mut OwnedBook, expected: &str) {
    let before = b.clone();
    let changed = plan.apply(b).unwrap();
    assert_eq!(b.to_text(), expected);
    assert_eq!(before.chapters.len(), b.chapters.len());
    assert_eq!(
        changed,
        before
            .chapters
            .iter()
            .zip(&b.chapters)
            .filter(|(a, b)| a != b)
            .count()
    );
    let once = b.clone();
    assert_eq!(plan.apply(b).unwrap(), 0);
    assert_eq!(*b, once);
}

#[test]
fn defaults_serde_and_atomic_failure() {
    let mut b = book("第1章 题  名  \n甲 #28783;  \n第2章\n乙");
    let original = b.clone();
    let default: Plan = serde_json::from_str("{}").unwrap();
    assert_eq!(default, Plan::default());
    assert_eq!(default.apply(&mut b).unwrap(), 0);
    assert_eq!(b, original);
    assert!(serde_json::from_str::<Plan>(r#"{"join_after":-1}"#).is_err());
    assert!(serde_json::from_str::<Plan>(r#"{"punctuation":"bad"}"#).is_err());
    let plan = Plan {
        punctuation: Punctuation::Ascii,
        numbers: Some(NumberStyle::Chinese),
        indent: Some("\t".into()),
        normalize_dash: true,
        normalize_ellipsis: true,
        blank_lines: Some(1),
        paragraph_blank_lines: Some(0),
        ..Plan::standard()
    };
    assert_eq!(
        serde_json::from_str::<Plan>(&serde_json::to_string(&plan).unwrap()).unwrap(),
        plan
    );
    for invalid in [
        Plan {
            indent: Some("\n".into()),
            ..plan.clone()
        },
        Plan {
            indent: Some("　".repeat(33)),
            ..plan.clone()
        },
        Plan {
            join_after: Some(0),
            ..Plan::standard()
        },
        Plan {
            join_after: Some(40),
            ..plan.clone()
        },
        Plan {
            blank_lines: Some(usize::MAX),
            ..plan.clone()
        },
        Plan {
            paragraph_blank_lines: Some(17),
            ..plan.clone()
        },
    ] {
        assert!(invalid.apply(&mut b).is_err());
        assert_eq!(b, original);
    }
    // 后章失败也不提交已整理的前章。
    b.chapters[1].body.push_str("\r丙");
    let before = b.clone();
    assert!(plan.apply(&mut b).is_err());
    assert_eq!(b, before);
}

#[test]
fn formatted_entities_keep_original_offsets_and_headings() {
    let src = "甲 #28783; ＆＃28783； 乙  \r\n第 2 章 安 娜!\r\n附录甲 乙\r\n甲乙丙丁\r\n第 3 章 再 见\r\n安·娜 京—沪 甲-乙 甲/乙 甲*乙 #28783;\r\nhttp://a.b?q=1#28783; &#9; &#55296; 3.14 Hello!";
    let opts = FormatOptions {
        decode_han: true,
        trim_trailing: true,
        compact_han: true,
        restore_mask: true,
        punctuation: Punctuation::Chinese,
        join_after: Some(3),
        indent: Some("　"),
        ..Default::default()
    };
    let preview = opts.preview(src).unwrap();
    assert_eq!(preview.text(), "　甲灯灯乙\r\n第 2 章 安 娜!\r\n附录甲 乙\r\n　甲乙丙丁\r\n第 3 章 再 见\r\n　安·娜京—沪甲-乙甲/乙甲乙灯\r\n　http://a.b?q=1#28783; &#9; &#55296; 3.14 Hello!");
    let mut undo = UndoStack::new();
    let out = preview.confirm_apply(src, &mut undo).unwrap();
    assert!(opts.preview(&out).unwrap().edits().is_empty());
    assert_eq!(undo.undo(&out).unwrap().unwrap(), src);
}

#[test]
fn manual_boundaries_and_unrecognized_physical_headings_survive() {
    let mut b = book("第1章 起  点!  \n甲 #28783;\n手 动!\n乙 丙\n第2章 终\n丁");
    let cut = b.chapters[0].body.find("手 动!").unwrap();
    b.split_at(0, cut).unwrap();
    let plan = Plan {
        indent: Some("　".into()),
        punctuation: Punctuation::Chinese,
        join_after: Some(1),
        ..Plan::standard()
    };
    // 默认拆分保留切点行在新章正文中（P0-01）：非标题行不再被吸进标题，
    // 作为正文参与排版；手工边界与全部文字保留。
    stable(
        &plan,
        &mut b,
        "第1章 起  点!  \n　甲灯\n　手动！\n　乙丙\n第2章 终\n　丁",
    );
    assert_eq!(b.chapters[1].title, "第1章 起  点!（续）");
    assert_eq!(b.chapters[1].heading, None);
    let mut segments = OwnedBook::split_by_length("甲乙丙丁\n戊己庚辛\n", "书", None, 5).unwrap();
    stable(&plan, &mut segments, "　甲乙丙丁\n　戊己庚辛\n");
    assert_eq!(segments.chapters.len(), 2);
    assert!(segments.chapters.iter().all(|c| c.heading.is_none()));
}

#[test]
fn numbers_and_spacing_handle_empty_preface_and_consecutive_titles() {
    let mut b = book("\n　\n第 032 章  起\n \n\n甲  \n\t\n\n乙\n第33章 承\n第34章 转\n\n第35章 末");
    let mut plan = Plan {
        numbers: Some(NumberStyle::Chinese),
        blank_lines: Some(1),
        paragraph_blank_lines: Some(2),
        indent: Some("\t".into()),
        ..Plan::standard()
    };
    stable(
        &plan,
        &mut b,
        "第三十二章 起\n\n\t甲\n\n\n\t乙\n\n第三十三章 承\n\n第三十四章 转\n\n第三十五章 末",
    );
    assert_eq!(b.chapters[0].heading, None);
    assert!(b.chapters[0].body.is_empty());
    assert_eq!(b.chapters[1].title, "第三十二章 起");
    assert_eq!(b.chapters.last().unwrap().body, "");
    plan.numbers = Some(NumberStyle::FullWidth);
    plan.blank_lines = Some(0);
    plan.paragraph_blank_lines = Some(0);
    stable(
        &plan,
        &mut b,
        "第３２章 起\n\t甲\n\t乙\n第３３章 承\n第３４章 转\n第３５章 末",
    );
}

#[test]
fn ascii_conversion_uses_sentence_boundaries() {
    let mut b = book("甲。ABC\n乙。3.14\n丙。”再见。");
    let plan = Plan {
        punctuation: Punctuation::Ascii,
        split_sentences: true,
        ..Plan::default()
    };
    stable(&plan, &mut b, "甲.\nABC\n乙.\n3.14\n丙.”\n再见.");
}

#[test]
fn quotes_symbols_and_join_are_stable() {
    let plan = Plan {
        normalize_ellipsis: true,
        normalize_dash: true,
        split_sentences: true,
        join_after: Some(3),
        indent: Some("".into()),
        punctuation: Punctuation::Chinese,
        ..Plan::standard()
    };
    let mut b = book("第1章 甲...乙\n甲乙丙丁  \n戊\n 己。\n\n“甲乙丙丁\n戊。”再见。\n　等...等--等…京—沪 3.14 A--B https://a.b/...--q\n甲乙丙丁\n\n戊");
    stable(&plan, &mut b, "第1章 甲...乙\n甲乙丙丁戊己。\n\n“甲乙丙丁\n戊。”\n再见。\n等……等——等……京—沪 3.14 A--B https://a.b/...--q\n甲乙丙丁\n\n戊");
}

fn job(dir: &Path, src: &str) -> BatchJob {
    let path = dir.join("样书.txt");
    fs::write(&path, src).unwrap();
    BatchJob {
        inputs: vec![path],
        rules: RuleLibrary::default(),
        out_dir: dir.join("out"),
        formats: vec![],
        export_epub: true,
    }
}

#[test]
fn batch_matches_single_book_and_uses_selected_epub_style() {
    let tmp = tempfile::tempdir().unwrap();
    let src = "第032章 起\n甲 #28783;广告  \n保留\n第33章 终\n乙 丙";
    let mut job = job(tmp.path(), src);
    job.rules.literals.push("保留".into()); // 未授权清单不能生效
    job.rules.rules.push(RuleEntry {
        id: novel_genius_core::rulelib::fresh_rule_id(),
        name: "字词".into(),
        pattern: "广告".into(),
        replacement: Some(" 亮".into()),
        enabled: true,
        legacy: false,
        group: String::new(),
    });
    let plan = Plan {
        blank_lines: Some(1),
        numbers: Some(NumberStyle::Chinese),
        ..Plan::standard()
    };
    let opts = ExportOptions {
        style: StyleOptions::webnovel(),
        ..ExportOptions::epub3_default()
    };
    let mut seen = Vec::new();
    let reports = batch::run_with_plan(&job, None, &plan, &opts, |i, n, _| seen.push((i, n)));
    assert_eq!(seen, [(0, 1)]);
    assert!(reports[0].ok, "{}", reports[0].message);
    assert_eq!(reports[0].chapters, 2);
    assert_eq!(fs::read_to_string(&job.inputs[0]).unwrap(), src);
    let (pipe, errors) = job.rules.to_pipeline();
    assert!(errors.is_empty());
    let preview = pipe.preview(src).unwrap();
    let mut single = document::apply_stages(&book(src), &preview.stages()).unwrap();
    plan.apply(&mut single).unwrap();
    assert_eq!(
        single.to_text(),
        "第三十二章 起\n\n甲灯亮\n保留\n\n第三十三章 终\n\n乙丙"
    );
    let file = fs::File::open(job.out_dir.join("样书/book.epub")).unwrap();
    let mut zip = zip::ZipArchive::new(file).unwrap();
    let mut entry = |name: &str| {
        let mut text = String::new();
        zip.by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    };
    assert_eq!(entry("OEBPS/style.css"), opts.style.css());
    assert!(entry("OEBPS/nav.xhtml").contains("第三十二章 起"));
    for (i, c) in single.chapters.iter().enumerate() {
        let html = entry(&format!("OEBPS/chapter{i}.html"));
        let page = roxmltree::Document::parse_with_options(
            &html,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap();
        let paras: Vec<_> = page
            .descendants()
            .filter(|n| n.has_tag_name("p"))
            .map(|n| n.text().unwrap_or(""))
            .collect();
        assert!(paras.into_iter().eq(c.body.lines()));
    }
}

#[test]
fn batch_rejects_cross_boundary_rule_and_invalid_plan_before_export() {
    let tmp = tempfile::tempdir().unwrap();
    let mut job = job(tmp.path(), "第1章\n甲\n第2章\n乙");
    job.rules.literals.push("甲\n第2章".into());
    job.rules.literals_enabled = true;
    let reports = batch::run(&job, None, |_, _, _| {});
    assert!(!reports[0].ok);
    assert!(!job.out_dir.exists());
    job.rules.literals_enabled = false;
    let invalid = Plan {
        indent: Some("x".into()),
        ..Plan::standard()
    };
    let reports = batch::run_with_plan(
        &job,
        None,
        &invalid,
        &ExportOptions::default(),
        |_, _, _| {},
    );
    assert!(!reports[0].ok);
    assert!(!job.out_dir.exists());
}

#[test]
fn plan_convert_traditional_and_simplified_roundtrip() {
    use novel_genius_core::convert::Variant;
    let mut b = book("第1章 风起云涌\n灯火阑珊。\n");
    let plan = Plan {
        convert: Some(Variant::Traditional),
        ..Plan::default()
    };
    let n = plan.apply(&mut b).unwrap();
    assert!(n >= 1);
    // “风起云涌”在标题，“灯火阑珊”在正文，二者都应转换。
    assert!(b.chapters[0].title.contains("風起雲湧"));
    assert!(b.chapters[0].body.contains("燈火闌珊"));
    // 反向还原。
    let back = Plan {
        convert: Some(Variant::Simplified),
        ..Plan::default()
    };
    back.apply(&mut b).unwrap();
    assert!(b.chapters[0].title.contains("风起云涌"));
    assert!(b.chapters[0].body.contains("灯火阑珊"));
    // 默认不转换。
    let mut c = book("第1章 风起云涌\n甲\n");
    assert_eq!(Plan::default().apply(&mut c).unwrap(), 0);
    assert!(c.chapters[0].title.contains("风起云涌"));
}

#[test]
fn plan_convert_phrases_opt_in() {
    use novel_genius_core::convert::Variant;
    let src = "第1章 头发\n他的头发很长，皇后走进山谷，饼干干燥。\n";
    // 默认字级：头发→頭發（取错义），皇后→皇後。
    let mut b = book(src);
    Plan {
        convert: Some(Variant::Traditional),
        ..Plan::default()
    }
    .apply(&mut b)
    .unwrap();
    assert!(b.chapters[0].body.contains("頭發"));
    assert!(b.chapters[0].body.contains("皇後"));
    // 开启词组消歧：纠正高频词。
    let mut b = book(src);
    Plan {
        convert: Some(Variant::Traditional),
        convert_phrases: true,
        ..Plan::default()
    }
    .apply(&mut b)
    .unwrap();
    let body = &b.chapters[0].body;
    assert!(body.contains("頭髮"));
    assert!(body.contains("皇后"));
    assert!(body.contains("山谷"));
    assert!(body.contains("餅乾"));
    assert!(!body.contains("頭發"));
    // 关闭时与字级字节级一致（向后兼容）。
    let mut a = book(src);
    let mut c = book(src);
    Plan {
        convert: Some(Variant::Traditional),
        convert_phrases: false,
        ..Plan::default()
    }
    .apply(&mut a)
    .unwrap();
    Plan {
        convert: Some(Variant::Traditional),
        ..Plan::default()
    }
    .apply(&mut c)
    .unwrap();
    assert_eq!(a.to_text(), c.to_text());
    // 繁→简不受词组开关影响（多对一无歧义）：开启与关闭输出字节级一致。
    let trad_src = "第1章 頭髮\n他的頭髮很長，皇后走進山谷。\n";
    let mut t1 = book(trad_src);
    let mut t2 = book(trad_src);
    Plan {
        convert: Some(Variant::Simplified),
        convert_phrases: true,
        ..Plan::default()
    }
    .apply(&mut t1)
    .unwrap();
    Plan {
        convert: Some(Variant::Simplified),
        convert_phrases: false,
        ..Plan::default()
    }
    .apply(&mut t2)
    .unwrap();
    assert_eq!(t1.to_text(), t2.to_text());
    assert!(t1.chapters[0].body.contains("皇后"));
}

#[test]
fn plan_presets_differ_conservatively() {
    use novel_genius_core::automation::{auto_plan, conservative_plan, preset_plan, webnovel_plan};
    let smart = auto_plan();
    let conservative = conservative_plan();
    let webnovel = webnovel_plan();
    // 保守：不改缩进/不续行/不重编号，但修标点与标题间距、按章号重排。
    assert!(conservative.indent.is_none());
    assert!(!conservative.detect_wrap);
    assert!(conservative.reorder);
    assert!(conservative.normalize_quotes);
    assert!(conservative.numbers.is_some());
    // 智能：含缩进与续行。
    assert!(smart.indent.is_some());
    assert!(smart.detect_wrap);
    // 网文精校：智能基础上加屏蔽码还原与句号分段。
    assert!(webnovel.restore_mask);
    assert!(webnovel.split_sentences);
    assert!(webnovel.detect_wrap);
    // 命名映射。
    assert!(preset_plan("智能整理").is_some());
    assert!(preset_plan("保守整理").is_some());
    assert!(preset_plan("网文精校").is_some());
    assert!(preset_plan("Kindle成书").is_some());
    assert!(preset_plan("不存在").is_none());
    // 预设均通过校验。
    for p in [smart, conservative, webnovel] {
        assert!(p.validate().is_ok());
    }
}
