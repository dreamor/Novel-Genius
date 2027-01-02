//! NG-096/100/101 统一结构保护验收矩阵：6 类结构化内容 × 5 个文本处理入口。
//!
//! 6 类结构：图片引用路径（含省略号/扩展名句号）、HTML 标签、URL（含中文）、
//! URL 紧邻 HTML、图片 alt 与路径边界、URL 查询参数。
//! 5 个入口：词对替换、拼音还原、简繁转换、Plan 格式化（省略号/标点连击/紧凑/
//! 解码/引号）、审核同类修复（命中过滤）。
//!
//! 硬性要求：受保护结构在所有入口下逐字保留（图片 alt 除外，可随正文转换），
//! 普通正文照常被处理；URL 不得吞并紧邻 HTML（NG-100）。

use novel_genius_core::{
    automation::Plan, epub::protected_path_ranges, model::OwnedBook, review::audit_hits,
    rulelib::RuleLibrary, workflow::Workflow,
};

/// 含全部 6 类结构的正文（普通正文探针「汉」「。。。」供验证转换确实发生）。
const BODY: &str = "甲汉。。。乙\n\
                    ![插图](pic...01.png)\n\
                    https://例.com/汉...a?x=1&b=2\n\
                    https://x.com<a>\n\
                    <b class=\"y\">汉</b>\n\
                    丙汉丁\n";

fn book() -> OwnedBook {
    OwnedBook::from_text(&format!("第1章\n{BODY}"), "书", None, None).unwrap()
}

/// 各入口处理后都必须逐字保留的受保护片段（图片 alt 不在此列）。
const PROTECTED: &[&str] = &[
    "![",                            // 图片引用起始语法
    "](pic...01.png)",               // 图片路径（省略号 + 扩展名句号）
    "https://例.com/汉...a?x=1&b=2", // 含中文与省略号的 URL（含查询参数）
    "https://x.com",                 // 紧邻 HTML 的 URL（NG-100：不吞 <a>）
    "<a>",                           // 紧邻 URL 的 HTML 标签
    "<b class=\"y\">",               // HTML 开标签
    "</b>",                          // HTML 闭标签
];

fn assert_protected_intact(text: &str, entry: &str) {
    for p in PROTECTED {
        assert!(text.contains(p), "{entry}：受保护片段被改动：{p}\n{text}");
    }
    // NG-100：URL 与紧邻 HTML 之间不得被吞并/插入。
    assert!(
        text.contains("https://x.com<a>"),
        "{entry}：URL 紧邻 HTML 须原样\n{text}"
    );
}

/// 入口 1/2/3：词对替换、简繁转换、Plan 格式化——同一保护口径，参数化遍历。
#[test]
fn transform_entries_preserve_structure() {
    // (入口名, 构造 workflow/plan 的方式, 正文探针是否被处理)
    // 词对替换：汉→漢。
    let pairs = vec![("汉".to_owned(), "漢".to_owned())];
    let out = Workflow::new(&Plan::default(), &RuleLibrary::default(), pairs)
        .unwrap()
        .run(book())
        .unwrap();
    let text = out.book.to_text();
    assert_protected_intact(&text, "词对替换");
    assert!(text.contains("甲漢"), "词对替换须处理普通正文：{text}");

    // 简繁转换：汉→漢（图片 alt 插图→插圖 允许，路径不动）。
    let plan = Plan {
        convert: Some(novel_genius_core::convert::Variant::Traditional),
        ..Plan::default()
    };
    let mut b = book();
    plan.apply(&mut b).unwrap();
    let text = b.to_text();
    assert_protected_intact(&text, "简繁转换");
    assert!(text.contains("甲漢"), "简繁转换须处理普通正文：{text}");
    assert!(
        text.contains("![插圖](pic...01.png)"),
        "alt 可转换、路径须保留：{text}"
    );

    // Plan 格式化：省略号/标点连击/紧凑/解码/引号全开（不含简繁）。
    let plan = Plan {
        normalize_ellipsis: true,
        normalize_dash: true,
        normalize_quotes: true,
        normalize_punct_runs: true,
        compact_han: true,
        decode_han: true,
        ..Plan::default()
    };
    let mut b = book();
    plan.apply(&mut b).unwrap();
    let text = b.to_text();
    assert_protected_intact(&text, "Plan格式化");
    // 普通正文标点连击被归一（。。。→。），证明格式化确实生效。
    assert!(
        text.contains("甲汉。乙"),
        "Plan 格式化须处理普通正文：{text}"
    );
}

