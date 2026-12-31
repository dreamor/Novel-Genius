//! 回读本程序生成的 EPUB，与确认过的书逐章比对。不替代 EPUBCheck 的规范校验。
use crate::{
    epub::{EpubVersion, ExportOptions},
    model::OwnedBook,
    Error, Result,
};
use roxmltree::{Document, Node, ParsingOptions};
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read, Seek},
    path::Path,
};
use zip::{CompressionMethod, ZipArchive};

fn mismatch(part: &str) -> Error {
    Error::Book(format!("EPUB 回读不一致：{part}"))
}

/// 把实际 XHTML 段落的行内结构序列化为规范串：文本/插图/强调/换行**按出现顺序**，
/// 强调递归，相邻文本合并。与期望规范串逐字比较可识别「同文字、不同插图/强调位置」
/// （R12 P1-03）——分离比较纯文本与元素列表会放过位置变化。
fn actual_inline_tree(node: Node<'_, '_>) -> Vec<crate::epub::InlineNode> {
    use crate::epub::InlineNode;
    let mut nodes = Vec::new();
    let mut text = String::new();
    for child in node.children() {
        if child.is_text() {
            text.push_str(child.text().unwrap_or(""));
        } else if child.is_element() {
            if !text.is_empty() {
                nodes.push(InlineNode::Text(std::mem::take(&mut text)));
            }
            let name = child.tag_name().name();
            match name {
                "img" => nodes.push(InlineNode::Image {
                    src: child.attribute("src").unwrap_or("").to_owned(),
                    alt: child.attribute("alt").unwrap_or("").to_owned(),
                }),
                "br" => nodes.push(InlineNode::Break),
                _ => nodes.push(InlineNode::Element {
                    name: name.to_owned(),
                    children: actual_inline_tree(child),
                }),
            }
        }
    }
    if !text.is_empty() {
        nodes.push(InlineNode::Text(text));
    }
    nodes
}

// 一次只解压、解析一个 XML 条目。错误只含固定文件名和位置，不带原文或解析器片段。
fn check_xml<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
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

