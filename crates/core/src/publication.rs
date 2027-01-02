//! M2 成书公用 API：本地保守元数据建议与无 UI 导出，供桌面窗口与 CLI 共享。
//!
//! - [`suggest_metadata`]：只依据文件主名与正文第一处明确章节标题之前的开头少量行，
//!   给出保守建议；歧义不猜，不修改、不删除任何原文，不访问网络。
//!   调用方的显式输入（如 CLI `--title`/`--author`）应优先于建议。
//! - [`export`]：新建输出目录，在同目录暂存并发布 `book.epub`，再按需调用本机
//!   Calibre 转换。`formats` 为空只导出 EPUB。不覆盖旧目录与旧文件。
//!
//! 导出结果路径由调用方自行报告（固定文件名 `book.epub`、`book.mobi`、
//! `book-legacy.mobi`、`book.azw3`）。未知作者与 U+200B 警告与 CLI 一致，
//! 输出到 stderr；桌面如需在界面展示，可用 `book.author.is_none()` 与原文
//! U+200B 计数自行判断。

use crate::{
    chapter::{self, Book},
    epub, font,
    kindle::{calibre, KindleFormat},
    Error, Result,
};
use std::{fs, path::Path};

/// 保守的本地元数据建议，返回 `(建议书名, 可选作者)`。
///
/// 书名：主名为 `《书名》` 或 `《书名》…作者：X` 时取书名号内文字，否则原样返回 `stem`。
/// 作者仅在以下明确带标签格式时给出，其余一律 `None`：
/// - 文件名 `《书名》作者：X`、`《书名》 - 作者：X`、`书名 - 作者：X`
///   （冒号全角/半角均可，连接号 `-`/`－`/`—`/`–` 均可）；
/// - 正文第一处明确章节标题（默认分章规则）之前的开头至多 5 个非空行内，
///   整行恰为 `作者：X` 的单行署名。
///
/// 文件名与正文署名不一致、开头出现多个不同署名、署名含句读或控制字符、
/// 超长（>30 字符）、含空格又含非 ASCII 字符（如“张三 备注”）等歧义情形都不猜。
/// 全文没有明确标题时不扫描正文，
/// 避免把正文误认成署名。本函数不改动 `text`。
pub fn suggest_metadata(stem: &str, text: &str) -> (String, Option<String>) {
    let (file_title, file_author) = from_stem(stem);
    let body_author = from_preface(text).map(str::to_owned);
    let author = match (file_author, body_author) {
        (Some(a), Some(b)) => (a == b).then_some(a),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    };
    (file_title.unwrap_or_else(|| stem.to_owned()), author)
}

/// 在新目录导出成书：先在同文件系统暂存 EPUB 再发布，打包失败不留下损坏的
/// `book.epub`；随后按 `formats` 顺序调用本机 Calibre，转换失败不删除已发布的
/// EPUB，也不覆盖已有目标。返回 `Err` 后若 `directory.join("book.epub")` 存在，
/// 即为完整保留的 EPUB，桌面可据此提示“EPUB 已保留”。
///
/// `formats` 为空只导出 EPUB。`converter` 为 `None` 时按 [`calibre::executable`]
/// 查找本机 Calibre。目录已存在时报错，绝不覆盖。本函数不向 stdout 输出；
/// 未知作者与 U+200B 警告输出到 stderr，结果路径由调用方报告。
pub fn export(
    book: &Book<'_>,
    directory: &Path,
    formats: &[KindleFormat],
    converter: Option<&Path>,
) -> Result<()> {
    export_with_options(
        book,
        directory,
        formats,
        converter,
        &epub::ExportOptions::epub2_default(),
    )
}

/// 同 [`export`]，但可指定 EPUB 版本/封面/样式。
pub fn export_with_options(
    book: &Book<'_>,
    directory: &Path,
    formats: &[KindleFormat],
    converter: Option<&Path>,
    options: &epub::ExportOptions,
) -> Result<()> {
    if directory.try_exists()? {
        return Err(Error::Book(format!(
            "输出目录已存在，请指定新目录：{}",
            directory.display()
        )));
    }
    // 先在同一文件系统暂存，打包失败不留下损坏的 book.epub。
    if let Some(parent) = directory.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(directory)?;
    // 字体子集信息仅供 workflow 报告链路；本入口按既有契约返回 ()。
    let _ = write_outputs(book, directory, formats, converter, options)?;
    Ok(())
}

