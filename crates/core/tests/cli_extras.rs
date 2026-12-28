//! CLI 补齐项集成测试：--cover/--style/.ngproj 载入/--save-project/--pinyin/
//! --easypub-config/--convert-phrases。仅自造文本，不调用 Calibre。
use novel_genius_core::{
    automation::Plan,
    epub::{self, Cover, EpubVersion, ExportOptions},
    epub_style::StyleOptions,
    model::OwnedBook,
    project::Project,
    rulelib::RuleLibrary,
    text::{self, EncodingMeta},
};
use std::{
    fs,
    io::{Cursor, Read},
    path::Path,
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