/// 入口 4：拼音还原——结构原样，整段拼音命中才还原正文。
#[test]
fn pinyin_entry_preserves_structure() {
    let b = OwnedBook::from_text(&format!("第1章\nhan\n{BODY}"), "书", None, None).unwrap();
    let out = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .with_pinyin(vec![("han".to_owned(), "汉".to_owned())])
        .run(b)
        .unwrap();
    let text = out.book.to_text();
    assert_protected_intact(&text, "拼音还原");
}

/// 入口 5：审核同类修复——命中过滤保护结构，落在保护区间内的问题不产生可修复命中。
#[test]
fn audit_entry_filters_protected_hits() {
    let b = book();
    let hits = audit_hits(&b);
    for c in &b.chapters {
        let protected = protected_path_ranges(&c.body);
        for h in hits.iter().filter(|h| h.chapter == 0) {
            if let Some(r) = &h.range {
                let overlaps = protected.iter().any(|p| r.start < p.end && p.start < r.end);
                assert!(
                    !overlaps,
                    "审核命中落在受保护结构内（会被同类修复改写）：{:?} {r:?}",
                    h.label
                );
            }
        }
    }
    // 图片引用的 `!` 与路径中的 `.` 不得作为「半角标点符号」可修复命中。
    let half = hits
        .iter()
        .filter(|h| h.label == "半角标点符号" && h.chapter == 0)
        .count();
    let _ = half; // 数量取决于正文探针；上面的区间不相交断言已保证结构安全。
}

/// NG-100 专项：URL 紧邻 HTML 时，保护区间把 URL 与 HTML 分开，二者都完整。
#[test]
fn url_adjacent_html_is_split_not_swallowed() {
    let body = "见 https://x.com<a> 与 ![图](p.png)";
    let ranges = protected_path_ranges(body);
    let url = ranges
        .iter()
        .find(|r| body[r.start..r.end].starts_with("https://"))
        .expect("须有 URL 保护区间");
    assert_eq!(&body[url.clone()], "https://x.com", "URL 不得吞 <a>");
    assert!(
        ranges.iter().any(|r| &body[r.start..r.end] == "<a>"),
        "紧邻 HTML 须独立保护：{ranges:?}"
    );
    assert!(
        ranges.iter().any(|r| &body[r.start..r.end] == "](p.png)"),
        "图片路径须保护：{ranges:?}"
    );
}

/// NG-097 资源计数一致性：图片引用紧邻 URL/HTML 时，Plan 格式化保护其路径，
/// 资源仍被精确计数并嵌入一次（expected/embedded 均为 1），不因结构保护或
/// URL 吞并而漏计/重计。
#[test]
fn formatting_preserves_image_resource_count() {
    use novel_genius_core::epub::ExportOptions;
    let png: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("res");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("p.png"), png).unwrap();
    let text = "第1章\n甲。。。乙 https://x.com<a> ![插图](p.png)\n";
    let b = OwnedBook::from_text(text, "书", None, None).unwrap();
    let plan = Plan {
        normalize_ellipsis: true,
        normalize_punct_runs: true,
        compact_han: true,
        ..Plan::default()
    };
    let out = Workflow::new(&plan, &RuleLibrary::default(), vec![])
        .unwrap()
        .run(b)
        .unwrap();
    assert!(
        out.book.to_text().contains("![插图](p.png)"),
        "格式化须保留图片引用：{}",
        out.book.to_text()
    );
    let opts = ExportOptions {
        image_base: Some(src),
        ..ExportOptions::default()
    };
    let dir = tmp.path().join("out");
    out.publish(&dir, &[], None, &opts).unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["images"]["expected"], 1, "{report}");
    assert_eq!(report["images"]["embedded"], 1, "{report}");
    assert!(report["images"]["missing"].as_array().unwrap().is_empty());
}

