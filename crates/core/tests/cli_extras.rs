//! CLI 补齐项集成测试：--cover/--style/.ngproj 载入/--save-project/--pinyin/
//! --easypub-config/--easypub-migrate/--convert-phrases。仅自造文本，不调用 Calibre。
use novel_genius_core::{
    automation::Plan,
    epub::{self, Cover, EpubVersion, ExportOptions},
    epub_style::StyleOptions,
    model::OwnedBook,
    project::{ProcessingRecord, Project},
    rulelib::{RuleEntry, RuleLibrary},
    text::{self, EncodingMeta},
};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn command(src: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ng-book"));
    cmd.arg(src);
    cmd
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn meta() -> EncodingMeta {
    EncodingMeta {
        encoding: text::Encoding::Utf8,
        has_bom: false,
    }
}

/// .ngproj 默认逐字导出已确认的书（不重新分章），拒绝破坏边界的开关。
#[test]
fn ngproj_exports_verbatim_and_rejects_resplit() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("书.ngproj");
    // 自定义 @ 切点：默认分章不会在此切，逐字导出才能保留两章。
    let text = "甲正文\n@自定义切点\n乙正文\n";
    let book = OwnedBook::from_text(text, "书名", Some("笔名"), Some("^@")).unwrap();
    assert_eq!(book.chapters.len(), 2);
    let proj = Project::from_book(
        book.clone(),
        RuleLibrary::default(),
        Plan::default(),
        meta(),
        text::detect_newline(text),
        Some(&src),
    );
    proj.save(&src).unwrap();

    let dir = tmp.path().join("导出");
    let result = command(&src)
        .arg(&dir)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let mut expected = Vec::new();
    epub::write_epub2(Cursor::new(&mut expected), &book.as_book()).unwrap();
    assert_eq!(fs::read(dir.join("book.epub")).unwrap(), expected);
    // 源项目文件未被改动。
    assert_eq!(Project::load(&src).unwrap().book, book);

    // --heading 对 .ngproj 不可用，且不产生输出。
    let bad = tmp.path().join("不应创建");
    let result = command(&src)
        .arg(&bad)
        .args(["--format", "epub", "--heading", "^@"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!bad.exists());
}

/// --cover/--style 与直接用相同 ExportOptions 导出逐字节一致。
#[test]
fn cover_and_style_match_direct_export() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    let text = "第1章 甲\n正文甲\n第2章 乙\n正文乙\n";
    fs::write(&src, text).unwrap();
    let cover = tmp.path().join("封面.png");
    let png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0];
    fs::write(&cover, &png).unwrap();

    let dir = tmp.path().join("导出");
    let result = command(&src)
        .arg(&dir)
        .args(["--format", "epub", "--cover"])
        .arg(&cover)
        .args(["--style", "webnovel", "--title", "书名", "--author", "笔名"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));

    let book = OwnedBook::from_text(text, "书名", Some("笔名"), None).unwrap();
    let opts = ExportOptions {
        version: EpubVersion::V2,
        cover: Cover::Image {
            bytes: png,
            mime: "image/png".into(),
        },
        style: StyleOptions::webnovel(),
        ..ExportOptions::epub2_default()
    };
    let mut expected = Vec::new();
    epub::write_epub(Cursor::new(&mut expected), &book.as_book(), &opts).unwrap();
    assert_eq!(fs::read(dir.join("book.epub")).unwrap(), expected);
}

/// --save-project 往返一致、不覆盖旧文件、--check-only 下拒绝。
#[test]
fn save_project_roundtrip_noclobber_and_check_only() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    let text = "第1章 甲\n正文甲\n第2章 乙\n正文乙\n";
    fs::write(&src, text).unwrap();
    let proj_path = tmp.path().join("存档.ngproj");
    let dir = tmp.path().join("导出");
    let result = command(&src)
        .arg(&dir)
        .args(["--format", "epub", "--save-project"])
        .arg(&proj_path)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let loaded = Project::load(&proj_path).unwrap();
    assert_eq!(loaded.book.chapters.len(), 2);
    assert_eq!(loaded.book.title, "输入");

    // 再次保存到同一路径：不覆盖。
    let dir2 = tmp.path().join("导出2");
    let result = command(&src)
        .arg(&dir2)
        .args(["--format", "epub", "--save-project"])
        .arg(&proj_path)
        .output()
        .unwrap();
    assert!(!result.status.success());

    // --check-only 下 --save-project 被拒绝。
    let result = command(&src)
        .args(["--check-only", "--save-project"])
        .arg(tmp.path().join("另一.ngproj"))
        .output()
        .unwrap();
    assert!(!result.status.success());
}

