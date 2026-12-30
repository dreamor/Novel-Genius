//! 回读本程序生成的 EPUB，与确认过的书逐章比对。不替代 EPUBCheck 的规范校验。
use crate::{
    epub::{EpubVersion, ExportOptions},
    model::OwnedBook,
    Error, Result,
};
use roxmltree::{Document, Node, ParsingOptions};
use std::{collections::HashMap, fs::File, io::Read, path::Path};
use zip::{CompressionMethod, ZipArchive};

fn mismatch(part: &str) -> Error {
    Error::Book(format!("EPUB 回读不一致：{part}"))
}

/// 递归校验 XHTML 子元素与期望一致：插图 src/alt、`<br>`、成对强调标签
/// （标签内可嵌套插图/`<br>`，逐层比对子元素）。文本总量另由全文 descendants 校验。
fn matches_child(n: Node<'_, '_>, child: &crate::epub::ExpectedChild) -> bool {
    use crate::epub::ExpectedChild::*;
    match child {
        Img { href, alt } => {
            n.has_tag_name("img")
                && n.attribute("src") == Some(href.as_str())
                && n.attribute("alt") == Some(alt.as_str())
                && n.first_element_child().is_none()
        }
        Br => n.has_tag_name("br") && n.first_element_child().is_none(),
        Tag {
            name,
            inner_text,
            inner,
        } => {
            if !n.has_tag_name(name.as_str()) {
                return false;
            }
            // 强调范围校验：标签内全文须与期望一致（同文字不同强调范围须失败）。
            let tag_text: String = n
                .descendants()
                .filter(|d| d.is_text())
                .filter_map(|d| d.text())
                .collect();
            if tag_text != *inner_text {
                return false;
            }
            let elems: Vec<_> = n.children().filter(Node::is_element).collect();
            elems.len() == inner.len()
                && elems.iter().zip(inner).all(|(c, ec)| matches_child(*c, ec))
        }
    }
}

// 一次只解压、解析一个 XML 条目。错误只含固定文件名和位置，不带原文或解析器片段。
fn check_xml(
    zip: &mut ZipArchive<File>,
    name: &str,
    check: impl FnOnce(Node<'_, '_>) -> bool,
) -> Result<()> {
    let mut xml = String::new();
    zip.by_name(name)
        .map_err(|_| mismatch(name))?
        .read_to_string(&mut xml)
        .map_err(|_| mismatch(name))?;
    let doc = Document::parse_with_options(
        &xml,
        ParsingOptions {
            // 输出带 XHTML 1.1 / NCX 的 DOCTYPE；不提供外部实体解析器。
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|_| mismatch(name))?;
    if !check(doc.root_element()) {
        return Err(mismatch(name));
    }
    Ok(())
}

fn package(root: Node<'_, '_>, book: &OwnedBook, v3: bool, ncx: bool) -> bool {
    let find = |tag: &str| root.children().find(|n| n.has_tag_name(tag));
    let (Some(meta), Some(manifest), Some(spine)) =
        (find("metadata"), find("manifest"), find("spine"))
    else {
        return false;
    };
    const DC: &str = "http://purl.org/dc/elements/1.1/";
    let fields = |tag: &'static str| {
        meta.children()
            .filter(move |n| n.has_tag_name((DC, tag)))
            .map(|n| n.text().unwrap_or_default())
    };
    let author = book.author.as_deref().filter(|s| !s.trim().is_empty());
    if !root.has_tag_name("package")
        || root.attribute("version") != Some(if v3 { "3.0" } else { "2.0" })
        || !fields("title").eq([book.title.as_str()])
        || !fields("creator").eq(author)
        || spine.attribute("toc") != ncx.then_some("ncxtoc")
    {
        return false;
    }
    let mut items = HashMap::new();
    for item in manifest.children().filter(Node::is_element) {
        let (Some(id), Some(href)) = (item.attribute("id"), item.attribute("href")) else {
            return false;
        };
        if !item.has_tag_name("item") || items.insert(id, href).is_some() {
            return false;
        }
        if v3 && id == "nav" && item.attribute("properties") != Some("nav") {
            return false;
        }
    }
    if (v3 && items.get("nav") != Some(&"nav.xhtml"))
        || (ncx && items.get("ncxtoc") != Some(&"toc.ncx"))
    {
        return false;
    }
    let mut refs = spine.children().filter(Node::is_element);
    let mut next = |id: &str, target: &str| {
        items.get(id) == Some(&target)
            && refs.next().is_some_and(|n| {
                n.has_tag_name("itemref")
                    && n.attribute("idref") == Some(id)
                    && n.attribute("linear") != Some("no")
            })
    };
    next("cover", "cover.html")
        && next("htmltoc", "book-toc.html")
        && (0..book.chapters.len())
            .all(|i| next(&format!("chapter{i}"), &format!("chapter{i}.html")))
        && refs.next().is_none()
}