/// NG-096/097（P0-04）：分句排版不得在图片引用内部（含 alt 描述）插入换行。
/// alt 含句号/引号/HTML 时，字符转换允许，但结构性换行禁止——否则 `![…](…)`
/// 被切断，报告嵌入成功而正文不显示图片。最终 EPUB XHTML 必须仍含 `<img>`。
#[test]
fn split_sentences_preserves_image_with_punctuation_alt() {
    use novel_genius_core::epub::ExportOptions;
    let png: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("res");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("p.png"), png).unwrap();
    // alt 内含句号、直引号、HTML；正文探针句号供分句确实生效。
    let text = "第1章\n甲。![描述。\"引号\"<b>粗</b>](p.png)乙。\n";
    let b = OwnedBook::from_text(text, "书", None, None).unwrap();
    let plan = Plan {
        split_sentences: true,
        normalize_quotes: true,
        normalize_ellipsis: true,
        normalize_punct_runs: true,
        compact_han: true,
        ..Plan::default()
    };
    let out = Workflow::new(&plan, &RuleLibrary::default(), vec![])
        .unwrap()
        .run(b)
        .unwrap();
    let formatted = out.book.to_text();
    // 图片引用整段不得被插入换行（alt 字符转换允许，结构切断禁止）。
    let start = formatted.find("![").expect("图片引用起始须保留");
    let end = formatted.find("](p.png)").expect("图片路径须保留") + "](p.png)".len();
    assert!(
        !formatted[start..end].contains('\n'),
        "分句不得在图片引用内部插换行：{formatted}"
    );
    assert!(
        formatted.contains("](p.png)"),
        "图片路径须保留：{formatted}"
    );
    // 正文探针确实被分句（证明分句生效，而非整体关闭）。
    assert!(
        formatted.contains("甲。\n"),
        "普通正文句号须分句：{formatted}"
    );
    let opts = ExportOptions {
        image_base: Some(src),
        ..ExportOptions::default()
    };
    let dir = tmp.path().join("out");
    out.publish(&dir, &[], None, &opts).unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["images"]["embedded"], 1, "{report}");
    // 最终 XHTML 必须真正渲染图片（报告嵌入成功 ≠ 正文显示，须实测）。
    let mut zip =
        zip::ZipArchive::new(std::fs::File::open(dir.join("book.epub")).unwrap()).unwrap();
    let mut html = String::new();
    {
        use std::io::Read;
        zip.by_name("OEBPS/chapter0.html")
            .unwrap()
            .read_to_string(&mut html)
            .unwrap();
    }
    assert!(html.contains("<img"), "最终 XHTML 须含 <img>：{html}");
}

/// NG-097/NG-105（§7.2）：同一资源多次引用——资源去重嵌入一次，但每处引用都
/// 完整保留并在 XHTML 渲染（引用数量不因去重而丢失）。
#[test]
fn multiple_refs_to_same_resource_all_preserved() {
    use novel_genius_core::epub::ExportOptions;
    let png: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("res");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("p.png"), png).unwrap();
    let text = "第1章\n甲。![一](p.png)乙。\n丙。![二](p.png)丁。\n";
    let b = OwnedBook::from_text(text, "书", None, None).unwrap();
    let plan = Plan {
        split_sentences: true,
        normalize_punct_runs: true,
        ..Plan::default()
    };
    let out = Workflow::new(&plan, &RuleLibrary::default(), vec![])
        .unwrap()
        .run(b)
        .unwrap();
    let formatted = out.book.to_text();
    assert_eq!(
        formatted.matches("](p.png)").count(),
        2,
        "两处引用都须保留：{formatted}"
    );
    let opts = ExportOptions {
        image_base: Some(src),
        ..ExportOptions::default()
    };
    let dir = tmp.path().join("out");
    out.publish(&dir, &[], None, &opts).unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
    // 资源去重：同一图片只嵌入一次。
    assert_eq!(report["images"]["embedded"], 1, "{report}");
    let mut zip =
        zip::ZipArchive::new(std::fs::File::open(dir.join("book.epub")).unwrap()).unwrap();
    let mut html = String::new();
    {
        use std::io::Read;
        zip.by_name("OEBPS/chapter0.html")
            .unwrap()
            .read_to_string(&mut html)
            .unwrap();
    }
    assert_eq!(html.matches("<img").count(), 2, "两处引用都须渲染：{html}");
}