/// --pinyin 用户确认词表整段还原正文。
#[test]
fn pinyin_flag_restores_confirmed_spans() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    fs::write(&src, "第1章 拼音\ndēng 光了，hello。\n").unwrap();
    let wl = tmp.path().join("拼音.txt");
    fs::write(&wl, "dēng\t灯\n").unwrap();
    let dir = tmp.path().join("导出");
    let result = command(&src)
        .arg(&dir)
        .args(["--format", "epub", "--pinyin"])
        .arg(&wl)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let book_txt = fs::read_to_string(dir.join("book.txt")).unwrap();
    assert!(book_txt.contains("灯 光了"));
    assert!(book_txt.contains("hello"));
    assert!(!book_txt.contains("dēng"));
}

/// --convert-phrases 须配 s2t；开启纠正词组，关闭保持字级。
#[test]
fn convert_phrases_flag_requires_s2t_and_corrects() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    fs::write(&src, "第1章 头发\n他的头发很长\n").unwrap();

    let dir = tmp.path().join("词组");
    let result = command(&src)
        .arg(&dir)
        .args(["--format", "epub", "--convert", "s2t", "--convert-phrases"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    assert!(fs::read_to_string(dir.join("book.txt"))
        .unwrap()
        .contains("頭髮"));

    let dir2 = tmp.path().join("字级");
    let result = command(&src)
        .arg(&dir2)
        .args(["--format", "epub", "--convert", "s2t"])
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(fs::read_to_string(dir2.join("book.txt"))
        .unwrap()
        .contains("頭發"));

    // 缺 --convert s2t：拒绝。
    let result = command(&src)
        .arg(tmp.path().join("不应创建"))
        .args(["--format", "epub", "--convert-phrases"])
        .output()
        .unwrap();
    assert!(!result.status.success());
}

/// --easypub-config 只读报告，不改动源文件。
#[test]
fn easypub_config_report_is_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    let text = "第1章 甲\n正文甲\n";
    fs::write(&src, text).unwrap();
    let cfg = tmp.path().join("config.xml");
    fs::write(
        &cfg,
        "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<EasyPubConfig><XMLVersion>2</XMLVersion>
<MyRegExp><FullReg><data>^\\s*第[0-9]+章</data></FullReg></MyRegExp>
<RecentOptions><splitmode>0</splitmode></RecentOptions>
</EasyPubConfig>",
    )
    .unwrap();
    let result = command(&src)
        .args(["--check-only", "--easypub-config"])
        .arg(&cfg)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let out = stdout(&result);
    assert!(out.contains("EasyPub 配置"));
    assert!(out.contains("未应用"));
    assert!(out.contains("splitmode = 0"));
    assert_eq!(fs::read_to_string(&src).unwrap(), text);
}

/// --easypub-migrate 显式迁移：覆盖映射项并随存档持久化；分章正则不应用。
#[test]
fn easypub_migrate_applies_mapped_options_and_persists() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    let text = "第1章 甲\n正文甲\n\n正文甲二\n";
    fs::write(&src, text).unwrap();
    let cfg = tmp.path().join("config.xml");
    fs::write(
        &cfg,
        "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<EasyPubConfig>
<MyRegExp><FullReg><data>^正文</data></FullReg></MyRegExp>
<RecentOptions>
<removeblankline>1</removeblankline>
<addspace>1</addspace>
<addspacecount>2</addspacecount>
<lineheight>125</lineheight>
<fontsize>120</fontsize>
<splitmode>0</splitmode>
</RecentOptions>
</EasyPubConfig>",
    )
    .unwrap();
    let dir = tmp.path().join("导出");
    let proj = tmp.path().join("书.ngproj");
    let result = command(&src)
        .arg(&dir)
        .args(["--format", "epub", "--easypub-migrate"])
        .arg(&cfg)
        .arg("--save-project")
        .arg(&proj)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let out = stdout(&result);
    assert!(out.contains("EasyPub 显式映射"));
    assert!(out.contains("lineheight → 行高 125%"));
    assert!(out.contains("未自动应用"));
    assert!(out.contains("splitmode"));
    let p = Project::load(&proj).unwrap();
    assert_eq!(p.plan.indent.as_deref(), Some("　　"));
    assert_eq!(p.plan.paragraph_blank_lines, Some(0));
    let style = p.extras.style_options();
    assert_eq!(style.line_height_percent, 125);
    assert_eq!(style.font_size_percent, 120);
    // FullReg「^正文」未被应用：仍按默认标题分章，只有 1 章。
    assert_eq!(p.book.chapters.len(), 1);
    assert_eq!(fs::read_to_string(&src).unwrap(), text);
}

/// --easypub-migrate 与 --easypub-config 互斥；批处理不支持迁移。
#[test]
fn easypub_migrate_conflicts_and_batch_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    fs::write(&src, "第1章 甲\n正文\n").unwrap();
    let cfg = tmp.path().join("config.xml");
    fs::write(&cfg, "<EasyPubConfig/>").unwrap();
    let bad = command(&src)
        .args(["--check-only", "--easypub-config"])
        .arg(&cfg)
        .arg("--easypub-migrate")
        .arg(&cfg)
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let out = tmp.path().join("out");
    let bad = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .arg("--batch")
        .arg(&out)
        .arg(&src)
        .arg("--easypub-migrate")
        .arg(&cfg)
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(!out.exists());
}