/// 由确认的层级独立算出每个节点的实际深度；没有卷时章是根节点，不能直接比较 level。
fn navigation(root: Node<'_, '_>, book: &OwnedBook, ncx: bool, front: bool) -> bool {
    let tag = if ncx { "navPoint" } else { "li" };
    let mut links = root.descendants().filter(|n| n.has_tag_name(tag)).map(|n| {
        let depth = n.ancestors().filter(|a| a.has_tag_name(tag)).count();
        let child = |name: &str| n.children().find(|c| c.has_tag_name(name));
        if ncx {
            let title = child("navLabel")?.first_element_child()?.text()?;
            Some((depth, title, child("content")?.attribute("src")?))
        } else {
            let a = child("a")?;
            Some((depth, a.text()?, a.attribute("href")?))
        }
    });
    if front
        && (links.next() != Some(Some((1, "封面", "cover.html")))
            || links.next() != Some(Some((1, "目录", "book-toc.html"))))
    {
        return false;
    }
    let mut levels = Vec::new();
    for (i, c) in book.chapters.iter().enumerate() {
        while levels.last().is_some_and(|&level| level >= c.level) {
            levels.pop();
        }
        levels.push(c.level);
        // 与 epub::toc_target 同口径：卷无 heading 且**无卷首正文**才指向下一章；
        // 有卷首正文时指向自身（卷首正文可达）。
        let virtual_volume = c.level == 0
            && c.heading.is_none()
            && c.body.trim().is_empty()
            && book.chapters.get(i + 1).is_some_and(|next| next.level > 0);
        let target = format!("chapter{}.html", i + usize::from(virtual_volume));
        if links.next() != Some(Some((levels.len(), c.title.as_str(), target.as_str()))) {
            return false;
        }
    }
    links.next().is_none()
}