/// 字体内嵌结果：源字体与实际写入 EPUB 的子集字节数。
/// 供 report.json 的 `fonts` 字段呈现（子集化发生在 [`write_outputs`] 内部，
/// 调用方无法另行推算）；未请求内嵌时为 `None`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontEmbedInfo {
    pub source_bytes: usize,
    pub subset_bytes: usize,
}

/// 调用方必须已独占创建本次任务的输出目录。
/// 一次写出的结果：字体内嵌信息 + NG-126（二轮）实际写入 EPUB 的资源内容
/// 版本清单（与打包同一份插图字节构建，供 publish_staged 绑定快照）。
pub(crate) struct WriteOutputs {
    pub font: Option<FontEmbedInfo>,
    pub resources: std::collections::BTreeMap<String, u64>,
}

pub(crate) fn write_outputs(
    book: &Book<'_>,
    directory: &Path,
    formats: &[KindleFormat],
    converter: Option<&Path>,
    options: &epub::ExportOptions,
) -> Result<WriteOutputs> {
    // 插图缺失/不可读/格式不支持时明确失败，不再静默把图片标记留成字面文本。
    let missing = epub::missing_images(book, options.image_base.as_deref());
    if !missing.is_empty() {
        return Err(Error::Book(format!(
            "插图无法嵌入（文件缺失、不可读或格式不支持）：{}。请确认图片位于源 TXT 所在目录（项目存档以记录的源目录为准），或修正正文中的图片引用后重试。",
            missing.join("、")
        )));
    }
    // 按最终成书用字裁剪；源字体本身没有的字形仍需阅读器回退。
    let mut opts = options.clone();
    let font_info = if let Some(raw) = opts.embed_font.take() {
        let subset = font::subset_ttf(&raw, &epub::font_text(book))?;
        let info = FontEmbedInfo {
            source_bytes: raw.len(),
            subset_bytes: subset.len(),
        };
        opts.embed_font = Some(subset);
        Some(info)
    } else {
        None
    };
    let epub_path = directory.join("book.epub");
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    // NG-126（二轮）：插图集合与写入 EPUB 的字节同源；资源清单用**源字体**
    // （options 原值，与续跑重算同一比较基准）从同一份集合构建。
    let images = epub::write_epub_with_images(temp.as_file_mut(), book, &opts)?;
    let resources = epub::resource_manifest_from_images(&images, options);
    temp.persist_noclobber(&epub_path).map_err(|e| e.error)?;
    if !formats.is_empty() {
        if book.author.is_none() {
            eprintln!("未填写作者，Kindle 可能显示 Unknown。可用 --author \"作者笔名\" 指定署名。");
        }
        // heading+body 顺序拼接可逐字节还原原文，计数与全文一致。
        let zero_width: usize = book
            .chapters
            .iter()
            .map(|c| {
                c.heading.unwrap_or("").matches('\u{200b}').count()
                    + c.body.matches('\u{200b}').count()
            })
            .sum();
        if zero_width > 0 {
            eprintln!("注意：原文含 {zero_width} 个 U+200B 零宽空格。EPUB 保留原字符，Kindle 转换或回读时可能丢失。");
        }
    }
    let exe = calibre::executable(converter);
    if !formats.is_empty() {
        // R14/P0-02：统一成书转换服务——一次性读取已发布 EPUB 字节到内存，每个
        // 格式各自从这份字节建立独立私有临时快照转换（与批处理 publish_staged 同
        // 口径），不再逐格式重读公开 book.epub 路径，避免转换期间公开文件被替换
        // 导致各格式来源不一致。
        let epub_bytes = fs::read(&epub_path)?;
        for &format in formats {
            let output = directory.join(filename(format));
            calibre::convert_epub_bytes(
                &exe,
                &epub_bytes,
                &output,
                format,
                None,
                calibre::DEFAULT_TIMEOUT,
            )?;
        }
    }
    Ok(WriteOutputs {
        font: font_info,
        resources,
    })
}