/// 批处理目录化：目录输入递归收集 + 自然排序 + 拼音词表还原。
#[test]
fn batch_directory_recursive_natural_sort_and_pinyin() {
    let tmp = tempfile::tempdir().unwrap();
    let books = tmp.path().join("books");
    let sub = books.join("子目录");
    fs::create_dir_all(&sub).unwrap();
    fs::write(books.join("第10章.txt"), "第1章 起\n他dēng上山顶\n").unwrap();
    fs::write(books.join("第2章.txt"), "第1章 承\n甲\n").unwrap();
    fs::write(sub.join("第1章.txt"), "第1章 转\n乙\n").unwrap();
    fs::write(books.join("忽略.epub"), "不是文本").unwrap();
    let pinyin = tmp.path().join("拼音.txt");
    fs::write(&pinyin, "dēng=登\n").unwrap();
    let out = tmp.path().join("out");
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .arg("--batch")
        .arg(&out)
        .arg(&books)
        .args(["--recursive", "--pinyin"])
        .arg(&pinyin)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    // 三个 TXT 各输出一个子目录（epub 被忽略）。
    let dirs: Vec<_> = fs::read_dir(&out)
        .unwrap()
        .filter_map(|e| e.ok().filter(|e| e.path().is_dir()))
        .collect();
    assert_eq!(dirs.len(), 3);
    // 拼音还原生效：第10章 输出正文含「登上」。
    let txt = fs::read_to_string(out.join("第10章").join("book.txt")).unwrap();
    assert!(txt.contains("登上"), "{txt}");
    assert!(!txt.contains("dēng"));
}

/// CLI 插图：源目录下的图片经 ![描述](相对路径) 嵌入 EPUB，EPUBCheck 合规由门控测试覆盖。
#[test]
fn cli_illustration_embeds_relative_image_from_source_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let src_dir = tmp.path().join("书");
    fs::create_dir_all(&src_dir).unwrap();
    // 1×1 真实 PNG。
    let png: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    fs::write(src_dir.join("pic.png"), png).unwrap();
    let src = src_dir.join("小说.txt");
    fs::write(&src, "第1章 起\n看图![插图](pic.png)\n").unwrap();
    let out = tmp.path().join("out");
    let result = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--epub3"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let mut zip = zip::ZipArchive::new(fs::File::open(out.join("book.epub")).unwrap()).unwrap();
    assert!(zip.by_name("OEBPS/images/img0.png").is_ok());
    let mut chapter = String::new();
    zip.by_name("OEBPS/chapter0.html")
        .unwrap()
        .read_to_string(&mut chapter)
        .unwrap();
    assert!(
        chapter.contains(r#"<img src="images/img0.png" alt="插图"/>"#),
        "{chapter}"
    );
}

/// 构造带规则/方案/导出配置/工作现场的存档，供 NG-008 另存测试复用。
fn rich_project(src: &Path) -> (OwnedBook, RuleLibrary, Plan) {
    let text = "第1章 甲\n正文甲\n第2章 乙\n正文乙\n";
    let book = OwnedBook::from_text(text, "书名", None, None).unwrap();
    let rules = RuleLibrary {
        rules: vec![RuleEntry {
            id: novel_genius_core::rulelib::fresh_rule_id(),
            name: "自定义".into(),
            pattern: "甲".into(),
            replacement: Some("乙".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        }],
        literals: vec!["旧词".into()],
        literals_enabled: true,
    };
    let plan = Plan {
        indent: Some("　　".into()),
        ..Default::default()
    };
    let mut proj = Project::from_book(
        book.clone(),
        rules.clone(),
        plan.clone(),
        meta(),
        text::detect_newline(text),
        Some(src),
    );
    proj.extras.epub_version = Some(3);
    proj.extras.theme = Some("classic".into());
    proj.extras.kindle_format = Some("epub".into());
    proj.extras.review_terms = vec!["禁词".into()];
    proj.extras.history.push(ProcessingRecord {
        at: 1,
        action: "自动整理".into(),
        detail: "旧记录".into(),
    });
    proj.view_state = Some(serde_json::json!({"cursor": 7}));
    proj.save(src).unwrap();
    (book, rules, plan)
}

/// EPUB3 的 content.opf 含取当前时间（秒级）的 dcterms:modified，跨秒构建即不同；
/// 归一化为「条目名 + 解压内容」（剔除该行），避开内容时间戳与 zip DOS 时间戳差异。
fn normalize_epub3_entries(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut data = Vec::new();
        f.read_to_end(&mut data).unwrap();
        if name.ends_with("content.opf") {
            let s = String::from_utf8(data).unwrap();
            let s = s
                .lines()
                .filter(|l| !l.contains("dcterms:modified"))
                .collect::<Vec<_>>()
                .join("\n");
            data = s.into_bytes();
        }
        out.push((name, data));
    }
    out
}