/// 检查 ZIP 入口、OPF 元数据和阅读顺序、各份目录、章节标题和逐段正文（含空段和缩进）。
pub fn epub(path: &Path, book: &OwnedBook, options: &ExportOptions) -> Result<()> {
    let mut zip = ZipArchive::new(File::open(path)?)?;
    {
        let mut first = zip.by_index(0)?;
        let mut mime = String::new();
        first.read_to_string(&mut mime)?;
        if first.name()? != "mimetype"
            || first.compression() != CompressionMethod::Stored
            || mime != "application/epub+zip"
        {
            return Err(mismatch("mimetype"));
        }
    }
    check_xml(&mut zip, "META-INF/container.xml", |root| {
        root.descendants()
            .find(|n| n.has_tag_name("rootfile"))
            .and_then(|n| n.attribute("full-path"))
            == Some("OEBPS/content.opf")
    })?;
    let v3 = options.version == EpubVersion::V3;
    let ncx = !v3 || options.include_ncx;
    check_xml(&mut zip, "OEBPS/content.opf", |root| {
        package(root, book, v3, ncx)
    })?;
    check_xml(&mut zip, "OEBPS/cover.html", |root| {
        root.has_tag_name("html")
    })?;
    check_xml(&mut zip, "OEBPS/book-toc.html", |root| {
        navigation(root, book, false, false)
    })?;
    if ncx {
        check_xml(&mut zip, "OEBPS/toc.ncx", |root| {
            root.children()
                .find(|n| n.has_tag_name("navMap"))
                .is_some_and(|map| navigation(map, book, true, true))
        })?;
    }
    if v3 {
        check_xml(&mut zip, "OEBPS/nav.xhtml", |root| {
            root.descendants()
                .find(|n| {
                    n.has_tag_name("nav")
                        && n.attribute(("http://www.idpf.org/2007/ops", "type")) == Some("toc")
                })
                .is_some_and(|nav| navigation(nav, book, false, true))
        })?;
    }
    let images = crate::epub::collect_images(&book.as_book(), options.image_base.as_deref());
    for (i, c) in book.chapters.iter().enumerate() {
        check_xml(&mut zip, &format!("OEBPS/chapter{i}.html"), |root| {
            let Some(body) = root.children().find(|n| n.has_tag_name("body")) else {
                return false;
            };
            let mut nodes = body.children().filter(Node::is_element);
            // 标题段：无子元素、文本即标题。
            let title_ok = nodes.next().is_some_and(|n| {
                n.has_tag_name("h2")
                    && n.first_element_child().is_none()
                    && n.text().unwrap_or_default() == c.title
            });
            if !title_ok {
                return false;
            }
            // 正文段：计入插图 <img>，纯文本与按序 img(src/alt) 均须与期望一致。
            let lines_ok = c.body.split_terminator('\n').all(|line| {
                let (expected_text, expected_children) =
                    crate::epub::line_expectation(line, &images);
                let Some(p) = nodes.next() else {
                    return false;
                };
                if !p.has_tag_name("p") {
                    return false;
                }
                let full_text: String = p
                    .descendants()
                    .filter(|d| d.is_text())
                    .filter_map(|d| d.text())
                    .collect();
                if full_text != expected_text {
                    return false;
                }
                let elems: Vec<_> = p.children().filter(Node::is_element).collect();
                elems.len() == expected_children.len()
                    && elems
                        .iter()
                        .zip(&expected_children)
                        .all(|(n, child)| matches_child(*n, child))
            });
            lines_ok && nodes.next().is_none()
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::write_epub;

    #[test]
    fn broken_ncx_jump_fails_even_when_all_pages_are_present() {
        use std::io::{Cursor, Write};
        let book = OwnedBook::from_text("第1章 起\n甲\n第2章 承\n乙", "书", None, None).unwrap();
        let options = ExportOptions::epub3_default();
        let mut buf = Cursor::new(Vec::new());
        write_epub(&mut buf, &book.as_book(), &options).unwrap();
        let mut src = ZipArchive::new(buf).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.epub");
        let mut dst = zip::ZipWriter::new(File::create(&path).unwrap());
        for i in 0..src.len() {
            let mut entry = src.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if name == "OEBPS/toc.ncx" {
                dst.start_file(&name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                let mut xml = String::new();
                entry.read_to_string(&mut xml).unwrap();
                dst.write_all(xml.replace("chapter1.html", "chapter0.html").as_bytes())
                    .unwrap();
            } else {
                dst.raw_copy_file(entry).unwrap();
            }
        }
        dst.finish().unwrap();
        let msg = epub(&path, &book, &options).unwrap_err().to_string();
        assert!(msg.contains("toc.ncx"));
    }

    #[test]
    fn round_trip_and_detect_divergent_books() {
        let mut book =
            OwnedBook::from_text("第1章 起\n甲\n第2章 承\n乙", "<&>书", Some("A & B"), None)
                .unwrap();
        book.chapters[0].level = 0;
        book.chapters[0].heading = None;
        book.chapters[0].body.clear();
        book.chapters[1].body = "　　私有正文 & <>\n\n\t尾段  ".into();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        for options in [
            ExportOptions::epub2_default(),
            ExportOptions::epub3_default(),
            ExportOptions {
                include_ncx: false,
                ..ExportOptions::epub3_default()
            },
        ] {
            write_epub(File::create(&path).unwrap(), &book.as_book(), &options).unwrap();
            epub(&path, &book, &options).unwrap();
            let mut other = book.clone();
            other.author = None;
            assert!(epub(&path, &other, &options).is_err());
            other = book.clone();
            other.chapters[0].level = 1;
            assert!(epub(&path, &other, &options).is_err());
            other = book.clone();
            other.chapters[1].body.pop();
            let msg = epub(&path, &other, &options).unwrap_err().to_string();
            assert!(msg.contains("chapter1.html") && !msg.contains("私有正文"));
            other.chapters.pop();
            assert!(epub(&path, &other, &options).is_err());
        }
    }
}
