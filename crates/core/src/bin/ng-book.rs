//! 只读源 TXT；在新的输出目录生成 EPUB2/EPUB3，按需调用本机 Calibre。
//! 单本与批处理共用规则库、整理方案与导出选项；默认不自动清洗，显式开关才执行。
use novel_genius_core::{
    automation::{self, Plan},
    batch::{self, BatchJob},
    chapter,
    convert::Variant,
    document,
    epub::{EpubVersion, ExportOptions},
    heading::{self, IssueKind},
    kindle::{self, KindleFormat},
    model::OwnedBook,
    publication, review,
    rulelib::RuleLibrary,
    text::{
        decode_strict, decode_strict_with_meta, decode_with_encoding, normalize_to_lf, Encoding,
    },
    Error, Result,
};
use std::{
    collections::BTreeMap, env, ffi::OsString, fs, path::PathBuf, process::ExitCode, time::Duration,
};

const USAGE: &str = "ng-book <输入.txt> <新输出目录> [选项]
ng-book <输入.txt> [新输出目录] --check-only [选项]
ng-book --batch <输出目录> <输入1.txt> <输入2.txt> ... [选项]
  --plan JSON文件路径      应用指定的整理方案；缺省不自动校对
  --check-only             仅报告整理前后统计和告警，不写文件、不调用转换器
  --title 书名             默认取文件名《书名》或输入文件主名（单本）
  --author 作者            可选；缺省时保守识别本地署名，仍无则 Kindle 可能显示 Unknown
  --heading 正则           替代默认分章规则，逐行去首尾空白后从行首匹配
  --additional 正则        附加分章表达式（EasyPub 风格），与主规则取并集
  --split-length 字数      按指定字数均分章节（替代标题分章，单本）
  --encoding 编码          auto（默认）| utf8 | gb18030 | big5 | utf16le | utf16be
  --format 格式            mobi（默认双格式）| epub | mobi7 | azw3 | all
  --converter 程序路径     可选，指定可信的 Calibre ebook-convert
  --epub3                  导出 EPUB3（nav.xhtml），缺省 EPUB2
  --convert 方向           简繁转换：s2t（简→繁）| t2s（繁→简），字级映射需人工复核
  --embed-font 字体路径    可选，按全书用字子集化 TTF/TTC/OTF 并嵌入 EPUB
  --review 词对文件        错→正 替换对（制表符/等号/空格/两行一组），应用到正文（单本）
  --custreg 文件           导入 txtFormat 自定义正则合集并执行（显式传入即授权）
  --remove 文件            导入 txtFormat 字面删除清单并执行（显式传入即授权）
  --rules JSON文件         导入原生规则库 JSON，按文件内启用标记执行
  --audit                  快速审核（18 项只读审计，报告命中与样例，不改正文）
  --auto                   一键自动整理：安全排版+规范化+按章号重排，一次完成无需逐步确认
                           （与 --plan 互斥；不含广告删除/屏蔽码/导入规则/重编号）
  --reorder                按章号稳定重排卷内章序（修复倒序，正文不变）
  --renumber 起始值        重编号（保留副标题）；--reset-volume 每卷重置，缺省全书连续
  --delete-duplicates      删除完全重复章（标题+正文逐字相同，每组保留首个）
  --export-chapter-list 文件  导出章节清单（顺序/标题/字数/??? 告警）
批处理逐文件输出到 <输出目录>/<主名>/，不覆盖旧结果；--title/--author/--heading/
--additional/--split-length/--review/--encoding 仅单本可用。
成书时保留 book.epub，不覆盖旧目录。";

struct Options {
    source: Option<PathBuf>,
    directory: Option<PathBuf>, // None 表示只检查
    batch_inputs: Vec<PathBuf>,
    batch_out: Option<PathBuf>,
    plan: Option<PathBuf>,
    title: Option<String>,
    author: Option<String>,
    heading: Option<String>,
    additional: Option<String>,
    split_length: Option<usize>,
    encoding: Option<Encoding>,
    formats: &'static [KindleFormat],
    converter: Option<PathBuf>,
    epub3: bool,
    convert: Option<Variant>,
    embed_font: Option<PathBuf>,
    review: Option<PathBuf>,
    custreg: Option<PathBuf>,
    remove: Option<PathBuf>,
    rules_json: Option<PathBuf>,
    audit: bool,
    check_only: bool,
    reorder: bool,
    renumber: Option<u64>,
    reset_volume: bool,
    delete_duplicates: bool,
    chapter_list: Option<PathBuf>,
    auto: bool,
}