#[test]
fn normalize_epub3_entries_ignores_timestamp_but_keeps_content() {
    let book = OwnedBook::from_text("第1章 起\n正文甲。\n", "试灯", None, None).unwrap();
    let mut opts = ExportOptions::epub2_default();
    opts.version = EpubVersion::V3;
    let mut base = Vec::new();
    epub::write_epub(Cursor::new(&mut base), &book.as_book(), &opts).unwrap();

    // 在不 sleep 的前提下构造跨秒副本：替换 content.opf 时间戳并按 zip 重新打包。
    let repack = |new_ts: Option<&str>, replace_body: bool| -> Vec<u8> {
        let mut zip = zip::ZipArchive::new(Cursor::new(base.clone())).unwrap();
        let mut out = Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut out);
            for i in 0..zip.len() {
                let mut f = zip.by_index(i).unwrap();
                let name = f.name().unwrap().into_owned();
                let method = if name == "mimetype" {
                    zip::CompressionMethod::Stored
                } else {
                    zip::CompressionMethod::Deflated
                };
                let opts = zip::write::SimpleFileOptions::default().compression_method(method);
                w.start_file(&name, opts).unwrap();
                let mut data = Vec::new();
                f.read_to_end(&mut data).unwrap();
                if name.ends_with("content.opf") {
                    if let Some(ts) = new_ts {
                        let s = String::from_utf8(data).unwrap();
                        let s = s
                            .lines()
                            .map(|l| {
                                if l.contains("dcterms:modified") {
                                    format!("  <meta property=\"dcterms:modified\">{ts}</meta>")
                                } else {
                                    l.to_owned()
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        data = s.into_bytes();
                    }
                } else if replace_body {
                    let s = String::from_utf8_lossy(&data).into_owned();
                    if s.contains("正文甲。") {
                        data = s.replace("正文甲。", "正文乙。").into_bytes();
                    }
                }
                w.write_all(&data).unwrap();
            }
            w.finish().unwrap();
        }
        out.into_inner()
    };

    // 1) 复现原始失败条件：时间戳不同导致原始 zip 字节不同（旧 assert_eq!(raw) 必失败）。
    let later = repack(Some("2099-01-01T00:00:00Z"), false);
    assert_ne!(
        base, later,
        "原始字节应因时间戳不同而不同，复现 CI 跨秒失败前提"
    );
    let norm_base = normalize_epub3_entries(&base);
    assert!(norm_base.len() > 1, "归一化结果不应为空");
    assert_eq!(norm_base, normalize_epub3_entries(&later));

    // 2) 反例保护：即使时间戳不同，正文真实改动仍必须被识别出来。
    let tampered = repack(Some("2099-01-01T00:00:00Z"), true);
    assert_ne!(
        norm_base,
        normalize_epub3_entries(&tampered),
        "正文改动不得被归一化掩盖"
    );
}

/// NG-008：--save-project 另存保留原存档规则/方案/工作现场，导出继承存档配置。
#[test]
fn save_project_preserves_rules_plan_extras_and_inherits_export() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("原档.ngproj");
    let (book, rules, plan) = rich_project(&src);

    let dir = tmp.path().join("导出");
    let dst = tmp.path().join("另存.ngproj");
    let result = command(&src)
        .arg(&dir)
        .args(["--format", "epub", "--save-project"])
        .arg(&dst)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));

    let loaded = Project::load(&dst).unwrap();
    assert_eq!(loaded.rules, rules, "规则库须原样保留");
    assert_eq!(loaded.plan, plan, "整理方案须原样保留");
    assert_eq!(loaded.view_state, Some(serde_json::json!({"cursor": 7})));
    assert_eq!(loaded.extras.review_terms, vec!["禁词".to_string()]);
    assert_eq!(loaded.extras.epub_version, Some(3));
    assert_eq!(loaded.extras.theme.as_deref(), Some("classic"));
    assert_eq!(loaded.extras.kindle_format.as_deref(), Some("epub"));
    // 处理历史：本次 CLI 成书在首，旧记录保留。
    assert_eq!(loaded.extras.history.first().unwrap().action, "CLI 成书");
    assert!(loaded.extras.history.iter().any(|r| r.detail == "旧记录"));

    // 导出继承 EPUB3 + classic 样式：除 EPUB3 必需的 dcterms:modified 时间戳
    // （取当前时间，跨秒即不同）外，其余条目逐字节一致。
    let mut opts = ExportOptions::epub2_default();
    opts.version = EpubVersion::V3;
    opts.style = StyleOptions::classic();
    let mut expected = Vec::new();
    epub::write_epub(Cursor::new(&mut expected), &book.as_book(), &opts).unwrap();
    let actual = fs::read(dir.join("book.epub")).unwrap();
    assert_eq!(
        normalize_epub3_entries(&actual),
        normalize_epub3_entries(&expected)
    );
}

