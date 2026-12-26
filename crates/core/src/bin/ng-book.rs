//! 只读源 TXT；在新的输出目录生成 EPUB2，按需调用本机 Calibre。
use novel_genius_core::{
    chapter, epub,
    kindle::{calibre, KindleFormat},
    text::{decode_strict_with_meta, decode_with_encoding, normalize_to_lf, Encoding},
    Error, Result,
};
use std::{env, ffi::OsString, fs, path::PathBuf, process::ExitCode};

const USAGE: &str = "ng-book <输入.txt> <新输出目录> [选项]
  --title 书名             默认使用输入文件主名
  --author 作者            可选；不填时 Kindle 可能显示 Unknown
  --heading 正则           替代默认分章规则，逐行去首尾空白后从行首匹配
  --encoding 编码          auto（默认）| utf8 | gb18030 | utf16le | utf16be
  --format 格式            mobi（默认双格式）| epub | mobi7 | azw3 | all
  --converter 程序路径     可选，指定可信的 Calibre ebook-convert
所有模式都保留 book.epub；不做自动校对，不覆盖旧目录。";

struct Options {
    source: PathBuf,
    directory: PathBuf,
    title: String,
    author: Option<String>,
    heading: Option<String>,
    encoding: Option<Encoding>,
    formats: &'static [KindleFormat],
    converter: Option<PathBuf>,
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Options> {
    let usage = || Error::Book(USAGE.into());
    let source = PathBuf::from(args.next().ok_or_else(usage)?);
    let directory = PathBuf::from(args.next().ok_or_else(usage)?);
    let mut options = Options {
        title: source
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned(),
        source,
        directory,
        author: None,
        heading: None,
        encoding: None,
        formats: &[KindleFormat::Dual],
        converter: None,
    };
    while let Some(key) = args.next() {
        let value = args.next().ok_or_else(usage)?;
        if key == "--converter" {
            options.converter = Some(value.into());
            continue;
        }
        let value = value
            .into_string()
            .map_err(|_| Error::Book("参数值必须是有效 Unicode 文本".into()))?;
        match key.to_str() {
            Some("--title") => options.title = value,
            Some("--author") => options.author = Some(value),
            Some("--heading") if !value.trim().is_empty() => options.heading = Some(value),
            Some("--encoding") => {
                options.encoding = match value.as_str() {
                    "auto" => None,
                    "utf8" => Some(Encoding::Utf8),
                    "gb18030" => Some(Encoding::Gb18030),
                    "utf16le" => Some(Encoding::Utf16Le),
                    "utf16be" => Some(Encoding::Utf16Be),
                    _ => return Err(usage()),
                }
            }
            Some("--format") => {
                options.formats = match value.as_str() {
                    "epub" => &[],
                    "mobi" => &[KindleFormat::Dual],
                    "mobi7" => &[KindleFormat::Mobi7],
                    "azw3" => &[KindleFormat::Kf8],
                    "all" => &[KindleFormat::Dual, KindleFormat::Mobi7, KindleFormat::Kf8],
                    _ => return Err(usage()),
                }
            }
            _ => return Err(usage()),
        }
    }
    Ok(options)
}

fn run(opts: Options) -> Result<()> {
    if opts.directory.try_exists()? {
        return Err(Error::Book(format!(
            "输出目录已存在，请指定新目录：{}",
            opts.directory.display()
        )));
    }
    let raw = fs::read(&opts.source)?;
    let (decoded, meta) = match opts.encoding {
        Some(enc) => decode_with_encoding(&raw, enc)?,
        None => decode_strict_with_meta(&raw)?,
    };
    drop(raw);
    let text = if decoded.contains('\r') {
        normalize_to_lf(&decoded)
    } else {
        decoded
    };
    let book = chapter::split(
        &text,
        &opts.title,
        opts.author.as_deref(),
        opts.heading.as_deref(),
    )?;
    let headings = book.chapters.iter().filter(|c| c.heading.is_some()).count();
    let empty = book
        .chapters
        .iter()
        .filter(|c| c.body.trim().is_empty())
        .count();
    println!(
        "编码 {:?}，BOM={}；识别标题 {}，输出 {} 章（空章 {}）",
        meta.encoding,
        meta.has_bom,
        headings,
        book.chapters.len(),
        empty
    );
    if headings == 0 {
        eprintln!("未识别到标题，保留全文为一章。可用 --heading 指定标题规则。");
    }

    // 先在同一文件系统暂存，打包失败不留下损坏的 book.epub。
    let dir = &opts.directory;
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(dir)?;
    let epub_path = dir.join("book.epub");
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    epub::write_epub2(temp.as_file_mut(), &book)?;
    temp.persist_noclobber(&epub_path).map_err(|e| e.error)?;
    println!("EPUB2：{}", epub_path.display());
    if !opts.formats.is_empty() {
        if book.author.is_none() {
            eprintln!("未填写作者，Kindle 可能显示 Unknown。可用 --author \"作者笔名\" 指定署名。");
        }
        let zero_width = text.matches('\u{200b}').count();
        if zero_width > 0 {
            eprintln!("注意：原文含 {zero_width} 个 U+200B 零宽空格。EPUB 保留原字符，Kindle 转换或回读时可能丢失。");
        }
    }
    let exe = calibre::executable(opts.converter.as_deref());
    for &format in opts.formats {
        let filename = match format {
            KindleFormat::Dual => "book.mobi",
            KindleFormat::Mobi7 => "book-legacy.mobi",
            KindleFormat::Kf8 => "book.azw3",
        };
        let output = dir.join(filename);
        let info = calibre::convert_epub(&exe, &epub_path, &output, format)?;
        println!(
            "{:?}：{}（{} 条记录）",
            info.format,
            output.display(),
            info.record_count
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match parse(args).and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