fn parse(args: impl Iterator<Item = OsString>) -> Result<Options> {
    let usage = || Error::Book(USAGE.into());
    let mut options = Options {
        source: None,
        directory: None,
        batch_inputs: Vec::new(),
        batch_out: None,
        plan: None,
        title: None,
        author: None,
        heading: None,
        additional: None,
        split_length: None,
        encoding: None,
        formats: &[KindleFormat::Dual],
        converter: None,
        epub3: false,
        convert: None,
        embed_font: None,
        review: None,
        custreg: None,
        remove: None,
        rules_json: None,
        audit: false,
        check_only: false,
        reorder: false,
        renumber: None,
        reset_volume: false,
        delete_duplicates: false,
        chapter_list: None,
        auto: false,
    };
    let mut check_only = false;
    let mut positional: Vec<PathBuf> = Vec::new();
    let mut args = args.peekable();
    while let Some(key) = args.next() {
        if !key.as_encoded_bytes().starts_with(b"--") {
            positional.push(PathBuf::from(key));
            continue;
        }
        if key == "--check-only" {
            check_only = true;
            continue;
        }
        if key == "--epub3" {
            options.epub3 = true;
            continue;
        }
        if key == "--audit" {
            options.audit = true;
            continue;
        }
        if key == "--reorder" {
            options.reorder = true;
            continue;
        }
        if key == "--reset-volume" {
            options.reset_volume = true;
            continue;
        }
        if key == "--delete-duplicates" {
            options.delete_duplicates = true;
            continue;
        }
        if key == "--auto" {
            options.auto = true;
            continue;
        }
        let value = args
            .next_if(|arg| !arg.as_encoded_bytes().starts_with(b"--"))
            .ok_or_else(usage)?;
        if key == "--batch" {
            options.batch_out = Some(value.into());
            continue;
        }
        if key == "--plan" {
            options.plan = Some(value.into());
            continue;
        }
        if key == "--converter" {
            options.converter = Some(value.into());
            continue;
        }
        if key == "--embed-font" {
            options.embed_font = Some(value.into());
            continue;
        }
        if key == "--review" {
            options.review = Some(value.into());
            continue;
        }
        if key == "--custreg" {
            options.custreg = Some(value.into());
            continue;
        }
        if key == "--remove" {
            options.remove = Some(value.into());
            continue;
        }
        if key == "--rules" {
            options.rules_json = Some(value.into());
            continue;
        }
        if key == "--export-chapter-list" {
            options.chapter_list = Some(value.into());
            continue;
        }
        let value = value
            .into_string()
            .map_err(|_| Error::Book("参数值必须是有效 Unicode 文本".into()))?;
        match key.to_str() {
            Some("--title") => options.title = Some(value),
            Some("--author") => options.author = Some(value),
            Some("--heading") if !value.trim().is_empty() => options.heading = Some(value),
            Some("--additional") if !value.trim().is_empty() => options.additional = Some(value),
            Some("--split-length") => {
                options.split_length = Some(
                    value
                        .parse()
                        .map_err(|_| Error::Book("--split-length 须为正整数".into()))?,
                );
                if options.split_length == Some(0) {
                    return Err(Error::Book("--split-length 须大于 0".into()));
                }
            }
            Some("--renumber") => {
                options.renumber = Some(
                    value
                        .parse()
                        .map_err(|_| Error::Book("--renumber 须为非负整数".into()))?,
                );
            }
            Some("--convert") => {
                options.convert = match value.as_str() {
                    "s2t" => Some(Variant::Traditional),
                    "t2s" => Some(Variant::Simplified),
                    _ => return Err(usage()),
                }
            }
            Some("--encoding") => {
                options.encoding = match value.as_str() {
                    "auto" => None,
                    "utf8" => Some(Encoding::Utf8),
                    "gb18030" => Some(Encoding::Gb18030),
                    "big5" => Some(Encoding::Big5),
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
    if options.batch_out.is_some() {
        if positional.is_empty() {
            return Err(usage());
        }
        options.batch_inputs = positional;
        // 批处理逐文件保守建议元数据；单本专属开关明确拒绝，避免静默忽略。
        for (flag, set) in [
            ("--title", options.title.is_some()),
            ("--author", options.author.is_some()),
            ("--heading", options.heading.is_some()),
            ("--additional", options.additional.is_some()),
            ("--split-length", options.split_length.is_some()),
            ("--review", options.review.is_some()),
            ("--encoding", options.encoding.is_some()),
            ("--audit", options.audit),
            ("--reorder", options.reorder),
            ("--renumber", options.renumber.is_some()),
            ("--delete-duplicates", options.delete_duplicates),
            ("--export-chapter-list", options.chapter_list.is_some()),
            ("--auto", options.auto),
        ] {
            if set {
                return Err(Error::Book(format!("{flag} 仅单本可用，批处理请去掉")));
            }
        }
        options.check_only = check_only;
        if check_only {
            options.formats = &[];
        }
        return Ok(options);
    }
    options.check_only = check_only;
    let mut positional = positional.into_iter();
    options.source = Some(positional.next().ok_or_else(usage)?);
    options.directory = positional.next();
    if positional.next().is_some() {
        return Err(usage());
    }
    if check_only {
        options.directory = None;
    } else if options.directory.is_none() {
        return Err(usage());
    }
    if options.split_length.is_some() && (options.heading.is_some() || options.additional.is_some())
    {
        return Err(Error::Book(
            "--split-length 与 --heading/--additional 互斥".into(),
        ));
    }
    Ok(options)
}

/// 由显式 CLI 开关构建规则库：--rules 尊重文件内启用标记；
/// --custreg/--remove 为显式导入即授权，启用新导入项。
fn build_library(opts: &Options) -> Result<RuleLibrary> {
    let mut library = if let Some(path) = &opts.rules_json {
        let json =
            fs::read_to_string(path).map_err(|e| Error::Book(format!("读取 --rules 失败：{e}")))?;
        serde_json::from_str::<RuleLibrary>(&json)
            .map_err(|e| Error::Book(format!("--rules JSON 无效：{e}")))?
    } else {
        RuleLibrary::default()
    };
    if let Some(path) = &opts.custreg {
        let raw = fs::read(path).map_err(|e| Error::Book(format!("读取 --custreg 失败：{e}")))?;
        let content = decode_strict(&raw)?.0;
        let start = library.rules.len();
        let n = library.add_custreg(&content)?;
        for r in &mut library.rules[start..] {
            r.enabled = true;
        }
        println!("custreg 导入 {n} 条（已启用）");
    }
    if let Some(path) = &opts.remove {
        let raw = fs::read(path).map_err(|e| Error::Book(format!("读取 --remove 失败：{e}")))?;
        let content = decode_strict(&raw)?.0;
        let n = library.add_remove(&content);
        library.literals_enabled = true;
        println!("remove 导入 {n} 条（字面删除已启用）");
    }
    Ok(library)
}

fn load_plan(opts: &Options) -> Result<Plan> {
    if opts.auto && opts.plan.is_some() {
        return Err(Error::Book(
            "--auto 与 --plan 互斥（--auto 自带安全方案）".into(),
        ));
    }
    let mut plan = if opts.auto {
        automation::auto_plan()
    } else if let Some(path) = opts.plan.as_ref() {
        let json = fs::read(path).map_err(|e| Error::Book(format!("读取 --plan 失败：{e}")))?;
        serde_json::from_slice::<Plan>(&json).map_err(|e| {
            Error::Book(format!(
                "--plan JSON 无效（第 {} 行，第 {} 列）",
                e.line(),
                e.column()
            ))
        })?
    } else {
        Plan::default()
    };
    if let Some(variant) = opts.convert {
        plan.convert = Some(variant);
    }
    Ok(plan)
}

fn export_options(opts: &Options) -> Result<ExportOptions> {
    let embed_font = if let Some(path) = opts.embed_font.as_ref() {
        Some(fs::read(path).map_err(|e| Error::Book(format!("读取字体失败：{e}")))?)
    } else {
        None
    };
    Ok(ExportOptions {
        version: if opts.epub3 {
            EpubVersion::V3
        } else {
            EpubVersion::V2
        },
        embed_font,
        ..ExportOptions::epub2_default()
    })
}

fn summary(book: &OwnedBook) -> String {
    let headings = book.chapters.iter().filter(|c| c.heading.is_some()).count();
    let mut empty = 0;
    let mut chars = 0;
    for chapter in &book.chapters {
        let n = chapter
            .body
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .count();
        chars += n;
        empty += usize::from(n == 0);
    }
    // Issue.message 可能含原始标题，只汇总类别和数量。
    let issues = heading::analyze(book);
    let mut counts = BTreeMap::new();
    for issue in &issues {
        let label = match issue.kind {
            IssueKind::DuplicateNumber => "重号",
            IssueKind::OutOfOrder => "倒序",
            IssueKind::MissingNumber => "缺号区间",
            IssueKind::DuplicateTitle => "重复标题",
            IssueKind::Empty => "空章",
            IssueKind::TooShort => "过短",
            IssueKind::TooLong => "过长",
            IssueKind::LowConfidence => "低置信度",
            IssueKind::NonStandard => "标题不规范",
            IssueKind::PossibleAd => "疑似广告",
            IssueKind::Pinyin => "疑似拼音",
        };
        *counts.entry(label).or_insert(0) += 1;
    }
    let mut report = format!(
        "识别标题 {headings}，共 {} 章（空章 {empty}），正文 {chars} 字（不计空白）；告警 {}",
        book.chapters.len(),
        issues.len()
    );
    for (label, count) in counts {
        report.push_str(&format!("，{label} {count}"));
    }
    report
}

fn print_audit(book: &OwnedBook) {
    for f in review::quick_audit(&book.to_text()) {
        println!("审核 · {}：{} 处", f.label, f.count);
        for s in &f.samples {
            println!("  {s}");
        }
    }
}

fn run_batch(opts: Options) -> Result<()> {
    let out_dir = opts.batch_out.clone().unwrap();
    let library = build_library(&opts)?;
    let plan = load_plan(&opts)?;
    let options = export_options(&opts)?;
    // --check-only 只校对统计，不产生任何输出文件。
    let job = BatchJob {
        inputs: opts.batch_inputs.clone(),
        rules: library,
        out_dir: out_dir.clone(),
        formats: opts.formats.to_vec(),
        export_epub: !opts.check_only,
    };
    let reports = batch::run_with_plan(
        &job,
        opts.converter.as_deref(),
        &plan,
        &options,
        |i, total, file| {
            println!("[{}/{total}] {file}", i + 1);
        },
    );
    let mut failed = 0;
    for r in &reports {
        println!(
            "{} · {}（{} 章）：{}",
            if r.ok { "成功" } else { "失败" },
            r.file,
            r.chapters,
            r.message
        );
        failed += usize::from(!r.ok);
    }
    if failed > 0 {
        return Err(Error::Book(format!(
            "批处理 {failed}/{} 个文件失败",
            reports.len()
        )));
    }
    Ok(())
}

fn run(opts: Options) -> Result<()> {
    if opts.batch_out.is_some() {
        return run_batch(opts);
    }
    let source = opts.source.clone().unwrap();
    if let Some(dir) = &opts.directory {
        if dir.try_exists()? {
            return Err(Error::Book(format!(
                "输出目录已存在，请指定新目录：{}",
                dir.display()
            )));
        }
    }
    let raw = fs::read(&source)?;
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
    // 显式 --title/--author 优先；缺省才用保守的本地建议（不改动原文）。
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let (suggested_title, suggested_author) = publication::suggest_metadata(stem, &text);
    let title = opts.title.clone().unwrap_or(suggested_title);
    let author = opts.author.clone().or(suggested_author);
    let mut book = if let Some(n) = opts.split_length {
        OwnedBook::split_by_length(&text, &title, author.as_deref(), n)?
    } else {
        OwnedBook::from_book(&chapter::split_with_additional(
            &text,
            &title,
            author.as_deref(),
            opts.heading.as_deref(),
            opts.additional.as_deref(),
        )?)
    };
    drop(text);
    let before = summary(&book);
    println!(
        "编码 {:?}，BOM={}；归一化前：{before}",
        meta.encoding, meta.has_bom
    );
    if book.chapters.iter().all(|c| c.heading.is_none()) {
        eprintln!("未识别到标题，保留全文为一章。可用 --heading 指定标题规则。");
    }

    // 规则库（显式开关授权）→ 错字词对 → 排版方案（含简繁末步）。
    let library = build_library(&opts)?;
    let has_rules = library.rules.iter().any(|r| r.enabled)
        || (library.literals_enabled && !library.literals.is_empty());
    if has_rules {
        let (pipe, errors) = library.to_pipeline();
        if !errors.is_empty() {
            return Err(Error::Book(format!("规则编译失败：{}", errors.join("；"))));
        }
        let input = book.to_text();
        let preview = pipe.preview_with_limits(&input, None, Some(Duration::from_secs(60)))?;
        println!("规则：{}", preview.summary());
        book = document::apply_stages(&book, &preview.stages())?;
    }
    let plan = load_plan(&opts)?;
    let mut touched = has_rules;
    // 错字词对先于排版与简繁执行：词对按源文（通常简体）书写，
    // 若先转繁会使简体词对失配。
    if let Some(path) = opts.review.as_ref() {
        let raw = fs::read(path).map_err(|e| Error::Book(format!("读取 --review 失败：{e}")))?;
        let content = decode_strict(&raw)?.0;
        let pairs = review::parse_pairs(&content);
        let mut replaced = 0;
        for c in &mut book.chapters {
            for (wrong, right) in &pairs {
                let n = c.body.matches(wrong.as_str()).count();
                if n > 0 {
                    c.body = c.body.replace(wrong.as_str(), right);
                    replaced += n;
                }
            }
        }
        touched |= replaced > 0;
        println!("审阅词对 {} 条，正文替换 {replaced} 处", pairs.len());
    }
    let changed = plan.apply(&mut book)?;
    // 自动章节整理（显式开关授权）：去重 → 按章号重排 → 重编号。
    if opts.delete_duplicates {
        let groups = heading::duplicate_exact(&book);
        let dup_count: usize = groups.iter().map(|g| g.len() - 1).sum();
        let mut remove: Vec<usize> = groups.iter().flat_map(|g| g[1..].iter().copied()).collect();
        if !remove.is_empty() {
            remove.sort_unstable();
            for i in remove.into_iter().rev() {
                book.chapters.remove(i);
            }
            touched = true;
            println!("删除完全重复章 {dup_count} 章（每组保留首个）");
        }
    }
    if opts.reorder || opts.auto {
        let moved = heading::reorder(&mut book)?;
        touched |= moved > 0;
        println!("按章号重排：移动 {moved} 章");
    }
    if let Some(start) = opts.renumber {
        heading::renumber(&mut book, start, opts.reset_volume)?;
        touched = true;
        println!(
            "重编号：从 {start} 起{}",
            if opts.reset_volume {
                "（每卷重置）"
            } else {
                "（全书连续）"
            }
        );
    }
    if let Some(path) = opts.chapter_list.as_ref() {
        fs::write(path, heading::export_list(&book))
            .map_err(|e| Error::Book(format!("导出章节清单失败：{e}")))?;
        println!("章节清单：{}", path.display());
    }
    if opts.plan.is_some()
        || opts.auto
        || opts.convert.is_some()
        || touched
        || opts.directory.is_none()
    {
        let after = if changed == 0 && !touched {
            before
        } else {
            summary(&book)
        };
        println!("归一化后：{after}；变更 {changed} 章");
    }
    if opts.audit {
        print_audit(&book);
    }
    let Some(dir) = opts.directory.as_deref() else {
        // 仅检查：报告拼音建议数量（只审阅，不自动替换）。
        let pinyin: usize = book
            .chapters
            .iter()
            .map(|c| review::pinyin_suggestions(&c.body).len())
            .sum();
        if pinyin > 0 {
            println!("疑似拼音 {pinyin} 处，仅审阅，不自动替换（需人工确认）。");
        }
        return Ok(());
    };

    let options = export_options(&opts)?;
    // 沿用初次分章的边界；转换失败后仍保留已发布的 book.epub。
    if let Err(e) = publication::export_with_options(
        &book.as_book(),
        dir,
        opts.formats,
        opts.converter.as_deref(),
        &options,
    ) {
        let epub = dir.join("book.epub");
        if epub.is_file() {
            eprintln!("已保留 EPUB：{}", epub.display());
        }
        return Err(e);
    }
    println!(
        "{}：{}",
        if opts.epub3 { "EPUB3" } else { "EPUB2" },
        dir.join("book.epub").display()
    );
    for &format in opts.formats {
        let filename = match format {
            KindleFormat::Dual => "book.mobi",
            KindleFormat::Mobi7 => "book-legacy.mobi",
            KindleFormat::Kf8 => "book.azw3",
        };
        let output = dir.join(filename);
        let info = kindle::inspect(&fs::read(&output)?)
            .map_err(|e| Error::Book(format!("Kindle 输出复查失败：{e}")))?;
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