/// NG-008：显式 CLI 开关覆盖对应存档配置，其余部分仍保留。
#[test]
fn save_project_explicit_flags_override_inherited_config() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("原档.ngproj");
    let (book, rules, plan) = rich_project(&src);

    let dir = tmp.path().join("导出");
    let dst = tmp.path().join("另存.ngproj");
    let result = command(&src)
        .arg(&dir)
        .args(["--format", "epub", "--style", "webnovel", "--save-project"])
        .arg(&dst)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));

    let loaded = Project::load(&dst).unwrap();
    assert_eq!(
        loaded.extras.theme.as_deref(),
        Some("webnovel"),
        "显式样式覆盖"
    );
    assert_eq!(
        loaded.extras.epub_version,
        Some(3),
        "未显式指定的版本仍继承"
    );
    assert_eq!(loaded.rules, rules);
    assert_eq!(loaded.plan, plan);

    // 导出用显式 webnovel 样式 + 继承的 EPUB3（比对时忽略 dcterms:modified 时间戳）。
    let mut opts = ExportOptions::epub2_default();
    opts.version = EpubVersion::V3;
    opts.style = StyleOptions::webnovel();
    let mut expected = Vec::new();
    epub::write_epub(Cursor::new(&mut expected), &book.as_book(), &opts).unwrap();
    let actual = fs::read(dir.join("book.epub")).unwrap();
    assert_eq!(
        normalize_epub3_entries(&actual),
        normalize_epub3_entries(&expected)
    );
}

/// NG-017：首次以相对路径输入 TXT 并另存项目到子目录，源路径须相对调用时
/// CWD 解析为绝对路径，而非拼到目标项目目录下；跨目录重开仍嵌入正确插图。
#[test]
fn save_project_relative_source_resolves_against_cwd_not_archive_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let books = tmp.path().join("books");
    fs::create_dir_all(&books).unwrap();
    let png: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    fs::write(books.join("插图 01.png"), png).unwrap();
    fs::write(books.join("a.txt"), "第1章 起\n看图![插图](插图 01.png)\n").unwrap();

    // 首次：CWD=tmp，相对输入 books/a.txt，另存到 projects/a.ngproj。
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .current_dir(tmp.path())
        .args([
            "books/a.txt",
            "export1",
            "--format",
            "epub",
            "--epub3",
            "--save-project",
            "projects/a.ngproj",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));

    let proj_path = tmp.path().join("projects/a.ngproj");
    let loaded = Project::load(&proj_path).unwrap();
    let src = loaded.source_path.as_deref().unwrap();
    assert!(Path::new(src).ends_with("books/a.txt"), "{src}");
    assert!(!src.contains("projects"), "源路径被误拼到存档目录：{src}");
    assert!(Path::new(src).is_absolute(), "{src}");

    // 在错误位置放一张同名但内容不同的图片，验证不会被误嵌。
    let wrong_dir = tmp.path().join("projects/books");
    fs::create_dir_all(&wrong_dir).unwrap();
    fs::write(wrong_dir.join("插图 01.png"), b"WRONG IMAGE BYTES").unwrap();

    // 跨目录重开：CWD=projects，输入 a.ngproj，导出仍用 books/ 下的正确图片。
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .current_dir(tmp.path().join("projects"))
        .args(["a.ngproj", "export2", "--format", "epub", "--epub3"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let mut zip = zip::ZipArchive::new(
        fs::File::open(tmp.path().join("projects/export2/book.epub")).unwrap(),
    )
    .unwrap();
    let mut img = Vec::new();
    zip.by_name("OEBPS/images/img0.png")
        .unwrap()
        .read_to_end(&mut img)
        .unwrap();
    assert_eq!(img, png, "跨目录重开嵌入了错误图片");
}

/// NG-026：显式 --convert 只覆盖转换方向，不清空原方案的缩进/重排等其余配置。
#[test]
fn save_project_partial_convert_keeps_rest_of_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("原档.ngproj");
    let (_book, _rules, plan) = rich_project(&src);
    // 原档再启用安全重排，验证局部覆盖不丢失。
    let mut p = Project::load(&src).unwrap();
    p.plan.reorder = true;
    p.save(&src).unwrap();

    let out = tmp.path().join("out");
    let copy = tmp.path().join("副本.ngproj");
    let result = command(&src)
        .arg(&out)
        .args([
            "--format",
            "epub",
            "--convert",
            "s2t",
            "--save-project",
            copy.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let loaded = Project::load(&copy).unwrap();
    assert_eq!(loaded.plan.indent, plan.indent, "缩进不得被清空");
    assert!(loaded.plan.reorder, "安全重排不得被清空");
    assert_eq!(
        loaded.plan.convert,
        Some(novel_genius_core::convert::Variant::Traditional),
        "显式转换方向须生效"
    );
}

/// NG-027：实际生成 EPUB3 时，命令行输出与处理历史均反映 EPUB3（继承存档版本）。
#[test]
fn epub3_project_output_and_history_report_epub3() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("原档.ngproj");
    rich_project(&src); // extras.epub_version = 3
    let out = tmp.path().join("out");
    let copy = tmp.path().join("副本.ngproj");
    let result = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--save-project", copy.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    assert!(
        stdout(&result).contains("EPUB3"),
        "输出须反映实际版本：{}",
        stdout(&result)
    );
    let loaded = Project::load(&copy).unwrap();
    assert!(
        loaded.extras.history[0].detail.contains("EPUB3"),
        "{:?}",
        loaded.extras.history[0]
    );
    let mut zip = zip::ZipArchive::new(fs::File::open(out.join("book.epub")).unwrap()).unwrap();
    let mut opf = String::new();
    zip.by_name("OEBPS/content.opf")
        .unwrap()
        .read_to_string(&mut opf)
        .unwrap();
    assert!(opf.contains("version=\"3.0\""), "{opf}");
}

