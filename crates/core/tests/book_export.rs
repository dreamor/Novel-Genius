//! 从命令行读入 TXT，再独立解析归档；测试不依赖系统安装 Calibre。
use novel_genius_core::text::{encode, Encoding, EncodingMeta};
use roxmltree::{Document, ParsingOptions};
use std::{fs, io::Read, path::Path, process::Command};
use zip::ZipArchive;

fn command(source: &Path, output: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ng-book"));
    cmd.arg(source).arg(output);
    cmd
}

fn xml(src: &str) -> Document<'_> {
    Document::parse_with_options(
        src,
        ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap()
}

/// 核对全书目录、spine 和章节文件的顺序，以及每个标题和正文物理行。
fn verify(file: &Path, text: &str, titles: &[&str], preface: bool) {
    let mut zip = ZipArchive::new(fs::File::open(file).unwrap()).unwrap();
    let mut read = |name: &str| {
        let mut s = String::new();
        zip.by_name(&format!("OEBPS/{name}"))
            .unwrap()
            .read_to_string(&mut s)
            .unwrap();
        s
    };
    let opf = read("content.opf");
    let opf = xml(&opf);
    assert_eq!(opf.root_element().attribute("version"), Some("2.0"));
    let ncx = read("toc.ncx");
    let ncx = xml(&ncx);
    let toc = read("book-toc.html");
    let toc = xml(&toc);
    let mut spine = opf.descendants().filter_map(|node| node.attribute("idref"));
    let mut nav = ncx
        .descendants()
        .filter(|node| node.has_tag_name("navPoint"));
    let mut links = toc.descendants().filter(|node| node.has_tag_name("a"));
    for (id, href) in [("cover", "cover.html"), ("htmltoc", "book-toc.html")] {
        assert_eq!(spine.next(), Some(id));
        assert_eq!(
            nav.next()
                .unwrap()
                .descendants()
                .find_map(|node| node.attribute("src")),
            Some(href)
        );
    }
    let mut lines = text.lines();
    for (i, &title) in titles.iter().enumerate() {
        let id = format!("chapter{i}");
        let name = format!("{id}.html");
        assert_eq!(spine.next(), Some(id.as_str()));
        let point = nav.next().unwrap();
        assert_eq!(
            point.descendants().find_map(|node| node.attribute("src")),
            Some(name.as_str())
        );
        assert!(
            point
                .descendants()
                .find(|node| node.has_tag_name("text"))
                .unwrap()
                .text()
                == Some(title),
            "NCX 标题 {i}"
        );
        let link = links.next().unwrap();
        assert_eq!(link.attribute("href"), Some(name.as_str()));
        assert!(link.text() == Some(title), "HTML 目录 {i}");
        let page = read(&name);
        let doc = xml(&page);
        let heading = doc
            .descendants()
            .find(|node| node.has_tag_name("h2"))
            .unwrap();
        assert!(heading.text() == Some(title), "章节标题 {i}");
        if i != 0 || !preface {
            assert!(lines.next().unwrap().trim() == title, "标题行位置 {i}");
        }
        for node in doc.descendants().filter(|node| node.has_tag_name("p")) {
            assert!(
                lines.next() == Some(node.text().unwrap_or("")),
                "正文差异：章节 {i}"
            );
        }
    }
    assert!(
        lines.next().is_none()
            && nav.next().is_none()
            && links.next().is_none()
            && spine.next().is_none()
    );
}

#[test]
fn strict_gb18030_to_epub_and_no_clobber() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入 试灯.txt");
    let out = tmp.path().join("中文 路径");
    let text = "题记&引言\r\n\r\n  第一章 <风>\r\n　　甲<&>乙\r\n第２章\r\nChapter 3\r\n末行";
    let raw = encode(
        text,
        EncodingMeta {
            encoding: Encoding::Gb18030,
            has_bom: false,
        },
    )
    .unwrap();
    fs::write(&src, &raw).unwrap();
    let mut cmd = command(&src, &out);
    cmd.args([
        "--title",
        "甲<&乙",
        "--author",
        "作者 & 读者",
        "--encoding",
        "gb18030",
        "--format",
        "epub",
    ]);
    let result = cmd.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let file = out.join("book.epub");
    verify(
        &file,
        text,
        &["序", "第一章 <风>", "第２章", "Chapter 3"],
        true,
    );
    let original = fs::read(&file).unwrap();
    assert!(!cmd.output().unwrap().status.success());
    assert_eq!(fs::read(src).unwrap(), raw);
    assert!(fs::read(file).unwrap() == original);
}

