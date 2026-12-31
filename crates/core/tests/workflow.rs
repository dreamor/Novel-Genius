//! 端到端工作流：规则校对 → 章节管理 → EPUB3/封面/样式导出 → 项目存档 → 批处理。
//! 自造样本，不依赖 Calibre/真实小说。

use novel_genius_core::{
    batch::{self, BatchJob},
    chapter,
    epub::{Cover, EpubVersion, ExportOptions},
    epub_style::{StyleOptions, Theme},
    model::OwnedBook,
    project::Project,
    publication,
    rulelib::RuleLibrary,
    text::{self, EncodingMeta},
};
use std::io::Read;

const NOVEL: &str = "作者：测试甲\n第1章 起  \n甲 乙\n广告X\n第2章 承\n丙\n第3章 转\n丁\n";

#[test]
fn full_workflow_self_made() {
    let tmp = tempfile::tempdir().unwrap();
    // 1. 规则校对（字面删除广告 + 自定义替换）
    let mut rules = RuleLibrary::default();
    rules.add_remove("广告X\n");
    rules.add_custreg("替换\n(甲) (乙)\n$1$2\n").unwrap();
    rules.rules[0].enabled = true;
    rules.literals_enabled = true;
    let (pipe, errs) = rules.to_pipeline();
    assert!(errs.is_empty());
    let cleaned = pipe.run(NOVEL).unwrap().text;
    assert!(!cleaned.contains("广告X"));
    assert!(cleaned.contains("甲乙"));

    // 2. 章节管理
    let mut book = OwnedBook::from_text(&cleaned, "测试书", Some("测试甲"), None).unwrap();
    let n0 = book.chapters.len();
    book.merge_with_next(0).unwrap();
    assert_eq!(book.chapters.len(), n0 - 1);
    book.rename(0, "第一卷 合集").unwrap();
    let text = book.to_text();

    // 3. EPUB3 + 图片封面 + 样式导出
    let cover_png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0];
    let opts = ExportOptions {
        version: EpubVersion::V3,
        cover: Cover::Image {
            bytes: cover_png,
            mime: "image/png".into(),
        },
        style: StyleOptions::webnovel(),
        include_ncx: true,
        embed_font: None,
        image_base: None,
    };
    let out = tmp.path().join("export");
    // 手工合并的章体仍含原始标题行；导出不能重新分章。
    publication::export_with_options(&book.as_book(), &out, &[], None, &opts).unwrap();
    let epub = std::fs::read(out.join("book.epub")).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub)).unwrap();
    let mut opf = String::new();
    zip.by_name("OEBPS/content.opf")
        .unwrap()
        .read_to_string(&mut opf)
        .unwrap();
    assert!(opf.contains("version=\"3.0\""));
    assert!(opf.contains("cover-image"));
    let names: Vec<String> = zip.file_names().map(|s| s.unwrap().into_owned()).collect();
    assert!(names.iter().any(|n| n == "OEBPS/nav.xhtml"));
    assert!(names.iter().any(|n| n == "OEBPS/cover.png"));
    assert_eq!(
        names
            .iter()
            .filter(|n| n.starts_with("OEBPS/chapter"))
            .count(),
        n0 - 1
    );
    let mut nav = String::new();
    zip.by_name("OEBPS/nav.xhtml")
        .unwrap()
        .read_to_string(&mut nav)
        .unwrap();
    assert!(nav.contains("第一卷 合集"));
    assert!(!nav.contains("第1章 起"));

    // 4. 项目存档/恢复
    let meta = EncodingMeta {
        encoding: text::Encoding::Utf8,
        has_bom: false,
    };
    let proj = Project::from_book(
        book.clone(),
        rules.clone(),
        Default::default(),
        meta,
        text::Newline::Lf,
        None,
    );
    let pp = tmp.path().join("book.ngproj");
    proj.save(&pp).unwrap();
    let loaded = Project::load(&pp).unwrap();
    assert_eq!(loaded.book.to_text(), text);
    assert_eq!(loaded.book, book);
    assert_eq!(loaded.rules.rules.len(), rules.rules.len());

    // 5. 批处理（EPUB-only）
    let in1 = tmp.path().join("a.txt");
    let in2 = tmp.path().join("b.txt");
    std::fs::write(&in1, NOVEL).unwrap();
    std::fs::write(&in2, NOVEL).unwrap();
    let job = BatchJob {
        inputs: vec![in1.clone(), in2],
        out_dir: tmp.path().join("batch"),
        rules: rules.clone(),
        formats: vec![],
        export_epub: true,
    };
    let reports = batch::run(&job, None, |_, _, _| {});
    assert_eq!(reports.len(), 2);
    assert!(reports.iter().all(|r| r.ok));
    assert_eq!(std::fs::read(&in1).unwrap(), NOVEL.as_bytes()); // 输入不变
}

