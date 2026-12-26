//! 从已分章的书籍写出 EPUB 2，正文不再经过排版或清洗规则。

use std::fmt;
use std::io::{self, BufWriter, Seek, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::chapter::Book;
use crate::{Error, Result};

const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

const STYLE: &str = r#"body { margin: 0 4%; line-height: 1.6; }
h1, h2 { text-align: center; line-height: 1.4; }
h1 { margin: 3em 0 1em; font-size: 2em; }
h2 { margin: 1.5em 0; font-size: 1.3em; }
p { margin: 0.3em 0; min-height: 1.6em; text-indent: 0; white-space: pre-wrap; }
.author { text-align: center; }
ol { padding-left: 2.5em; }
li { margin: 0.5em 0; }
"#;

/// 写入空的、位于起点的可寻址流。无章节、标题为空或有 XML 1.0 非法字符时，
/// 在写入 ZIP 前返回错误；不以替换字符掩盖正文损失。
pub fn write_epub2<W: Write + Seek>(writer: W, book: &Book<'_>) -> Result<()> {
    let author = book.author.as_deref().filter(|s| !s.trim().is_empty());
    let uid = identifier(book, author)?;
    let mut zip = ZipWriter::new(writer);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;

    entry(&mut zip, "META-INF/container.xml", |w| {
        w.write_all(CONTAINER.as_bytes())
    })?;
    entry(&mut zip, "OEBPS/content.opf", |w| {
        opf(w, book, author, &uid)
    })?;
    entry(&mut zip, "OEBPS/toc.ncx", |w| ncx(w, book, &uid))?;
    entry(&mut zip, "OEBPS/style.css", |w| {
        w.write_all(STYLE.as_bytes())
    })?;
    entry(&mut zip, "OEBPS/cover.html", |w| {
        xhtml_start(w, &book.title)?;
        writeln!(w, "<h1>{}</h1>", Xml(&book.title))?;
        if let Some(name) = author {
            writeln!(w, r#"<p class="author">{}</p>"#, Xml(name))?;
        }
        writeln!(w, "</body></html>")
    })?;
    entry(&mut zip, "OEBPS/book-toc.html", |w| {
        xhtml_start(w, "目录")?;
        writeln!(w, "<h2>目录</h2><ol>")?;
        for (i, chapter) in book.chapters.iter().enumerate() {
            writeln!(
                w,
                r#"<li><a href="chapter{i}.html">{}</a></li>"#,
                Xml(&chapter.title)
            )?;
        }
        writeln!(w, "</ol></body></html>")
    })?;
    for (i, chapter) in book.chapters.iter().enumerate() {
        entry(&mut zip, &format!("OEBPS/chapter{i}.html"), |w| {
            xhtml_start(w, &chapter.title)?;
            writeln!(w, r#"<h2 id="title">{}</h2>"#, Xml(&chapter.title))?;
            // LF 结束一条物理行，不凭空增加末段；空正文无段，单个 LF 是一个空段。
            for line in chapter.body.split_terminator('\n') {
                writeln!(w, "<p>{}</p>", Xml(line))?;
            }
            writeln!(w, "</body></html>")
        })?;
    }
    zip.finish()?.flush()?;
    Ok(())
}

fn entry<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    name: &str,
    render: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> Result<()> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(name, options)?;
    let mut out = BufWriter::new(zip);
    render(&mut out)?;
    out.flush()?;
    Ok(())
}

fn identifier(book: &Book<'_>, author: Option<&str>) -> Result<String> {
    if book.title.trim().is_empty() || book.chapters.is_empty() {
        return Err(Error::Book("EPUB 需要书名和至少一章".into()));
    }
    // 固定 FNV-1a 64 位内容指纹，字段用 UTF-8 不可能出现的 0xff 分隔。
    let mut hash = 0xcbf29ce484222325_u64;
    let mut field = |label: &str, text: &str| -> Result<()> {
        for (offset, ch) in text.char_indices() {
            if !matches!(ch, '\t' | '\n' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..=char::MAX) {
                return Err(Error::Book(format!(
                    "{label} 字节偏移 {offset} 含 XML 1.0 非法字符 U+{:04X}",
                    ch as u32
                )));
            }
        }
        for byte in text.bytes().chain([0xff]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        Ok(())
    };
    field("书名", &book.title)?;
    field("作者", author.unwrap_or_default())?;
    for (i, chapter) in book.chapters.iter().enumerate() {
        if chapter.title.trim().is_empty() {
            return Err(Error::Book(format!("chapter{i} 缺少标题")));
        }
        field(&format!("chapter{i} 标题"), &chapter.title)?;
        field(&format!("chapter{i} 正文"), chapter.body)?;
    }
    Ok(format!("novel-genius-{hash:016x}"))
}

/// 将已校验的文本直接转义到输出流，不构造整章副本。
struct Xml<'a>(&'a str);

impl fmt::Display for Xml<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut start = 0;
        for (i, ch) in self.0.char_indices() {
            let entity = match ch {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                '\'' => "&apos;",
                '\r' => "&#13;",
                _ => continue,
            };
            f.write_str(&self.0[start..i])?;
            f.write_str(entity)?;
            start = i + ch.len_utf8();
        }
        f.write_str(&self.0[start..])
    }
}