pub(crate) fn filename(format: KindleFormat) -> &'static str {
    match format {
        KindleFormat::Dual => "book.mobi",
        KindleFormat::Mobi7 => "book-legacy.mobi",
        KindleFormat::Kf8 => "book.azw3",
    }
}

/// 导出纯文本：按指定编码与换行风格写文件（原子写，覆盖目标由调用方选择）。
pub fn export_txt(
    text: &str,
    path: &Path,
    meta: crate::text::EncodingMeta,
    newline: crate::text::Newline,
) -> Result<()> {
    let restored = crate::text::restore_newline(text, newline);
    let bytes = crate::text::encode(&restored, meta)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut temp, &bytes)?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

const SEPARATORS: [char; 4] = ['-', '－', '—', '–'];

/// 解析文件主名：仅认书名号与明确的“作者：”标签，其余保持原样、不猜。
fn from_stem(stem: &str) -> (Option<String>, Option<String>) {
    let stem = stem.trim();
    if let Some(rest) = stem.strip_prefix('《') {
        let Some(end) = rest.find('》') else {
            return (None, None);
        };
        let title = rest[..end].trim();
        if title.is_empty() || title.contains(['《', '》']) {
            return (None, None);
        }
        let tail = rest[end + '》'.len_utf8()..].trim();
        if tail.is_empty() {
            return (Some(title.to_owned()), None);
        }
        let tail = tail.strip_prefix(SEPARATORS).map_or(tail, str::trim_start);
        if let Some(author) = labeled_author(tail) {
            return (Some(title.to_owned()), Some(author.to_owned()));
        }
        // 《书名》后还有其他不明内容，含义不清，整体保持原样。
        return (None, None);
    }
    // 无书名号时要求恰一个“作者”标签，且标题与标签之间有明确连接号。
    if stem.match_indices("作者").count() != 1 {
        return (None, None);
    }
    let Some(idx) = stem.find("作者：").or_else(|| stem.find("作者:")) else {
        return (None, None);
    };
    let Some(author) = labeled_author(&stem[idx..]) else {
        return (None, None);
    };
    let Some(title) = stem[..idx].trim_end().strip_suffix(SEPARATORS) else {
        return (None, None);
    };
    let title = title.trim_end();
    if title.is_empty() {
        return (None, None);
    }
    (Some(title.to_owned()), Some(author.to_owned()))
}

/// 整行（去首尾空白后）恰为“作者：X”才返回 X；散句、多标签行不算。
fn labeled_author(line: &str) -> Option<&str> {
    let rest = line
        .trim()
        .strip_prefix("作者")?
        .strip_prefix(['：', ':'])?;
    let name = rest.trim();
    is_plausible_author(name).then_some(name)
}

/// 署名的保守校验：非空、单行、不过长，不含句读、引号、括号及控制/零宽字符；
/// 含空格又含非 ASCII 字符（如“张三 备注”“张三 著”）无法区分署名与附注，视为歧义。
fn is_plausible_author(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 30
        && !(name.chars().any(char::is_whitespace) && !name.is_ascii())
        && !name.chars().any(|c| {
            c.is_control()
                || c == '\u{200b}'
                || "。！？；，、：:《》〈〉【】（）()\"'“”‘’".contains(c)
        })
}

/// 只在第一处明确章节标题（默认分章规则）之前的开头至多 5 个非空行里找署名。
fn from_preface(text: &str) -> Option<&str> {
    let book = chapter::split(text, "书", None, None).ok()?;
    let first = book.chapters.first()?;
    if first.heading.is_some() || book.chapters.len() < 2 {
        // 正文即标题或全篇无明确标题：不猜，避免误识别正文。
        return None;
    }
    let mut found: Option<&str> = None;
    let mut seen = 0;
    for line in first.body.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        seen += 1;
        if seen > 5 {
            break;
        }
        if let Some(name) = labeled_author(line) {
            if found.is_some_and(|old| old != name) {
                return None; // 开头出现多个不同署名，歧义不猜。
            }
            found = Some(name);
        }
    }
    found
}