/// R14/6.2：核对 ZIP 内某资源条目的**实际字节**与制作时收集的资源一致。
/// XHTML 正确指向 `images/imgN.png` 不等于该图片内容正确——条目缺失或内容被
/// 替换/损坏都须失败。摘要比较避免大图片逐字节常驻两份。
fn check_resource_bytes<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    expected: &[u8],
) -> Result<()> {
    let mut actual = Vec::new();
    zip.by_name(name)
        .map_err(|_| mismatch(name))?
        .read_to_end(&mut actual)
        .map_err(|_| mismatch(name))?;
    if crate::batch::hash_bytes(&actual) != crate::batch::hash_bytes(expected) {
        return Err(mismatch(&format!("{name} 资源内容")));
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
/// 回读校验 EPUB，返回**实际验证那份内容**的 FNV-1a 摘要（R12 P1-02）。
/// 一次性读取文件字节，验证与摘要建立在同一份数据上——避免验证读第一份、
/// 摘要读第二份（期间被替换）导致记录了未经验证的内容。读取/验证失败不返回摘要。
pub fn epub(path: &Path, book: &OwnedBook, options: &ExportOptions) -> Result<u64> {
    let bytes = fs::read(path)?;
    epub_bytes(&bytes, book, options)
}

/// 验证给定 EPUB 字节并返回这份内容的摘要（R13：验证与摘要同份数据，调用方可据此
/// 建立不可变转换输入快照）。读取/验证失败不返回摘要。
pub fn epub_bytes(bytes: &[u8], book: &OwnedBook, options: &ExportOptions) -> Result<u64> {
    let mut zip = ZipArchive::new(Cursor::new(bytes.to_vec()))?;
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
            // 正文段：按完整行内结构（文本/插图/强调/换行的顺序与嵌套）逐字比较，
            // 插图/强调位置变化须失败（R12 P1-03）。
            let lines_ok = c.body.split_terminator('\n').all(|line| {
                let expected = crate::epub::line_inline_tree(line, &images);
                let Some(p) = nodes.next() else {
                    return false;
                };
                p.has_tag_name("p") && actual_inline_tree(p) == expected
            });
            lines_ok && nodes.next().is_none()
        })?;
    }
    // R14/6.2：回读不止核对插图引用结构，还须核对 ZIP 内**实际资源字节**与制作时
    // 收集的资源一致——正文引用→Manifest→ZIP 实际文件→内容摘要→原始资源摘要。
    // 插图由导出器原样写入（images.items[idx].bytes），逐张核对实际字节。
    for item in &images.items {
        check_resource_bytes(&mut zip, &format!("OEBPS/{}", item.href), &item.bytes)?;
    }
    // 图片封面同样原样写入 cover.{ext}，核对实际字节。
    if let crate::epub::Cover::Image { bytes, mime } = &options.cover {
        let ext = crate::epub::cover_ext(mime, bytes)?;
        check_resource_bytes(&mut zip, &format!("OEBPS/cover.{ext}"), bytes)?;
    }
    // 字体导出前会按成书用字子集化（font::subset_ttf），ZIP 内 font.ttf 与原始
    // 字体字节不同，故不做字节比对；其存在性由 content.opf manifest 校验，资源
    // 版本由 resource_manifest 绑定原始字体身份。
    Ok(crate::batch::hash_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::write_epub;
    use std::fs::File;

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

    /// R14/6.2：ZIP 内插图实际字节被替换（XHTML/Manifest 仍正确指向 images/img0.png）
    /// 须回读失败——引用结构正确不等于图片内容正确。
    #[test]
    fn tampered_image_bytes_fail_even_when_xhtml_ref_correct() {
        use std::io::{Cursor, Write};
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("p.png"), b"image-original").unwrap();
        let book = OwnedBook::from_text("第1章\n![图](p.png)\n", "书", None, None).unwrap();
        let options = ExportOptions {
            image_base: Some(dir.path().to_path_buf()),
            ..ExportOptions::epub2_default()
        };
        let mut buf = Cursor::new(Vec::new());
        write_epub(&mut buf, &book.as_book(), &options).unwrap();
        epub_bytes(buf.get_ref(), &book, &options).unwrap();
        // 重打包：仅替换插图条目字节，引用结构保持不变。
        let mut src = ZipArchive::new(buf).unwrap();
        let path = dir.path().join("tampered.epub");
        let mut dst = zip::ZipWriter::new(File::create(&path).unwrap());
        let mut replaced = false;
        for i in 0..src.len() {
            let entry = src.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if name == "OEBPS/images/img0.png" {
                dst.start_file(&name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                dst.write_all(b"image-TAMPERED").unwrap();
                replaced = true;
            } else {
                dst.raw_copy_file(entry).unwrap();
            }
        }
        dst.finish().unwrap();
        assert!(replaced, "须找到插图条目");
        let msg = epub(&path, &book, &options).unwrap_err().to_string();
        assert!(msg.contains("img0.png"), "须因插图实际内容不符失败：{msg}");
    }

    /// R14/6.2：图片封面实际字节被替换（cover.html 仍指向 cover.png）须回读失败。
    #[test]
    fn tampered_cover_image_bytes_fail() {
        use std::io::{Cursor, Write};
        let dir = tempfile::tempdir().unwrap();
        let book = OwnedBook::from_text("第1章\n正文。\n", "书", None, None).unwrap();
        let options = ExportOptions {
            cover: crate::epub::Cover::Image {
                bytes: b"cover-original".to_vec(),
                mime: "image/png".into(),
            },
            ..ExportOptions::epub2_default()
        };
        let mut buf = Cursor::new(Vec::new());
        write_epub(&mut buf, &book.as_book(), &options).unwrap();
        epub_bytes(buf.get_ref(), &book, &options).unwrap();
        let mut src = ZipArchive::new(buf).unwrap();
        let path = dir.path().join("tampered.epub");
        let mut dst = zip::ZipWriter::new(File::create(&path).unwrap());
        let mut replaced = false;
        for i in 0..src.len() {
            let entry = src.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if name == "OEBPS/cover.png" {
                dst.start_file(&name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                dst.write_all(b"cover-TAMPERED").unwrap();
                replaced = true;
            } else {
                dst.raw_copy_file(entry).unwrap();
            }
        }
        dst.finish().unwrap();
        assert!(replaced, "须找到封面条目");
        let msg = epub(&path, &book, &options).unwrap_err().to_string();
        assert!(msg.contains("cover.png"), "须因封面实际内容不符失败：{msg}");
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