#[test]
fn bad_input_is_not_published_and_missing_converter_keeps_epub() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("test.txt");
    let out = tmp.path().join("result");
    fs::write(&src, b"\xef\xbb\xbf\xff").unwrap();
    assert!(!command(&src, &out).output().unwrap().status.success());
    assert!(!out.exists());
    let text = "@甲\n第2章\n@乙\n末\u{200b}尾\n";
    fs::write(&src, text).unwrap();
    assert!(!command(&src, &out)
        .args(["--heading", "["])
        .output()
        .unwrap()
        .status
        .success());
    assert!(!out.exists());
    let res = command(&src, &out)
        .args(["--heading", "^@", "--converter"])
        .arg(tmp.path().join("missing-exe"))
        .output()
        .unwrap();
    assert!(!res.status.success());
    let warnings = String::from_utf8_lossy(&res.stderr);
    assert!(warnings.contains("U+200B"));
    assert!(warnings.contains("--author") && warnings.contains("Unknown"));
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    verify(&out.join("book.epub"), text, &["@甲", "@乙"], false);
}

#[test]
#[ignore = "设置 NOVEL_GENIUS_EBOOK_CONVERT 为可信的本机 Calibre ebook-convert"]
fn calibre_exports_three_distinct_formats() {
    use novel_genius_core::kindle::{inspect, KindleFormat};
    let exe = std::env::var_os("NOVEL_GENIUS_EBOOK_CONVERT").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("样本 试灯.txt");
    let out = tmp.path().join("三个格式 测试");
    let text = "第一章 码头\n岸上亮起一盏灯。\n第二章 小船\n船头也亮起一盏灯。\n";
    fs::write(&src, text).unwrap();
    let result = command(&src, &out)
        .args(["--format", "all", "--converter"])
        .arg(exe)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    verify(
        &out.join("book.epub"),
        text,
        &["第一章 码头", "第二章 小船"],
        false,
    );
    for (file, kind) in [
        ("book.mobi", KindleFormat::Dual),
        ("book-legacy.mobi", KindleFormat::Mobi7),
        ("book.azw3", KindleFormat::Kf8),
    ] {
        let bytes = fs::read(out.join(file)).unwrap();
        assert_eq!(inspect(&bytes).unwrap().format, kind);
    }
    assert_eq!(fs::read_to_string(src).unwrap(), text);
}

#[test]
#[ignore = "需要 reference/ 中配套的原始 TXT 和 EasyPub EPUB，仅本地只读"]
fn compare_local_epub_titles_and_all_source_lines() {
    let src = std::path::PathBuf::from(std::env::var_os("NOVEL_GENIUS_REFERENCE_TXT").unwrap());
    let text = fs::read_to_string(&src).unwrap();
    let mut old = ZipArchive::new(fs::File::open(src.with_extension("epub")).unwrap()).unwrap();
    let mut titles = Vec::new();
    for i in 0..1578 {
        let mut page = String::new();
        old.by_name(&format!("OEBPS/chapter{i}.html"))
            .unwrap()
            .read_to_string(&mut page)
            .unwrap();
        let doc = xml(&page);
        let h = doc.descendants().find(|n| n.has_tag_name("h2")).unwrap();
        titles.push(h.text().unwrap().trim().to_owned());
    }
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("export");
    let result = command(&src, &out)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let labels: Vec<_> = titles.iter().map(String::as_str).collect();
    verify(&out.join("book.epub"), &text, &labels, true);
    assert!(fs::read_to_string(src).unwrap() == text);
}