#[test]
fn txt_export_renumber_nested_toc() {
    let tmp = tempfile::tempdir().unwrap();
    // 重编号
    let mut book = OwnedBook::from_text("第1章 起\n甲\n第2章 承\n乙\n", "书", None, None).unwrap();
    book.renumber("第", "章");
    assert_eq!(book.chapters[0].title, "第1章 起");
    assert_eq!(book.chapters[1].title, "第2章 承");
    // 导出 TXT（GB18030 + CRLF）
    let p = tmp.path().join("out.txt");
    let meta = EncodingMeta {
        encoding: text::Encoding::Gb18030,
        has_bom: false,
    };
    publication::export_txt("甲\n乙\n", &p, meta, text::Newline::CrLf).unwrap();
    let bytes = std::fs::read(&p).unwrap();
    let (back, m) = text::decode_strict_with_meta(&bytes).unwrap();
    assert_eq!(m.encoding, text::Encoding::Gb18030);
    assert_eq!(back, "甲\r\n乙\r\n");
    // 多级目录（卷→章）
    let nested = "第一卷 开端\n第1章 起\n甲\n第2章 承\n乙\n第二卷 发展\n第3章 转\n丙\n";
    let b = chapter::split(nested, "书", None, None).unwrap();
    let out = tmp.path().join("nested");
    publication::export_with_options(&b, &out, &[], None, &ExportOptions::epub2_default()).unwrap();
    let epub = std::fs::read(out.join("book.epub")).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub)).unwrap();
    let mut ncx = String::new();
    zip.by_name("OEBPS/toc.ncx")
        .unwrap()
        .read_to_string(&mut ncx)
        .unwrap();
    // 卷 navPoint 含嵌套子 navPoint
    assert!(ncx.contains("第一卷 开端"));
    assert!(ncx.matches("<navPoint").count() >= 6);
}

#[test]
#[ignore = "设置 NOVEL_GENIUS_REFERENCE_TXT 为真实小说路径"]
fn real_novel_epub3_and_project() {
    // 缺环境变量时打印说明后跳过，与其他 ignored 用例一致，不 unwrap 崩溃。
    let Some(path) = std::env::var_os("NOVEL_GENIUS_REFERENCE_TXT") else {
        eprintln!("跳过：未设置 NOVEL_GENIUS_REFERENCE_TXT");
        return;
    };
    let raw = std::fs::read(&path).unwrap();
    let (text, _) = text::decode_strict_with_meta(&raw).unwrap();
    let text = text::normalize_to_lf(&text);
    let book = OwnedBook::from_text(&text, "真实样本", None, None).unwrap();
    assert!(book.chapters.len() > 1000);
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("epub3");
    let opts = ExportOptions {
        version: EpubVersion::V3,
        style: StyleOptions {
            theme: Theme::Classic,
            ..StyleOptions::classic()
        },
        ..ExportOptions::epub3_default()
    };
    let b = book.as_book();
    publication::export_with_options(&b, &out, &[], None, &opts).unwrap();
    let epub = std::fs::read(out.join("book.epub")).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub)).unwrap();
    let mut opf = String::new();
    zip.by_name("OEBPS/content.opf")
        .unwrap()
        .read_to_string(&mut opf)
        .unwrap();
    assert!(opf.contains("version=\"3.0\""));
    // 项目往返
    let meta = EncodingMeta {
        encoding: text::Encoding::Utf8,
        has_bom: false,
    };
    let proj = Project::from_source_text(
        &text,
        "真实样本",
        None,
        RuleLibrary::default(),
        meta,
        Some(std::path::Path::new(&path)),
    )
    .unwrap();
    let pp = tmp.path().join("real.ngproj");
    proj.save(&pp).unwrap();
    let loaded = Project::load(&pp).unwrap();
    assert_eq!(loaded.book.chapters.len(), book.chapters.len());
}