/// NG-028/089：可移植项目相对字体路径以项目目录解析，跨 CWD 运行 CLI 仍嵌入。
/// 先在测试进程内把系统字体子集化为小文件，避免并行测试时 CLI 重复读取大字体
/// 造成瞬时资源压力导致的间歇失败。
#[test]
fn portable_relative_font_resolves_from_project_dir_not_cwd() {
    let candidates = [
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/Library/Fonts/Arial Unicode.ttf",
    ];
    let Some(font) = candidates.iter().map(Path::new).find(|p| p.is_file()) else {
        eprintln!("跳过：本机无可用系统 TTF（与 font.rs 门控同思路）");
        return;
    };
    let raw = fs::read(font).unwrap();
    // 子集化覆盖 font_text 硬编码字符与本书文字，得到小字体供 CLI 读取。
    let subset = novel_genius_core::font::subset_ttf(
        &raw,
        "封面目录导航正文0123456789. 字体书第1章起你好世界",
    )
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let proj_dir = tmp.path().join("proj");
    fs::create_dir_all(proj_dir.join("fonts")).unwrap();
    fs::write(proj_dir.join("fonts/test.ttf"), &subset).unwrap();
    let book = OwnedBook::from_text("第1章 起\n你好世界\n", "字体书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        meta(),
        text::Newline::Lf,
        None,
    );
    p.extras.embed_font = Some(true);
    p.extras.font_path = Some("fonts/test.ttf".into());
    let src = proj_dir.join("字体.ngproj");
    p.save(&src).unwrap();

    let other = tmp.path().join("elsewhere");
    fs::create_dir_all(&other).unwrap();
    let out = tmp.path().join("out");
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .current_dir(&other)
        .arg(&src)
        .arg(&out)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let mut zip = zip::ZipArchive::new(fs::File::open(out.join("book.epub")).unwrap()).unwrap();
    assert!(
        zip.by_name("OEBPS/font.ttf").is_ok(),
        "相对字体须从项目目录嵌入而非进程 CWD"
    );
}

/// NG-040：简繁转换不得修改中文图片文件名；存在繁体同名图也不误嵌。
#[test]
fn s2t_convert_preserves_chinese_image_filename() {
    let tmp = tempfile::tempdir().unwrap();
    let src_dir = tmp.path().join("书");
    fs::create_dir_all(&src_dir).unwrap();
    let png: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    fs::write(src_dir.join("插图 01.png"), png).unwrap();
    // 干扰项：另一张繁体文件名的不同图片，转换后不得被误嵌。
    fs::write(src_dir.join("插圖 01.png"), b"WRONG TRADITIONAL IMAGE").unwrap();
    let src = src_dir.join("小说.txt");
    fs::write(&src, "第1章 起\n甲出门了。\n![图](插图 01.png)\n").unwrap();
    let out = tmp.path().join("out");
    let result = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--convert", "s2t"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    // 正文路径保留简体文件名，alt 可转繁。
    let txt = fs::read_to_string(out.join("book.txt")).unwrap();
    assert!(txt.contains("![圖](插图 01.png)"), "{txt}");
    assert!(!txt.contains("插圖 01.png"), "路径不得被转换：{txt}");
    // 嵌入的是原简体文件名的正确图片。
    let mut zip = zip::ZipArchive::new(fs::File::open(out.join("book.epub")).unwrap()).unwrap();
    let mut img = Vec::new();
    zip.by_name("OEBPS/images/img0.png")
        .unwrap()
        .read_to_end(&mut img)
        .unwrap();
    assert_eq!(img, png, "简繁转换后须嵌入原图而非繁体同名图");
}