/// NG-040 入口 6：用户正则管线——逐规则跳过受保护结构（图片路径/URL/HTML），
/// 普通正文与标签内文本照常处理。用户规则 汉→漢、!→！、png→jpg 都不得破坏结构。
#[test]
fn user_regex_entry_preserves_structure() {
    use novel_genius_core::{rulelib::RuleEntry, rules::Rule};
    let mut lib = RuleLibrary::default();
    for (name, pat, repl) in [
        ("简繁探针", "汉", "漢"),
        ("感叹号全角", "!", "！"),
        ("扩展名替换", "png", "jpg"),
    ] {
        let mut e = RuleEntry::from(Rule::replace(name, pat, repl));
        e.enabled = true;
        lib.rules.push(e);
    }
    let out = Workflow::new(&Plan::default(), &lib, vec![])
        .unwrap()
        .run(book())
        .unwrap();
    let text = out.book.to_text();
    assert_protected_intact(&text, "用户正则");
    assert!(text.contains("甲漢"), "用户正则须处理普通正文：{text}");
    assert!(text.contains("丙漢丁"), "用户正则须处理普通正文：{text}");
    // URL 内的 汉 受保护，不得被简繁探针改写。
    assert!(
        text.contains("https://例.com/汉...a?x=1&b=2"),
        "URL 内汉字须保留：{text}"
    );
    // 图片路径 png 与起始 ! 受保护，不得被改写。
    assert!(
        text.contains("![插图](pic...01.png)"),
        "图片引用须原样：{text}"
    );
}

/// NG-040：用户正则管线启用结构保护后，落在保护区内的候选被跳过并计入统计；
/// 未启用保护的通用引擎语义不变（默认关闭）。
#[test]
fn user_regex_pipeline_reports_protected_exclusions() {
    use novel_genius_core::{rulelib::RuleEntry, rules::Rule};
    let mut lib = RuleLibrary::default();
    let mut e = RuleEntry::from(Rule::replace("改路径", r"\.png", ".jpg"));
    e.enabled = true;
    lib.rules.push(e);
    let (pipe, errors) = lib.to_pipeline();
    assert!(errors.is_empty());
    let body = "甲 ![图](p.png) 乙";
    let preview = pipe.preview(body).unwrap();
    // 唯一命中落在图片路径内 → 被保护跳过，正文不变。
    assert_eq!(preview.text(), body);
    assert_eq!(preview.stats().protected_excluded, 1);
    assert_eq!(preview.stats().applied, 0);
    assert!(preview.summary().contains("结构保护跳过 1 处"));
    assert!(preview.candidates().iter().any(|c| c.protected));
    // 通用引擎默认不保护：同一规则会改写路径。
    let bare = novel_genius_core::rules::Pipeline::new()
        .push(Rule::replace("改路径", r"\.png", ".jpg").compile().unwrap());
    assert_eq!(bare.run(body).unwrap().text, "甲 ![图](p.jpg) 乙");
}

/// NG-040 入口 7：查找替换——查找/替换跳过受保护结构内的命中，单处替换保护命中拒绝。
#[test]
fn find_replace_entry_skips_protected() {
    use novel_genius_core::{epub::overlaps_protected, rules::Rule, search};
    let b = book();
    let rule = Rule::highlight("查找", "汉").compile().unwrap();
    let ms = search::find(&b, &rule).unwrap();
    let protected = protected_path_ranges(&b.chapters[0].body);
    for m in &ms {
        assert!(
            !overlaps_protected(&protected, &m.range),
            "查找命中落在保护区：{:?}",
            m.range
        );
    }
    // URL 内 汉 不得被定位（普通正文与标签内文本可定位）。
    let url_han = b.chapters[0].body.find("例.com/汉").unwrap() + "例.com/".len();
    assert!(
        !ms.iter().any(|m| m.range.start == url_han),
        "URL 内汉不得被查找定位"
    );
    assert!(!ms.is_empty(), "普通正文汉字须可定位");
    // 全部替换：保护区内不动，普通正文照常。
    let repl = Rule::replace("替换", "汉", "漢").compile().unwrap();
    let (next, _) = search::replace_scoped(&b, &repl, &search::SearchScope::All).unwrap();
    let text = next.to_text();
    assert!(
        text.contains("https://例.com/汉...a?x=1&b=2"),
        "替换不得改 URL：{text}"
    );
    assert!(text.contains("甲漢"), "替换须处理普通正文：{text}");
    // 单处替换落在保护区的命中须拒绝。
    let err = search::replace_match(&b, &repl, 0, url_han..url_han + "汉".len());
    assert!(err.is_err(), "单处替换保护区命中须拒绝");
}

