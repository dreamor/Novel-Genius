//! 从已分章的书籍写出 EPUB 2 / EPUB 3，正文不再经过排版或清洗规则。
//!
//! [`write_epub2`] 是 [`write_epub`] 以 [`ExportOptions::epub2_default`] 调用的
//! 薄包装，输出与旧版逐字节一致；EPUB3 额外提供 `nav.xhtml`（`epub:type="toc"`）、
//! `dcterms:modified` 与图片封面 `properties="cover-image"`，NCX 兼容可开关。

use std::fmt;
use std::io::{self, BufWriter, Seek, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::chapter::Book;
use crate::epub_style::StyleOptions;
use crate::{Error, Result};

const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

/// 图片封面追加的样式：居中且随页面缩放，不影响文字封面的旧 CSS。
const IMAGE_COVER_CSS: &str = ".cover { text-align: center; margin: 0; }
.cover img { max-width: 100%; }
";

/// EPUB 包版本。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EpubVersion {
    /// EPUB 2.0.1：OPF 2.0 + NCX + guide（旧版行为）。
    #[default]
    V2,
    /// EPUB 3：OPF 3.0 + nav.xhtml，NCX 可选保留兼容。
    V3,
}

/// 封面来源：文字封面（书名/作者排印）或整幅图片。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Cover {
    /// 文字封面，与旧版一致。
    #[default]
    Text,
    /// 图片封面：原始字节与 MIME（jpeg/png/gif/svg+xml）。
    Image { bytes: Vec<u8>, mime: String },
}

/// 导出选项。默认即旧版 EPUB2 行为。
#[derive(Debug, Clone, PartialEq)]
pub struct ExportOptions {
    /// 包版本。
    pub version: EpubVersion,
    /// 封面来源。
    pub cover: Cover,
    /// 排版样式（见 [`crate::epub_style`]）。
    pub style: StyleOptions,
    /// 是否附带 NCX（EPUB2 恒需要；EPUB3 为老阅读器兼容可选，默认保留）。
    pub include_ncx: bool,
}

impl ExportOptions {
    /// 与旧版 `write_epub2` 完全一致的默认选项。
    pub fn epub2_default() -> Self {
        Self {
            version: EpubVersion::V2,
            cover: Cover::Text,
            style: StyleOptions::default(),
            include_ncx: true,
        }
    }

    /// EPUB3 默认选项：文字封面、Simple 样式、保留 NCX 兼容。
    pub fn epub3_default() -> Self {
        Self {
            version: EpubVersion::V3,
            ..Self::epub2_default()
        }
    }
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self::epub2_default()
    }
}

/// 写入空的、位于起点的可寻址流。无章节、标题为空或有 XML 1.0 非法字符时，
/// 在写入 ZIP 前返回错误；不以替换字符掩盖正文损失。
pub fn write_epub2<W: Write + Seek>(writer: W, book: &Book<'_>) -> Result<()> {
    write_epub(writer, book, &ExportOptions::epub2_default())
}