/// NG-052：--remove 只增删除清单，另存不丢原正则规则定义。
#[test]
fn save_project_remove_keeps_regex_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("原档.ngproj");
    let book = OwnedBook::from_text("第1章 甲\n正文甲\n", "书", None, None).unwrap();
    let mut rules = RuleLibrary::default();
    rules.rules.push(RuleEntry {
        id: novel_genius_core::rulelib::fresh_rule_id(),
        name: "用户正则".into(),
        pattern: "甲".into(),
        replacement: Some("乙".into()),
        enabled: false,
        legacy: false,
        group: String::new(),
    });
    let proj = Project::from_book(
        book,
        rules,
        Plan::default(),
        meta(),
        text::Newline::Lf,
        Some(&src),
    );
    proj.save(&src).unwrap();
    let remove = tmp.path().join("remove.txt");
    fs::write(&remove, "跳过此词\n").unwrap();
    let out = tmp.path().join("out");
    let copy = tmp.path().join("副本.ngproj");
    let result = command(&src)
        .arg(&out)
        .args([
            "--format",
            "epub",
            "--remove",
            remove.to_str().unwrap(),
            "--save-project",
            copy.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let loaded = Project::load(&copy).unwrap();
    assert_eq!(loaded.rules.rules.len(), 1, "原正则规则不得丢失");
    assert_eq!(loaded.rules.rules[0].name, "用户正则");
    assert!(loaded.rules.literals.contains(&"跳过此词".to_string()));
    assert!(loaded.rules.literals_enabled);
}

/// NG-046：可移植项目跨目录另存固定资源基准，重开仍用原图不误用同名图。
#[test]
fn save_as_cross_dir_pins_resource_base() {
    let tmp = tempfile::tempdir().unwrap();
    let projects = tmp.path().join("projects");
    fs::create_dir_all(&projects).unwrap();
    let png: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    fs::write(projects.join("插图 01.png"), png).unwrap();
    let book = OwnedBook::from_text("第1章 起\n![图](插图 01.png)\n", "书", None, None).unwrap();
    let p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        meta(),
        text::Newline::Lf,
        None, // 可移植：无源路径，资源相对项目目录
    );
    let src = projects.join("pack.ngproj");
    p.save(&src).unwrap();
    let copies = tmp.path().join("copies");
    fs::create_dir_all(&copies).unwrap();
    fs::write(copies.join("插图 01.png"), b"WRONG IMAGE").unwrap();
    let out = tmp.path().join("out");
    let dst = copies.join("pack.ngproj");
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .current_dir(&projects)
        .arg(&src)
        .arg(&out)
        .args(["--format", "epub", "--save-project", dst.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let loaded = Project::load(&dst).unwrap();
    assert!(
        loaded.extras.resource_base.is_some(),
        "跨目录另存须固定资源基准"
    );
    // 从 copies 重开导出，仍用 projects/ 的正确图。
    let out2 = tmp.path().join("out2");
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .current_dir(&copies)
        .arg(&dst)
        .arg(&out2)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let mut zip = zip::ZipArchive::new(fs::File::open(out2.join("book.epub")).unwrap()).unwrap();
    let mut img = Vec::new();
    zip.by_name("OEBPS/images/img0.png")
        .unwrap()
        .read_to_end(&mut img)
        .unwrap();
    assert_eq!(img, png, "跨目录另存后须仍用原图而非同名图");
}

/// NG-099：跨目录另存固定相对字体路径时基于**项目目录**（非图片资源目录）。
/// 项目目录与插图基准目录不同时，字体不得漂移到资源目录——与桌面 NG-086 同语义。
#[test]
fn save_as_cross_dir_pins_font_to_project_dir_not_image_base() {
    let tmp = tempfile::tempdir().unwrap();
    // 项目目录 P（含 fonts/test.ttf）；源 TXT 在另一目录 books/（插图基准）。
    let proj_dir = tmp.path().join("proj");
    fs::create_dir_all(proj_dir.join("fonts")).unwrap();
    fs::write(proj_dir.join("fonts/test.ttf"), b"dummy-font").unwrap();
    let books = tmp.path().join("books");
    fs::create_dir_all(&books).unwrap();
    let src_txt = books.join("书.txt");
    fs::write(&src_txt, "第1章 起\n你好世界\n").unwrap();
    let book = OwnedBook::from_text("第1章 起\n你好世界\n", "字体书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        meta(),
        text::Newline::Lf,
        Some(src_txt.as_path()), // 插图基准 = books/，与项目目录 P 不同
    );
    // 关闭内嵌避免导出读取/子集化字体；仅验证另存时字体路径的固定基准。
    p.extras.embed_font = Some(false);
    p.extras.font_path = Some("fonts/test.ttf".into());
    let src = proj_dir.join("字体.ngproj");
    p.save(&src).unwrap();
    let copies = tmp.path().join("copies");
    fs::create_dir_all(&copies).unwrap();
    let dst = copies.join("字体.ngproj");
    let out = tmp.path().join("out");
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .current_dir(&copies)
        .arg(&src)
        .arg(&out)
        .args(["--format", "epub", "--save-project", dst.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let loaded = Project::load(&dst).unwrap();
    let fp = loaded.extras.font_path.expect("跨目录另存须固定字体路径");
    assert!(Path::new(&fp).is_absolute(), "字体路径须固定为绝对：{fp}");
    assert_eq!(
        fs::canonicalize(&fp).unwrap(),
        fs::canonicalize(proj_dir.join("fonts/test.ttf")).unwrap(),
        "字体须基于项目目录固定（NG-099），而非图片资源目录：{fp}"
    );
}

/// NG-099：另存目标恰为插图资源基准目录时（target==资源基准），字体仍须基于
/// 项目目录固定——字体固定不以「是否跨资源目录」为前提，否则相对字体漂移到新目录。
#[test]
fn save_as_into_resource_base_still_pins_font_to_project_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let proj_dir = tmp.path().join("proj");
    fs::create_dir_all(proj_dir.join("fonts")).unwrap();
    fs::write(proj_dir.join("fonts/test.ttf"), b"dummy-font").unwrap();
    let books = tmp.path().join("books");
    fs::create_dir_all(&books).unwrap();
    let src_txt = books.join("书.txt");
    fs::write(&src_txt, "第1章 起\n你好世界\n").unwrap();
    let book = OwnedBook::from_text("第1章 起\n你好世界\n", "字体书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        meta(),
        text::Newline::Lf,
        Some(src_txt.as_path()), // 插图基准 = books/
    );
    p.extras.embed_font = Some(false);
    p.extras.font_path = Some("fonts/test.ttf".into());
    let src = proj_dir.join("字体.ngproj");
    p.save(&src).unwrap();
    // 另存到 books/（恰为资源基准目录）：target==资源基准，但项目目录是 proj/。
    let dst = books.join("字体.ngproj");
    let out = tmp.path().join("out");
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .current_dir(&proj_dir)
        .arg(&src)
        .arg(&out)
        .args(["--format", "epub", "--save-project", dst.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let loaded = Project::load(&dst).unwrap();
    let fp = loaded.extras.font_path.expect("字体路径须固定");
    assert_eq!(
        fs::canonicalize(&fp).unwrap(),
        fs::canonicalize(proj_dir.join("fonts/test.ttf")).unwrap(),
        "另存到资源基准目录时字体仍须基于项目目录固定（NG-099）：{fp}"
    );
}

/// R12 P1-04：以相对路径打开项目（CWD 下 P/a.ngproj），跨目录另存时相对字体须
/// 绝对指向原项目目录（工作目录/P/fonts/custom.ttf），而非相对拼接漂移。
#[test]
fn save_as_relative_project_open_pins_font_absolute() {
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path();
    let p_dir = work.join("P");
    fs::create_dir_all(p_dir.join("fonts")).unwrap();
    fs::write(p_dir.join("fonts/custom.ttf"), b"font").unwrap();
    let book = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        meta(),
        text::Newline::Lf,
        None,
    );
    p.extras.embed_font = Some(false);
    p.extras.font_path = Some("fonts/custom.ttf".into());
    p.save(&p_dir.join("a.ngproj")).unwrap();
    let b_dir = work.join("B");
    fs::create_dir_all(&b_dir).unwrap();
    let out = work.join("out");
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .current_dir(work)
        .arg("P/a.ngproj") // 相对路径打开
        .arg(&out)
        .args(["--format", "epub", "--save-project", "B/copy.ngproj"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let loaded = Project::load(&b_dir.join("copy.ngproj")).unwrap();
    let fp = loaded.extras.font_path.expect("字体路径须固定");
    assert_eq!(
        fs::canonicalize(&fp).unwrap(),
        fs::canonicalize(p_dir.join("fonts/custom.ttf")).unwrap(),
        "相对打开项目另存字体须绝对指向原项目目录：{fp}"
    );
}

/// R13 P1-04：仅文件名打开项目（source.parent() 为空）且字体暂时缺失，另存仍须
/// 把字体固定为绝对预期位置（原工作目录），不依赖字体存在才绝对化。
#[test]
fn save_as_bare_filename_missing_font_pins_absolute() {
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path();
    let book = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        meta(),
        text::Newline::Lf,
        None,
    );
    p.extras.embed_font = Some(false);
    p.extras.font_path = Some("fonts/custom.ttf".into()); // 字体不存在
    p.save(&work.join("a.ngproj")).unwrap();
    let b_dir = work.join("B");
    fs::create_dir_all(&b_dir).unwrap();
    let out = work.join("out");
    let result = Command::new(env!("CARGO_BIN_EXE_ng-book"))
        .current_dir(work)
        .arg("a.ngproj") // 仅文件名打开
        .arg(&out)
        .args(["--format", "epub", "--save-project", "B/copy.ngproj"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stdout(&result));
    let loaded = Project::load(&b_dir.join("copy.ngproj")).unwrap();
    let fp = loaded.extras.font_path.expect("字体路径须固定");
    let fp_path = Path::new(&fp);
    assert!(fp_path.is_absolute(), "缺失字体也须绝对化：{fp}");
    // 按路径分量比较（跨平台分隔符/verbatim 前缀一致）；字体缺失无法 canonicalize
    // 全路径，CWD 已绝对化解析短名。
    let expected = fs::canonicalize(work).unwrap().join("fonts/custom.ttf");
    let strip_verbatim = |p: &Path| -> PathBuf {
        let s = p.to_string_lossy();
        PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s))
    };
    assert_eq!(
        strip_verbatim(fp_path).components().collect::<Vec<_>>(),
        strip_verbatim(&expected).components().collect::<Vec<_>>(),
        "须指向原工作目录的字体预期位置：{fp}"
    );
}