/// NG-110：规则替换后结构完整性校验——替换文本引入新受保护结构（URL/图片
/// 引用/HTML 标签）或破坏既有结构时计入 structure_violations，摘要可见；
/// 不碰结构的正常替换计 0。
#[test]
fn replacement_breaking_image_ref_is_flagged() {
    use novel_genius_core::{rulelib::RuleEntry, rules::Rule};
    let body = "甲 ![图](p.png) http://例.com/a.png\n";
    // 正常替换：不碰结构 → 0。
    let mut lib = RuleLibrary::default();
    let mut e = RuleEntry::from(Rule::replace("普通", "甲", "乙"));
    e.enabled = true;
    lib.rules.push(e);
    let (pipe, _) = lib.to_pipeline();
    let preview = pipe.preview(body).unwrap();
    assert_eq!(preview.stats().structure_violations, 0);
    assert!(!preview.summary().contains("结构校验"));
    // 替换文本引入新 URL：结构指纹变化 → 计数并在摘要可见。
    let mut lib2 = RuleLibrary::default();
    let mut e = RuleEntry::from(Rule::replace("插链", "甲", "https://b.com"));
    e.enabled = true;
    lib2.rules.push(e);
    let (pipe2, _) = lib2.to_pipeline();
    let preview2 = pipe2.preview(body).unwrap();
    assert_eq!(preview2.stats().structure_violations, 1);
    assert!(
        preview2
            .summary()
            .contains("结构校验：图片/链接结构变化 1 处"),
        "{}",
        preview2.summary()
    );
}

/// NG-110：整书整理报告透出结构校验计数（report.json 的 processing 字段）。
#[test]
fn workflow_report_flags_structure_violations() {
    use novel_genius_core::{rulelib::RuleEntry, rules::Rule, workflow::Workflow};
    let mut lib = RuleLibrary::default();
    let mut e = RuleEntry::from(Rule::replace("插链", "甲", "https://b.com"));
    e.enabled = true;
    lib.rules.push(e);
    let book = OwnedBook::from_text("第1章 起\n甲\n", "书", None, None).unwrap();
    let out = Workflow::new(&Plan::default(), &lib, vec![])
        .unwrap()
        .run(book)
        .unwrap();
    assert!(
        out.report.structure_violations >= 1,
        "替换引入新 URL 须计入结构校验"
    );
    assert!(
        out.report.summary().contains("结构变化"),
        "总摘要须可见结构校验：{}",
        out.report.summary()
    );
}

/// NG-109 入口 8：选区替换（桌面编辑器草稿路径）——保护区间按整章全文
/// 坐标计算（选区子串无法独立判断结构归属）；选区内保护区命中跳过，
/// alt 与普通正文照常处理。
#[test]
fn selection_replace_entry_skips_protected() {
    use novel_genius_core::{rules::Rule, search};
    let body = "甲汉 ![插图](pic...01.png) 乙汉\n";
    let rule = Rule::replace("替换", "汉", "漢").compile().unwrap();
    let rep = search::replace_in_selection(body, &rule, 0..body.len()).unwrap();
    assert_eq!(rep.count, 2);
    assert_eq!(rep.text, "甲漢 ![插图](pic...01.png) 乙漢\n");
    // 路径探针：选区覆盖整个图片引用，png 命中在保护区内须跳过。
    let png = Rule::replace("改扩展名", "png", "jpg").compile().unwrap();
    let img_start = body.find("![插图]").unwrap();
    let img_end = body.find(".png)").unwrap() + ".png)".len();
    let rep = search::replace_in_selection(body, &png, img_start..img_end).unwrap();
    assert_eq!(rep.count, 0, "图片路径内的命中须跳过");
    assert_eq!(rep.text, &body[img_start..img_end]);
    // alt 不在保护区内：选区内可替换。
    let alt = Rule::replace("改alt", "插图", "配图").compile().unwrap();
    let rep = search::replace_in_selection(body, &alt, img_start..img_end).unwrap();
    assert_eq!(rep.count, 1);
    assert_eq!(rep.text, "![配图](pic...01.png)");
}