#[test]
fn workflow_pinyin_restore_user_pairs() {
    use novel_genius_core::{automation::Plan, workflow::Workflow};
    let src = "第1章 拼音\ndēng 光了，xìngfú 生活，hello。\n";
    let book = OwnedBook::from_text(src, "拼音书", None, None).unwrap();
    let pairs = vec![
        ("dēng".to_string(), "灯".to_string()),
        ("xìngfú".to_string(), "幸福".to_string()),
    ];
    // 无词表：不还原。
    let wf = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![]).unwrap();
    let out = wf.run(book.clone()).unwrap();
    assert!(out.book.chapters[0].body.contains("dēng"));
    assert_eq!(out.report.corrections, 0);
    // 用户确认词表：整段还原，计入 corrections，英文保留。
    let wf = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .with_pinyin(pairs);
    let out = wf.run(book).unwrap();
    let body = &out.book.chapters[0].body;
    assert!(body.contains("灯 光了"));
    assert!(body.contains("幸福 生活"));
    assert!(body.contains("hello"));
    assert!(!body.contains("dēng"));
    assert_eq!(out.report.corrections, 2);
}

#[test]
fn report_detail_lines_breaks_down_changes_and_exceptions() {
    use novel_genius_core::{automation::auto_plan, workflow::Workflow};
    let text = "第2章 承\n丙\n第1章 起  \n甲 乙\n第1章 起\n甲 乙\n";
    let book = OwnedBook::from_text(text, "测试", None, None).unwrap();
    let out = Workflow::new(&auto_plan(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(book)
        .unwrap();
    let lines = out.report.detail_lines();
    let joined = lines.join("\n");
    assert!(joined.contains("章节识别"));
    assert!(joined.contains("标题规范化"));
    assert!(joined.contains("非空白正文"));
    assert!(joined.contains("统一正文缩进"));
    // 重号（两个第1章）作为异常单独列出。
    assert!(joined.contains("需注意"), "{joined}");
    assert!(joined.contains("重号"), "{joined}");
}

/// NG-054：内置空行规则改名后仍按执行语义提升为结构操作（行为/指纹不受名称影响）。
#[test]
fn renamed_builtin_blank_rule_still_promoted() {
    use novel_genius_core::{
        automation::Plan, preset::builtin_presets, rulelib::RuleEntry, workflow::Workflow,
    };
    let preset = builtin_presets().iter().find(|p| p.id == 29).unwrap();
    let mut entry = RuleEntry::from(preset.to_rule());
    entry.name = "我改名的空行规则".into();
    entry.enabled = true;
    let mut lib = RuleLibrary::default();
    lib.rules.push(entry);
    let book = OwnedBook::from_text("第1章 起\n甲\n\n\n乙\n", "书", None, None).unwrap();
    let out = Workflow::new(&Plan::default(), &lib, vec![])
        .unwrap()
        .run(book)
        .unwrap();
    assert!(
        !out.book.chapters[0].body.contains("\n\n"),
        "改名后仍应删除空行：{}",
        out.book.chapters[0].body
    );
}