/// 按选项写出 EPUB。所有校验（书名/章节/XML 合法字符/封面图片/样式参数）
/// 都发生在写入第一个 ZIP 字节之前，失败不留半成品。
pub fn write_epub<W: Write + Seek>(
    writer: W,
    book: &Book<'_>,
    options: &ExportOptions,
) -> Result<()> {
    let author = book.author.as_deref().filter(|s| !s.trim().is_empty());
    let cover_image = match &options.cover {
        Cover::Text => None,
        Cover::Image { bytes, mime } => Some((cover_ext(mime, bytes)?, mime.as_str(), bytes)),
    };
    validate_style(&options.style)?;
    let uid = identifier(book, author, &options.cover)?;
    let v3 = options.version == EpubVersion::V3;
    let mut zip = ZipWriter::new(writer);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;

    entry(&mut zip, "META-INF/container.xml", |w| {
        w.write_all(CONTAINER.as_bytes())
    })?;
    entry(&mut zip, "OEBPS/content.opf", |w| {
        opf(w, book, author, &uid, options, cover_image)
    })?;
    if options.include_ncx {
        entry(&mut zip, "OEBPS/toc.ncx", |w| ncx(w, book, &uid))?;
    }
    if v3 {
        entry(&mut zip, "OEBPS/nav.xhtml", |w| nav(w, book))?;
    }
    entry(&mut zip, "OEBPS/style.css", |w| {
        w.write_all(options.style.css().as_bytes())?;
        if cover_image.is_some() {
            w.write_all(IMAGE_COVER_CSS.as_bytes())?;
        }
        Ok(())
    })?;
    if let Some((ext, _, bytes)) = cover_image {
        entry(&mut zip, &format!("OEBPS/cover.{ext}"), |w| {
            w.write_all(bytes)
        })?;
    }
    entry(&mut zip, "OEBPS/cover.html", |w| {
        xhtml_start(w, &book.title, options.version)?;
        match cover_image {
            Some((ext, _, _)) => {
                writeln!(
                    w,
                    r#"<p class="cover"><img src="cover.{ext}" alt="{}"/></p>"#,
                    Xml(&book.title)
                )?;
            }
            None => {
                writeln!(w, "<h1>{}</h1>", Xml(&book.title))?;
                if let Some(name) = author {
                    writeln!(w, r#"<p class="author">{}</p>"#, Xml(name))?;
                }
            }
        }
        writeln!(w, "</body></html>")
    })?;
    entry(&mut zip, "OEBPS/book-toc.html", |w| {
        xhtml_start(w, "目录", options.version)?;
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
            xhtml_start(w, &chapter.title, options.version)?;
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

/// 校验封面图片并给出扩展名；只接受 EPUB 核心图片类型。
fn cover_ext(mime: &str, bytes: &[u8]) -> Result<&'static str> {
    if bytes.is_empty() {
        return Err(Error::Book("封面图片字节为空".into()));
    }
    match mime {
        "image/jpeg" => Ok("jpg"),
        "image/png" => Ok("png"),
        "image/gif" => Ok("gif"),
        "image/svg+xml" => Ok("svg"),
        other => Err(Error::Book(format!("不支持的封面图片类型: {other}"))),
    }
}

fn validate_style(style: &StyleOptions) -> Result<()> {
    if style.font_size_percent == 0 || style.line_height_percent == 0 {
        return Err(Error::Book("字号与行高百分比必须为正".into()));
    }
    for (label, value) in [
        ("首行缩进", style.indent_em),
        ("段距", style.paragraph_spacing_em),
    ] {
        if !value.is_finite() || value < 0.0 {
            return Err(Error::Book(format!("{label}不能为负数或非有限值")));
        }
    }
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

fn identifier(book: &Book<'_>, author: Option<&str>, cover: &Cover) -> Result<String> {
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
    if let Cover::Image { bytes, mime } = cover {
        field("封面 MIME", mime)?;
        for byte in bytes.iter().copied().chain([0xff]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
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

fn xhtml_start(w: &mut dyn Write, title: &str, version: EpubVersion) -> io::Result<()> {
    match version {
        EpubVersion::V2 => writeln!(
            w,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN">
<head><title>{}</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>"#,
            Xml(title)
        ),
        EpubVersion::V3 => writeln!(
            w,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN" lang="zh-CN">
<head><title>{}</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>"#,
            Xml(title)
        ),
    }
}

fn opf(
    w: &mut dyn Write,
    book: &Book<'_>,
    author: Option<&str>,
    uid: &str,
    options: &ExportOptions,
    cover_image: Option<(&str, &str, &Vec<u8>)>,
) -> io::Result<()> {
    let v3 = options.version == EpubVersion::V3;
    writeln!(
        w,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="{}" unique-identifier="bookid">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:identifier id="bookid">{uid}</dc:identifier>
  <dc:language>zh-CN</dc:language>
  <dc:title>{}</dc:title>"#,
        if v3 { "3.0" } else { "2.0" },
        Xml(&book.title)
    )?;
    if let Some(name) = author {
        writeln!(w, "  <dc:creator>{}</dc:creator>", Xml(name))?;
    }
    if v3 {
        writeln!(
            w,
            r#"  <meta property="dcterms:modified">{}</meta>"#,
            utc_timestamp()
        )?;
    }
    if cover_image.is_some() {
        writeln!(w, r#"  <meta name="cover" content="cover-image"/>"#)?;
    }
    writeln!(w, "</metadata>\n<manifest>")?;
    if options.include_ncx {
        writeln!(
            w,
            r#"  <item id="ncxtoc" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#
        )?;
    }
    if v3 {
        writeln!(
            w,
            r#"  <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#
        )?;
    }
    writeln!(
        w,
        r#"  <item id="css" href="style.css" media-type="text/css"/>"#
    )?;
    if let Some((ext, mime, _)) = cover_image {
        writeln!(
            w,
            r#"  <item id="cover-image" href="cover.{ext}" media-type="{}"{}/>"#,
            Xml(mime),
            if v3 {
                r#" properties="cover-image""#
            } else {
                ""
            }
        )?;
    }
    writeln!(
        w,
        r#"  <item id="cover" href="cover.html" media-type="application/xhtml+xml"/>
  <item id="htmltoc" href="book-toc.html" media-type="application/xhtml+xml"/>"#
    )?;
    for i in 0..book.chapters.len() {
        writeln!(
            w,
            r#"  <item id="chapter{i}" href="chapter{i}.html" media-type="application/xhtml+xml"/>"#
        )?;
    }
    if options.include_ncx {
        writeln!(w, "</manifest>\n<spine toc=\"ncxtoc\">")?;
    } else {
        writeln!(w, "</manifest>\n<spine>")?;
    }
    writeln!(
        w,
        r#"  <itemref idref="cover" linear="yes"/>
  <itemref idref="htmltoc" linear="yes"/>"#
    )?;
    for i in 0..book.chapters.len() {
        writeln!(w, r#"  <itemref idref="chapter{i}" linear="yes"/>"#)?;
    }
    writeln!(w, "</spine>")?;
    if !v3 {
        writeln!(
            w,
            r#"<guide>
  <reference type="cover" title="封面" href="cover.html"/>
  <reference type="toc" title="目录" href="book-toc.html"/>
  <reference type="text" title="正文" href="chapter0.html"/>
</guide>"#
        )?;
    }
    writeln!(w, "</package>")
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

/// EPUB3 导航文档：toc 与 NCX 保持同一顺序，另附 landmarks 替代旧 guide。
fn nav(w: &mut dyn Write, book: &Book<'_>) -> io::Result<()> {
    writeln!(
        w,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="zh-CN" lang="zh-CN">
<head><title>目录</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>
<nav epub:type="toc" id="toc">
<h1>目录</h1>
<ol>
<li><a href="cover.html">封面</a></li>
<li><a href="book-toc.html">目录</a></li>"#
    )?;
    for (i, chapter) in book.chapters.iter().enumerate() {
        writeln!(
            w,
            r#"<li><a href="chapter{i}.html">{}</a></li>"#,
            Xml(&chapter.title)
        )?;
    }
    writeln!(
        w,
        r#"</ol>
</nav>
<nav epub:type="landmarks">
<h2>导航</h2>
<ol>
<li><a epub:type="cover" href="cover.html">封面</a></li>
<li><a epub:type="toc" href="book-toc.html">目录</a></li>
<li><a epub:type="bodymatter" href="chapter0.html">正文</a></li>
</ol>
</nav>
</body></html>"#
    )
}

/// EPUB3 必需的 `dcterms:modified`（UTC，秒级，无外部时间依赖）。
fn utc_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (y, m, d) = civil_from_days((secs / 86400) as i64);
    let (h, mi, s) = (secs % 86400 / 3600, secs % 3600 / 60, secs % 60);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// 自 1970-01-01 起的天数转公历日期（Howard Hinnant civil_from_days）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chapter::Chapter;
    use crate::epub_style::Theme;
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

    fn write_with(options: &ExportOptions) -> Vec<u8> {
        let book = sample();
        let mut buf = Cursor::new(Vec::new());
        write_epub(&mut buf, &book, options).unwrap();
        buf.into_inner()
    }

    fn read_text(bytes: &[u8], path: &str) -> String {
        let mut zip = ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
        let mut s = String::new();
        zip.by_name(path).unwrap().read_to_string(&mut s).unwrap();
        s
    }

    #[test]
    fn epub2_wrapper_is_byte_identical_to_default_options() {
        let book = sample();
        let mut old = Cursor::new(Vec::new());
        write_epub2(&mut old, &book).unwrap();
        let new = write_with(&ExportOptions::epub2_default());
        assert_eq!(old.into_inner(), new);
        assert_eq!(ExportOptions::default(), ExportOptions::epub2_default());
    }

    #[test]
    fn epub3_nav_and_package() {
        let bytes = write_with(&ExportOptions::epub3_default());
        let package = read_text(&bytes, "OEBPS/content.opf");
        let opf = parse(&package);
        assert_eq!(opf.root_element().attribute("version"), Some("3.0"));
        // nav 声明与 dcterms:modified。
        let nav_item = opf
            .descendants()
            .find(|n| n.attribute("id") == Some("nav"))
            .unwrap();
        assert_eq!(nav_item.attribute("properties"), Some("nav"));
        assert_eq!(nav_item.attribute("href"), Some("nav.xhtml"));
        assert!(opf
            .descendants()
            .any(|n| n.attribute("property") == Some("dcterms:modified")
                && n.text().is_some_and(|t| t.ends_with('Z') && t.len() == 20)));
        // NCX 默认保留，spine 顺序与 EPUB2 一致。
        let spine = opf.descendants().filter_map(|n| n.attribute("idref"));
        assert!(spine.eq(["cover", "htmltoc", "chapter0", "chapter1"]));
        assert!(opf
            .descendants()
            .any(|n| n.attribute("toc") == Some("ncxtoc")));
        let nav = read_text(&bytes, "OEBPS/nav.xhtml");
        let doc = parse(&nav);
        let toc = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("nav")
                    && n.attribute(("http://www.idpf.org/2007/ops", "type")) == Some("toc")
            })
            .unwrap();
        let links: Vec<_> = toc
            .descendants()
            .filter(|n| n.has_tag_name("a"))
            .map(|n| n.attribute("href").unwrap())
            .collect();
        assert_eq!(
            links,
            [
                "cover.html",
                "book-toc.html",
                "chapter0.html",
                "chapter1.html"
            ]
        );
        assert!(doc.descendants().any(|n| {
            n.has_tag_name("nav")
                && n.attribute(("http://www.idpf.org/2007/ops", "type")) == Some("landmarks")
        }));
        // 章节仍是 XHTML，且保留物理行。
        let page = read_text(&bytes, "OEBPS/chapter0.html");
        let doc = parse(&page);
        assert_eq!(
            doc.descendants()
                .find(|n| n.has_tag_name("h2"))
                .unwrap()
                .text(),
            Some("序 <一>")
        );
        let lines = doc
            .descendants()
            .filter(|n| n.has_tag_name("p"))
            .map(|n| n.text().unwrap_or_default());
        assert!(lines.eq(sample().chapters[0].body.lines()));
    }

    #[test]
    fn epub3_can_drop_ncx() {
        let options = ExportOptions {
            include_ncx: false,
            ..ExportOptions::epub3_default()
        };
        let bytes = write_with(&options);
        let mut zip = ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
        assert!(zip.by_name("OEBPS/toc.ncx").is_err());
        let package = read_text(&bytes, "OEBPS/content.opf");
        let opf = parse(&package);
        assert!(!opf.descendants().any(|n| n.attribute("toc").is_some()));
        assert!(!opf
            .descendants()
            .any(|n| n.attribute("id") == Some("ncxtoc")));
        assert!(opf.descendants().any(|n| n.attribute("id") == Some("nav")));
    }

    fn png_cover() -> Cover {
        Cover::Image {
            bytes: b"\x89PNG-fake-bytes".to_vec(),
            mime: "image/png".into(),
        }
    }

    #[test]
    fn image_cover_epub2_manifest_and_page() {
        let options = ExportOptions {
            cover: png_cover(),
            ..ExportOptions::epub2_default()
        };
        let bytes = write_with(&options);
        let mut zip = ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
        let mut raw = Vec::new();
        zip.by_name("OEBPS/cover.png")
            .unwrap()
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(raw, b"\x89PNG-fake-bytes");
        let package = read_text(&bytes, "OEBPS/content.opf");
        let opf = parse(&package);
        assert!(opf
            .descendants()
            .any(|n| n.attribute("name") == Some("cover")
                && n.attribute("content") == Some("cover-image")));
        let item = opf
            .descendants()
            .find(|n| n.attribute("id") == Some("cover-image"))
            .unwrap();
        assert_eq!(item.attribute("href"), Some("cover.png"));
        assert_eq!(item.attribute("media-type"), Some("image/png"));
        assert_eq!(item.attribute("properties"), None); // EPUB2 不用 properties
        let cover = read_text(&bytes, "OEBPS/cover.html");
        let doc = parse(&cover);
        let img = doc.descendants().find(|n| n.has_tag_name("img")).unwrap();
        assert_eq!(img.attribute("src"), Some("cover.png"));
        assert_eq!(img.attribute("alt"), Some("甲<&>乙"));
        let css = read_text(&bytes, "OEBPS/style.css");
        assert!(css.contains(".cover img { max-width: 100%; }"));
    }

    #[test]
    fn image_cover_epub3_properties() {
        let options = ExportOptions {
            cover: Cover::Image {
                bytes: b"jpeg-bytes".to_vec(),
                mime: "image/jpeg".into(),
            },
            ..ExportOptions::epub3_default()
        };
        let bytes = write_with(&options);
        let package = read_text(&bytes, "OEBPS/content.opf");
        let opf = parse(&package);
        let item = opf
            .descendants()
            .find(|n| n.attribute("id") == Some("cover-image"))
            .unwrap();
        assert_eq!(item.attribute("href"), Some("cover.jpg"));
        assert_eq!(item.attribute("media-type"), Some("image/jpeg"));
        assert_eq!(item.attribute("properties"), Some("cover-image"));
        // 兼容老阅读器的 meta 也保留。
        assert!(opf
            .descendants()
            .any(|n| n.attribute("name") == Some("cover")
                && n.attribute("content") == Some("cover-image")));
        let cover = read_text(&bytes, "OEBPS/cover.html");
        assert!(parse(&cover)
            .descendants()
            .any(|n| n.has_tag_name("img") && n.attribute("src") == Some("cover.jpg")));
    }

    #[test]
    fn bad_cover_or_style_fails_before_writing() {
        let book = sample();
        for cover in [
            Cover::Image {
                bytes: Vec::new(),
                mime: "image/png".into(),
            },
            Cover::Image {
                bytes: b"x".to_vec(),
                mime: "image/webp".into(),
            },
        ] {
            let mut buf = Cursor::new(Vec::new());
            let options = ExportOptions {
                cover,
                ..ExportOptions::epub2_default()
            };
            assert!(matches!(
                write_epub(&mut buf, &book, &options),
                Err(Error::Book(_))
            ));
            assert!(buf.get_ref().is_empty());
        }
        let mut buf = Cursor::new(Vec::new());
        let options = ExportOptions {
            style: StyleOptions {
                indent_em: -1.0,
                ..StyleOptions::default()
            },
            ..ExportOptions::epub2_default()
        };
        assert!(matches!(
            write_epub(&mut buf, &book, &options),
            Err(Error::Book(_))
        ));
        assert!(buf.get_ref().is_empty());
    }

    #[test]
    fn style_options_reach_style_css() {
        let default_css = read_text(
            &write_with(&ExportOptions::epub2_default()),
            "OEBPS/style.css",
        );
        assert_eq!(default_css, StyleOptions::default().css());
        let options = ExportOptions {
            style: StyleOptions {
                font_size_percent: 115,
                line_height_percent: 200,
                margin_top_px: 8,
                indent_em: 2.0,
                theme: Theme::Classic,
                ..StyleOptions::default()
            },
            ..ExportOptions::epub3_default()
        };
        let css = read_text(&write_with(&options), "OEBPS/style.css");
        for needle in [
            "font-size: 115%;",
            "line-height: 2;",
            "margin: 8px 4% 0;",
            "text-indent: 2em;",
            "border-bottom:",
        ] {
            assert!(css.contains(needle), "缺少 {needle}\n{css}");
        }
    }

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(59), (1970, 3, 1));
        assert_eq!(civil_from_days(18262), (2020, 1, 1));
        assert_eq!(civil_from_days(19723), (2024, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }
}