fn xhtml_start(w: &mut dyn Write, title: &str) -> io::Result<()> {
    writeln!(
        w,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN">
<head><title>{}</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>"#,
        Xml(title)
    )
}

fn opf(w: &mut dyn Write, book: &Book<'_>, author: Option<&str>, uid: &str) -> io::Result<()> {
    writeln!(
        w,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="bookid">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:identifier id="bookid">{uid}</dc:identifier>
  <dc:language>zh-CN</dc:language>
  <dc:title>{}</dc:title>"#,
        Xml(&book.title)
    )?;
    if let Some(name) = author {
        writeln!(w, "  <dc:creator>{}</dc:creator>", Xml(name))?;
    }
    writeln!(
        w,
        r#"</metadata>
<manifest>
  <item id="ncxtoc" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
  <item id="css" href="style.css" media-type="text/css"/>
  <item id="cover" href="cover.html" media-type="application/xhtml+xml"/>
  <item id="htmltoc" href="book-toc.html" media-type="application/xhtml+xml"/>"#
    )?;
    for i in 0..book.chapters.len() {
        writeln!(
            w,
            r#"  <item id="chapter{i}" href="chapter{i}.html" media-type="application/xhtml+xml"/>"#
        )?;
    }
    writeln!(
        w,
        r#"</manifest>
<spine toc="ncxtoc">
  <itemref idref="cover" linear="yes"/>
  <itemref idref="htmltoc" linear="yes"/>"#
    )?;
    for i in 0..book.chapters.len() {
        writeln!(w, r#"  <itemref idref="chapter{i}" linear="yes"/>"#)?;
    }
    writeln!(
        w,
        r#"</spine>
<guide>
  <reference type="cover" title="封面" href="cover.html"/>
  <reference type="toc" title="目录" href="book-toc.html"/>
  <reference type="text" title="正文" href="chapter0.html"/>
</guide>
</package>"#
    )
}

fn ncx(w: &mut dyn Write, book: &Book<'_>, uid: &str) -> io::Result<()> {
    writeln!(
        w,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1" xml:lang="zh-CN">
<head>
  <meta name="dtb:uid" content="{uid}"/>
  <meta name="dtb:depth" content="1"/>
  <meta name="dtb:totalPageCount" content="0"/>
  <meta name="dtb:maxPageNumber" content="0"/>
</head>
<docTitle><text>{}</text></docTitle>
<navMap>"#,
        Xml(&book.title)
    )?;
    let mut point = |order: usize, target: &str, title: &str| {
        writeln!(
            w,
            r#"  <navPoint id="nav{order}" playOrder="{order}"><navLabel><text>{}</text></navLabel><content src="{target}"/></navPoint>"#,
            Xml(title)
        )
    };
    point(1, "cover.html", "封面")?;
    point(2, "book-toc.html", "目录")?;
    for (i, chapter) in book.chapters.iter().enumerate() {
        point(i + 3, &format!("chapter{i}.html"), &chapter.title)?;
    }
    writeln!(w, "</navMap></ncx>")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chapter::Chapter;
    use roxmltree::{Document, ParsingOptions};
    use std::io::{Cursor, Read};
    use zip::ZipArchive;

    fn sample() -> Book<'static> {
        Book {
            title: "甲<&>乙".into(),
            author: Some("A & B".into()),
            chapters: vec![
                Chapter {
                    title: "序 <一>".into(),
                    heading: Some("  序 <一>\n"),
                    body: "\t　<&>\"'  \n\n \t\n末行\n",
                },
                Chapter {
                    title: "终".into(),
                    heading: None,
                    body: "",
                },
            ],
        }
    }

    fn parse(s: &str) -> Document<'_> {
        Document::parse_with_options(
            s,
            ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn package_and_navigation_agree() {
        let book = sample();
        let mut buf = Cursor::new(Vec::new());
        write_epub2(&mut buf, &book).unwrap();
        let bytes = buf.get_ref();
        assert_eq!(&bytes[28..30], &[0, 0]); // 本地文件头 extra field length
        assert_eq!(&bytes[30..58], b"mimetypeapplication/epub+zip");
        let mut zip = ZipArchive::new(buf).unwrap();
        let method = zip.by_index(0).unwrap().compression();
        assert_eq!(method, CompressionMethod::Stored);
        let mut read = |path: &str| {
            let mut s = String::new();
            zip.by_name(path).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        let container = read("META-INF/container.xml");
        let doc = parse(&container);
        let root = doc
            .descendants()
            .find(|n| n.has_tag_name("rootfile"))
            .unwrap();
        assert_eq!(root.attribute("full-path"), Some("OEBPS/content.opf"));

        let package = read("OEBPS/content.opf");
        let opf = parse(&package);
        let id = opf
            .descendants()
            .find(|n| n.has_tag_name("identifier"))
            .unwrap()
            .text()
            .unwrap();
        let spine = opf.descendants().filter_map(|n| n.attribute("idref"));
        assert!(spine.eq(["cover", "htmltoc", "chapter0", "chapter1"]));
        let nav = read("OEBPS/toc.ncx");
        let ncx = parse(&nav);
        assert!(ncx
            .descendants()
            .any(|n| n.attribute("name") == Some("dtb:uid") && n.attribute("content") == Some(id)));
        let targets = ncx.descendants().filter_map(|n| n.attribute("src"));
        assert!(targets.eq([
            "cover.html",
            "book-toc.html",
            "chapter0.html",
            "chapter1.html"
        ]));
        let toc = read("OEBPS/book-toc.html");
        let html = parse(&toc);
        let links = html
            .descendants()
            .filter(|n| n.has_tag_name("a"))
            .map(|n| (n.attribute("href").unwrap(), n.text().unwrap()));
        assert!(links.eq([("chapter0.html", "序 <一>"), ("chapter1.html", "终")]));
        let cover = read("OEBPS/cover.html");
        assert!(parse(&cover)
            .descendants()
            .any(|n| n.text() == Some("A & B")));
        for (i, chapter) in book.chapters.iter().enumerate() {
            let page = read(&format!("OEBPS/chapter{i}.html"));
            let doc = parse(&page);
            let heading = doc.descendants().find(|n| n.has_tag_name("h2")).unwrap();
            assert_eq!(heading.text(), Some(chapter.title.as_str()));
            let lines = doc
                .descendants()
                .filter(|n| n.has_tag_name("p"))
                .map(|n| n.text().unwrap_or_default());
            assert!(lines.eq(chapter.body.lines()));
        }
    }

    #[test]
    fn illegal_xml_fails_before_writing() {
        let mut book = sample();
        book.chapters[1].body = "甲\0乙";
        let mut buf = Cursor::new(Vec::new());
        assert!(matches!(write_epub2(&mut buf, &book), Err(Error::Book(_))));
        assert!(buf.get_ref().is_empty());
    }
}
