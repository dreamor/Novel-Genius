//! 只读源 TXT；在新的输出目录生成 EPUB2/EPUB3，按需调用本机 Calibre。
//! 单本与批处理共用规则库、整理方案与导出选项；默认不自动清洗，显式开关才执行。
use novel_genius_core::{
    automation::{self, Plan},
    batch::{self, BatchJob},
    chapter,
    convert::Variant,
    epub::{Cover, EpubVersion, ExportOptions},
    epub_style::StyleOptions,
    heading::{self, IssueKind},
    kindle::{self, KindleFormat},
    legacy_import,
    model::{LengthSplitMode, OwnedBook},
    project::{kindle_format_label, Project},
    publication, review,
    rulelib::RuleLibrary,
    service,
    text::{
        decode_strict, decode_strict_with_meta, decode_with_encoding, detect_newline,
        normalize_to_lf, Encoding,
    },
    workflow, Error, Result,
};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str = "ng-book <输入.txt|项目.ngproj> <新输出目录> [选项]
ng-book <输入.txt|项目.ngproj> [新输出目录] --check-only [选项]
ng-book --batch <输出目录> <输入1.txt> <输入2.txt> ... [选项]
  输入为 .ngproj 时导出已确认的书，默认不重新分章、不执行存档内规则/方案；
  --heading/--additional/--split-length/--encoding 对 .ngproj 不可用。
  --plan JSON文件路径      应用指定的整理方案；缺省不自动校对
  --check-only             仅报告整理前后统计和告警，不写文件、不调用转换器
  --title 书名             默认取文件名《书名》或输入文件主名（单本）
  --author 作者            可选；缺省时保守识别本地署名，仍无则 Kindle 可能显示 Unknown
  --heading 正则           替代默认分章规则，逐行去首尾空白后从行首匹配
  --additional 正则        附加分章表达式（EasyPub 风格），与主规则取并集
  --split-length 字数      按指定字数均分章节（替代标题分章，单本）
  --split-mode 模式        均分边界：lines（默认）| paragraphs | sentences | strict
                           strict 为严格字数上限，可能切断句子；须配合 --split-length
  --encoding 编码          auto（默认）| utf8 | gb18030 | big5 | utf16le | utf16be
  --format 格式            mobi（默认双格式）| epub | mobi7 | azw3 | all
  --converter 程序路径     可选，指定可信的 Calibre ebook-convert
  --epub3                  导出 EPUB3（nav.xhtml），缺省 EPUB2
  --convert 方向           简繁转换：s2t（简→繁）| t2s（繁→简），字级映射需人工复核
  --convert-phrases        简→繁保守词组消歧（须配合 --convert s2t）；部分覆盖，非 OpenCC 质量
  --cover 图片路径         图片封面（png/gif/svg/jpg/jpeg），缺省文字封面
  --style 预设             排版样式：simple（默认）| webnovel | classic
  --embed-font 字体路径    可选，按全书用字子集化 TTF/TTC/OTF 并嵌入 EPUB
  --review 词对文件        错→正 替换对（制表符/等号/空格/两行一组），授权应用到正文
  --pinyin 词表文件        用户确认的 拼音→汉字 词表，仅整段命中还原正文（显式传入即授权）
  --easypub-config 文件    只读解析 EasyPub config.xml 并报告（不应用任何正则/选项）
  --easypub-migrate 文件   显式迁移 EasyPub config.xml：覆盖已映射的排版/样式项并打印警告；
                           分章正则不自动应用（.NET 方言，须预览确认）；与 --easypub-config 互斥
  --save-project 文件      成书后另存项目存档 .ngproj（不覆盖已存在文件；--check-only 下不可用）
  --custreg 文件           导入 txtFormat 自定义正则合集并执行（显式传入即授权）；
                           含超 255 字符后顾（如 {0,4096}）的 .NET 正则可能无法编译，
                           须先从合集移除该条三行块再执行
  --remove 文件            导入 txtFormat 字面删除清单并执行（显式传入即授权）
  --rules JSON文件         导入原生规则库 JSON，按文件内启用标记执行
  --rule-profile 名称      加载已保存的规则方案（桌面「保存当前为方案」同源；
                           config 目录 rule-profiles/名称.json），方案内启用状态视为
                           已授权执行；与 --rules 互斥
  --audit                  附加 18 项只读审计（报告命中与样例，不改正文、不授权修改）；
                           成书流程照常执行，仅要报告不写文件请配合 --check-only
  --auto                   一键自动整理：安全排版+规范化+按章号重排，一次完成无需逐步确认
                           （与 --plan 互斥；不含广告删除/屏蔽码/导入规则/重编号）
  --reorder                按章号稳定重排卷内章序（修复倒序，正文不变）
  --renumber 起始值        重编号（保留副标题）；--reset-volume 每卷重置，缺省全书连续
  --delete-duplicates      删除完全重复章（标题+正文逐字相同，每组保留首个）
  --export-chapter-list 文件  导出章节清单（顺序/标题/字数/??? 告警）
  --recursive              批处理：目录输入递归收集子目录 TXT（缺省仅顶层）
  --retry 次数             批处理：单文件失败后的额外重试次数（缺省 0）
批处理输入可为 TXT 文件或目录（按文件名自然排序、去重，仅 .txt）；逐文件输出到
<输出目录>/<主名>/，不覆盖旧结果；--title/--author/--heading/--additional/--split-length/
--encoding 仅单本可用；批处理支持 --auto/--review/--pinyin/--recursive/--retry。
成书同时生成 UTF-8 book.txt、book.epub、report.json，不覆盖旧目录。";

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
    split_mode: Option<LengthSplitMode>,
    encoding: Option<Encoding>,
    formats: &'static [KindleFormat],
    converter: Option<PathBuf>,
    epub3: bool,
    convert: Option<Variant>,
    convert_phrases: bool,
    cover: Option<PathBuf>,
    style: Option<String>,
    embed_font: Option<PathBuf>,
    review: Option<PathBuf>,
    pinyin: Option<PathBuf>,
    easypub_config: Option<PathBuf>,
    easypub_migrate: Option<PathBuf>,
    save_project: Option<PathBuf>,
    custreg: Option<PathBuf>,
    remove: Option<PathBuf>,
    rules_json: Option<PathBuf>,
    /// NG-120：用户保存的规则方案名（config_dir/rule-profiles），与 --rules
    /// 互斥。CLI 为用户显式动作，方案内启用状态视为授权（与桌面切换同一语义）。
    rule_profile: Option<String>,
    audit: bool,
    check_only: bool,
    reorder: bool,
    renumber: Option<u64>,
    reset_volume: bool,
    delete_duplicates: bool,
    chapter_list: Option<PathBuf>,
    auto: bool,
    recursive: bool,
    retry: usize,
    /// 显式传入的开关名（NG-008）：项目输入时，未显式指定的导出配置继承存档。
    explicit: std::collections::BTreeSet<String>,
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
        split_mode: None,
        encoding: None,
        formats: &[KindleFormat::Dual],
        converter: None,
        epub3: false,
        convert: None,
        convert_phrases: false,
        cover: None,
        style: None,
        embed_font: None,
        review: None,
        pinyin: None,
        easypub_config: None,
        easypub_migrate: None,
        save_project: None,
        custreg: None,
        remove: None,
        rules_json: None,
        rule_profile: None,
        audit: false,
        check_only: false,
        reorder: false,
        renumber: None,
        reset_volume: false,
        delete_duplicates: false,
        chapter_list: None,
        auto: false,
        recursive: false,
        retry: 0,
        explicit: std::collections::BTreeSet::new(),
    };
    let mut check_only = false;
    let mut positional: Vec<PathBuf> = Vec::new();
    let mut args = args.peekable();
    while let Some(key) = args.next() {
        if !key.as_encoded_bytes().starts_with(b"--") {
            positional.push(PathBuf::from(key));
            continue;
        }
        options.explicit.insert(key.to_string_lossy().into_owned());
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
        if key == "--convert-phrases" {
            options.convert_phrases = true;
            continue;
        }
        if key == "--recursive" {
            options.recursive = true;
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
        if key == "--pinyin" {
            options.pinyin = Some(value.into());
            continue;
        }
        if key == "--cover" {
            options.cover = Some(value.into());
            continue;
        }
        if key == "--easypub-config" {
            options.easypub_config = Some(value.into());
            continue;
        }
        if key == "--easypub-migrate" {
            options.easypub_migrate = Some(value.into());
            continue;
        }
        if key == "--save-project" {
            options.save_project = Some(value.into());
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
        if key == "--rule-profile" {
            options.rule_profile = Some(value.to_string_lossy().into_owned());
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
            Some("--retry") => {
                options.retry = value
                    .parse()
                    .map_err(|_| Error::Book("--retry 须为非负整数".into()))?;
            }
            Some("--split-mode") => {
                options.split_mode = Some(match value.as_str() {
                    "lines" => LengthSplitMode::Lines,
                    "paragraphs" => LengthSplitMode::Paragraphs,
                    "sentences" => LengthSplitMode::Sentences,
                    "strict" => LengthSplitMode::Strict,
                    _ => return Err(usage()),
                });
            }
            Some("--convert") => {
                options.convert = match value.as_str() {
                    "s2t" => Some(Variant::Traditional),
                    "t2s" => Some(Variant::Simplified),
                    _ => return Err(usage()),
                }
            }
            Some("--style") => {
                if !matches!(value.as_str(), "simple" | "webnovel" | "classic") {
                    return Err(usage());
                }
                options.style = Some(value);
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
    if check_only && options.chapter_list.is_some() {
        return Err(Error::Book("--check-only 不允许写出章节清单".into()));
    }
    if check_only && options.save_project.is_some() {
        return Err(Error::Book("--check-only 不允许写出项目存档".into()));
    }
    if options.convert_phrases && options.convert != Some(Variant::Traditional) {
        return Err(Error::Book("--convert-phrases 须配合 --convert s2t".into()));
    }
    // NG-120：方案与 --rules 都是规则库定义来源，二选一。
    if options.rule_profile.is_some() && options.rules_json.is_some() {
        return Err(Error::Book(
            "--rule-profile 与 --rules 互斥（二选一定义规则库）".into(),
        ));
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
            ("--split-mode", options.split_mode.is_some()),
            ("--encoding", options.explicit.contains("--encoding")),
            ("--audit", options.audit),
            ("--reorder", options.reorder),
            ("--renumber", options.renumber.is_some()),
            ("--delete-duplicates", options.delete_duplicates),
            ("--export-chapter-list", options.chapter_list.is_some()),
            ("--reset-volume", options.reset_volume),
            ("--save-project", options.save_project.is_some()),
            ("--easypub-config", options.easypub_config.is_some()),
            ("--easypub-migrate", options.easypub_migrate.is_some()),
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
    if options.split_mode.is_some() && options.split_length.is_none() {
        return Err(Error::Book("--split-mode 须配合 --split-length".into()));
    }
    if options.reset_volume && options.renumber.is_none() {
        return Err(Error::Book("--reset-volume 须配合 --renumber".into()));
    }
    if options.easypub_config.is_some() && options.easypub_migrate.is_some() {
        return Err(Error::Book(
            "--easypub-config（只读报告）与 --easypub-migrate（显式迁移）互斥".into(),
        ));
    }
    // .ngproj 已是确认边界，重分章/改编码会破坏手工切点，明确拒绝。
    let is_project = options
        .source
        .as_ref()
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ngproj"));
    if is_project
        && (options.heading.is_some()
            || options.additional.is_some()
            || options.split_length.is_some()
            // NG-126（二轮）：按显式传入判断——auto 会归一为 None，
            // is_some() 恰好绕过校验。
            || options.explicit.contains("--encoding"))
    {
        return Err(Error::Book(
            "--heading/--additional/--split-length/--encoding 对 .ngproj 不可用（会破坏已确认边界）"
                .into(),
        ));
    }
    Ok(options)
}

/// 由显式 CLI 开关构建规则库：--rules 尊重文件内启用标记；--rule-profile
/// 加载用户保存的方案并保留其启用状态（CLI 为用户显式动作 = 授权，与桌面
/// 切换方案同一语义，NG-120）；--custreg/--remove 为显式导入即授权，
/// 启用新导入项。
fn build_library(opts: &Options) -> Result<RuleLibrary> {
    let mut library = if let Some(path) = &opts.rules_json {
        let json =
            fs::read_to_string(path).map_err(|e| Error::Book(format!("读取 --rules 失败：{e}")))?;
        let mut lib = serde_json::from_str::<RuleLibrary>(&json)
            .map_err(|e| Error::Book(format!("--rules JSON 无效：{e}")))?;
        // NG-107：外部 JSON 可能缺 id 字段——补齐稳定规则 ID。
        lib.ensure_rule_ids();
        lib
    } else if let Some(name) = &opts.rule_profile {
        novel_genius_core::rulelib::load_rule_profile(name)
            .map_err(|e| Error::Book(format!("--rule-profile 加载失败：{e}")))?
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
        // CLI 只构建本次执行视图。不能把 JSON 中禁用的旧词条并入新授权。
        if !library.literals_enabled {
            library.literals.clear();
        }
        let n = library.add_remove(&content);
        library.literals_enabled = true;
        println!("remove 导入 {n} 条（字面删除已启用）");
    }
    Ok(library)
}

fn load_pairs(opts: &Options) -> Result<Vec<(String, String)>> {
    let Some(path) = &opts.review else {
        return Ok(Vec::new());
    };
    let raw = fs::read(path).map_err(|e| Error::Book(format!("读取 --review 失败：{e}")))?;
    Ok(review::parse_pairs(&decode_strict(&raw)?.0))
}

/// 读取并显式映射 EasyPub 配置（--easypub-migrate）；未指定时 None。
fn easypub_migration(opts: &Options) -> Result<Option<legacy_import::easypub_map::EasyPubMapping>> {
    let Some(path) = &opts.easypub_migrate else {
        return Ok(None);
    };
    let raw =
        fs::read(path).map_err(|e| Error::Book(format!("读取 --easypub-migrate 失败：{e}")))?;
    let cfg = legacy_import::easypub::parse_config(&decode_strict(&raw)?.0)?;
    Ok(Some(legacy_import::easypub_map::map_config(&cfg)))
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
    if opts.convert_phrases {
        plan.convert_phrases = true;
    }
    // 显式迁移：只覆盖映射到的排版项（--plan/--auto 的其余项保留）。
    if let Some(m) = easypub_migration(opts)? {
        m.apply_to_plan(&mut plan);
    }
    Ok(plan)
}

fn load_pinyin(opts: &Options) -> Result<Vec<(String, String)>> {
    let Some(path) = &opts.pinyin else {
        return Ok(Vec::new());
    };
    let raw = fs::read(path).map_err(|e| Error::Book(format!("读取 --pinyin 失败：{e}")))?;
    Ok(review::parse_pairs(&decode_strict(&raw)?.0))
}

/// 导出配置（NG-008）：显式开关优先；项目输入且未显式指定时继承存档 extras，
/// 与桌面「制作电子书」使用同一份工作现场配置。
fn export_options(
    opts: &Options,
    extras: Option<&novel_genius_core::project::ProjectExtras>,
    project_dir: Option<&Path>,
) -> Result<ExportOptions> {
    let has = |flag: &str| opts.explicit.contains(flag);
    let embed_font = if let Some(path) = opts.embed_font.as_ref() {
        Some(fs::read(path).map_err(|e| Error::Book(format!("读取字体失败：{e}")))?)
    } else if !has("--embed-font") && extras.and_then(|e| e.embed_font) == Some(true) {
        // 继承存档内嵌开关：按记录路径重载字体。NG-028：相对字体路径以项目
        // 目录解析（与桌面一致），而非进程 CWD。NG-088：读取失败明确告警，
        // 不再静默吞错变成不嵌入。
        extras.and_then(|e| e.font_path.as_ref()).and_then(|p| {
            let resolved = novel_genius_core::project::resolve_project_path(p, project_dir);
            match fs::read(&resolved) {
                Ok(bytes) => Some(bytes),
                Err(e) => {
                    eprintln!(
                        "注意：已启用字体内嵌但读取字体失败（{}）：{e}；本次不嵌入字体。",
                        resolved.display()
                    );
                    None
                }
            }
        })
    } else {
        None
    };
    let cover = if let Some(path) = opts.cover.as_ref() {
        let bytes = fs::read(path).map_err(|e| Error::Book(format!("读取封面失败：{e}")))?;
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mime = match ext.as_str() {
            "png" => "image/png",
            "gif" => "image/gif",
            "svg" => "image/svg+xml",
            "jpg" | "jpeg" => "image/jpeg",
            _ => return Err(Error::Book("封面须为 png/gif/svg/jpg/jpeg".into())),
        };
        Cover::Image {
            bytes,
            mime: mime.into(),
        }
    } else if !has("--cover") {
        // 存档封面统一走核心解析（GUI/CLI 同一语义）。
        extras.map(|e| e.cover()).unwrap_or_default()
    } else {
        Cover::Text
    };
    let mut style = if let Some(name) = opts.style.as_deref() {
        match name {
            "webnovel" => StyleOptions::webnovel(),
            "classic" => StyleOptions::classic(),
            _ => StyleOptions::simple(),
        }
    } else if let Some(e) = extras {
        e.style_options()
    } else {
        StyleOptions::default()
    };
    // 显式迁移的行高/字号覆盖样式预设/存档值（其余样式项保留）；
    // 切到 Custom 使数值随 --save-project 写入 extras.custom_style（NG-008 一致性）。
    if let Some(m) = easypub_migration(opts)? {
        let (lh, fs) = m.style_overrides();
        if let Some(v) = lh {
            style.line_height_percent = v;
        }
        if let Some(v) = fs {
            style.font_size_percent = v;
        }
        if lh.is_some() || fs.is_some() {
            style.theme = novel_genius_core::epub_style::Theme::Custom;
        }
    }
    let version = if has("--epub3") {
        if opts.epub3 {
            EpubVersion::V3
        } else {
            EpubVersion::V2
        }
    } else {
        extras.map(|e| e.version()).unwrap_or_default()
    };
    Ok(ExportOptions {
        version,
        cover,
        style,
        embed_font,
        ..ExportOptions::epub2_default()
    })
}

fn summary(analysis: &workflow::Analysis) -> String {
    let mut counts = BTreeMap::new();
    for (kind, indices) in &analysis.issues {
        let label = match kind {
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
            IssueKind::InlineTitles => "行内多标题",
        };
        *counts.entry(label).or_insert(0) += indices.len();
    }
    let total: usize = analysis.issues.values().map(Vec::len).sum();
    let mut report = format!(
        "识别标题 {}，共 {} 章（空章 {}），正文 {} 字（不计空白）；告警 {total}",
        analysis.headings, analysis.chapters, analysis.empty, analysis.body_chars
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
    if let Some(m) = easypub_migration(&opts)? {
        print!("{}", legacy_import::easypub_map::mapping_report(&m));
    }
    let options = export_options(&opts, None, None)?;
    // 目录输入展开为 TXT 列表（--recursive 递归子目录），按文件名自然排序、去重；
    // 排除本次输出目录及其子目录，避免把上一轮生成的 book.txt 当作新输入。
    let inputs = batch::collect_inputs_with_output(&opts.batch_inputs, opts.recursive, &out_dir)?;
    if inputs.is_empty() {
        return Err(Error::Book("批处理未找到任何 TXT 输入".into()));
    }
    // --check-only 只校对统计，不产生任何输出文件。
    let job = BatchJob {
        inputs,
        rules: library,
        out_dir: out_dir.clone(),
        formats: opts.formats.to_vec(),
        export_epub: !opts.check_only,
    };
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let control = batch::BatchControl {
        pinyin: load_pinyin(&opts)?,
        cancel,
        retries: opts.retry,
    };
    let reports = batch::run_controlled(
        &job,
        opts.converter.as_deref(),
        &plan,
        &options,
        load_pairs(&opts)?,
        &control,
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

fn run(mut opts: Options) -> Result<()> {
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
    let is_project = source
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ngproj"));
    let (book, meta, newline, resource_base, original_source, saved_project) = if is_project {
        // .ngproj：导出已确认的书。默认不重新分章、不执行存档内规则/方案，
        // 与桌面一致——显式 --plan/--auto/--rules/--custreg/--remove/--review/
        // --convert/--reorder/--renumber/--delete-duplicates 才授权再处理。
        let opened = service::open_project(&source)?;
        let mut project = opened.project;
        // NG-125（二轮）：相对资源基准按项目目录绝对化（与桌面打开同一语义，
        // NG-112）——另存到资源目录内的副本重开后，不得把相对基准解析到副本
        // 目录而误用同名插图（审查实测绿图变红图）。
        if let Some(rb) = project.extras.resource_base.clone() {
            if Path::new(&rb).is_relative() {
                let abs = novel_genius_core::project::absolutize_resource(&rb, source.parent());
                project.extras.resource_base = Some(abs.display().to_string());
            }
        }
        let meta = project.encoding_meta()?;
        let newline = project.newline_kind()?;
        // 插图基准目录取存档记录的源 TXT 目录，而不是项目文件所在目录；
        // 另存项目时继续保留原始源路径，资源解析不随存档位置漂移。
        let base = opened.resource_base;
        // NG-134（三轮）：相对源路径按**项目目录**绝对化（与资源基准 NG-125
        // 同一语义）——旧项目的相对 source_path 若按调用时 CWD 解释（另存时
        // from_book 的 absolute_source_path），副本重开会解析到工作目录的同名
        // 源稿（审查实测黄图变粉图）。
        // NG-154（五轮）：源路径用**词法绝对化**（不解析符号链接）——
        // bundle/a.txt（符号链接 → original/a.txt）的资源解释基准是 bundle/
        // （用户所见目录）；canonicalize 会把基准漂移到 original/（审查实测
        // 绿图变红图）。物理路径仅供文件身份判断。
        let original = project.source_path.clone().map(|sp| {
            if Path::new(&sp).is_relative() {
                novel_genius_core::project::lexical_absolutize(&sp, source.parent())
            } else {
                PathBuf::from(sp)
            }
        });
        // NG-008：另存项目保留原存档的规则/方案/工作现场；导出配置未显式指定时继承。
        let saved = project.clone();
        if !opts.explicit.contains("--format") {
            // 存档格式标签统一走核心解析；未记录时 CLI 默认 MOBI 双格式。
            opts.formats = project
                .extras
                .kindle_formats()
                .unwrap_or(&[KindleFormat::Dual]);
        }
        let mut book = project.book;
        if let Some(t) = &opts.title {
            book.title = t.clone();
        }
        if let Some(a) = &opts.author {
            book.author = Some(a.clone());
        }
        (book, meta, newline, base, original, Some(saved))
    } else {
        let raw = fs::read(&source)?;
        let (decoded, meta) = match opts.encoding {
            Some(enc) => decode_with_encoding(&raw, enc)?,
            None => decode_strict_with_meta(&raw)?,
        };
        drop(raw);
        // 在归一化前记录源换行风格，供 --save-project 回写。
        let newline = detect_newline(&decoded);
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
        let book = if let Some(n) = opts.split_length {
            OwnedBook::split_by_length_with_mode(
                &text,
                &title,
                author.as_deref(),
                n,
                opts.split_mode.unwrap_or_default(),
            )?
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
        let base = source
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        (book, meta, newline, base, Some(source.clone()), None)
    };
    let before = summary(&workflow::Analysis::new(&book));
    println!(
        "编码 {:?}，BOM={}；归一化前：{before}",
        meta.encoding, meta.has_bom
    );
    if book.chapters.iter().all(|c| c.heading.is_none()) {
        eprintln!("未识别到标题，保留全文为一章。可用 --heading 指定标题规则。");
    }

    let mut plan = load_plan(&opts)?;
    plan.reorder |= opts.reorder;
    if let Some(m) = easypub_migration(&opts)? {
        print!("{}", legacy_import::easypub_map::mapping_report(&m));
    }
    let library = build_library(&opts)?;
    // 统一服务层装配（报告 §2.3）：与桌面共用同一处理入口。
    let pairs = load_pairs(&opts)?;
    let pinyin = load_pinyin(&opts)?;
    let mut req = service::ProcessingRequest::new(
        plan.clone(),
        library.clone(),
        pairs.clone(),
        pinyin.clone(),
    );
    req.delete_duplicates = opts.delete_duplicates;
    req.renumber = opts.renumber.map(|n| (n, opts.reset_volume));
    let outcome = service::process(&req, book)?;
    let book = &outcome.book;
    let report = &outcome.report;
    if !report.rules.is_empty() {
        println!("规则：{}", report.rules);
    }
    if opts.delete_duplicates {
        println!("删除完全重复章 {} 章（每组保留首个）", report.deleted);
    }
    if let Some(start) = opts.renumber {
        println!("重编号：从 {start} 起");
    }
    if let Some(path) = opts.chapter_list.as_ref() {
        workflow::write_new(path, heading::export_list(book).as_bytes())
            .map_err(|e| Error::Book(format!("导出章节清单失败：{e}")))?;
        println!("章节清单：{}", path.display());
    }
    println!("{}", report.summary());
    println!(
        "归一化后：{}；变更 {} 章",
        summary(&report.after),
        report.formatting.changed
    );
    if opts.audit {
        print_audit(book);
    }
    if let Some(path) = &opts.easypub_config {
        let raw =
            fs::read(path).map_err(|e| Error::Book(format!("读取 --easypub-config 失败：{e}")))?;
        let cfg = legacy_import::easypub::parse_config(&decode_strict(&raw)?.0)?;
        print!("{}", legacy_import::easypub::report(&cfg));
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

    let mut options = export_options(
        &opts,
        saved_project.as_ref().map(|p| &p.extras),
        if is_project { source.parent() } else { None },
    )?;
    // 插图相对路径以资源基准目录解析：TXT 为源文件目录，项目为存档记录的源目录。
    options.image_base = Some(resource_base.clone());
    // NG-060：CLI 复用桌面同一制作前检查（service::preflight）——阻断错误拒绝
    // 成书，风险项打印告警，统一所有成书入口的检查口径。
    let risky_rules = library
        .rules
        .iter()
        .filter(|r| r.enabled && r.replacement.as_deref() == Some(""))
        .count()
        + usize::from(library.literals_enabled && !library.literals.is_empty());
    let checks = service::preflight(service::PreflightInput {
        book: &outcome.book,
        image_base: options.image_base.as_deref(),
        dir,
        formats: opts.formats,
        converter: opts.converter.as_deref(),
        epub_version: options.version,
        font_missing: false,
        risky_rules,
    });
    for (level, msg) in &checks {
        if *level == 2 {
            return Err(Error::Book(format!("制作前检查阻断：{msg}")));
        }
        if *level == 1 {
            eprintln!("制作前检查注意：{msg}");
        }
    }
    // 沿用初次分章的边界；转换失败后仍保留已发布的 book.epub。
    if let Err(e) = outcome.publish(dir, opts.formats, opts.converter.as_deref(), &options) {
        let epub = dir.join("book.epub");
        if epub.is_file() {
            eprintln!("已保留 EPUB：{}", epub.display());
        }
        return Err(e);
    }
    println!(
        "{}：{}",
        match options.version {
            EpubVersion::V3 => "EPUB3",
            _ => "EPUB2",
        },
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
    if let Some(path) = &opts.save_project {
        if path.try_exists()? {
            return Err(Error::Book(format!(
                "项目文件已存在，不覆盖：{}",
                path.display()
            )));
        }
        let mut project = Project::from_book(
            outcome.book.clone(),
            library.clone(),
            plan.clone(),
            meta,
            newline,
            original_source.as_deref(),
        );
        let has = |flag: &str| opts.explicit.contains(flag);
        if let Some(saved) = &saved_project {
            // NG-008/NG-052/NG-126（二轮）：另存保留原规则库。--rules/
            // --rule-profile 整套替换；--custreg 追加正则不丢原定义；--remove
            // 只改删除清单不丢正则；均未显式则全量继承。
            if !has("--rules") && !has("--rule-profile") {
                let mut rules = saved.rules.clone();
                if has("--custreg") {
                    rules.rules.extend(library.rules.iter().cloned());
                }
                if has("--remove") {
                    rules.literals = library.literals.clone();
                    rules.literals_enabled = library.literals_enabled;
                }
                project.rules = rules;
            }
            // NG-008/NG-026：另存保留原方案。显式整套方案（--plan/--auto）整体
            // 替换；局部开关（--convert/--convert-phrases/--easypub-migrate/
            // --reorder）只覆盖对应字段，不清空原方案的缩进/重排等其余配置。
            if has("--plan") || has("--auto") {
                project.plan = plan.clone();
            } else {
                let mut sp = saved.plan.clone();
                if has("--convert") {
                    sp.convert = opts.convert;
                }
                if has("--convert-phrases") {
                    sp.convert_phrases = true;
                }
                // NG-126（二轮）：--reorder 本次已执行（plan.reorder |= opts.reorder），
                // 另存方案须同样记录——重开整理不得回到倒序。
                if has("--reorder") {
                    sp.reorder = true;
                }
                if has("--easypub-migrate") {
                    if let Some(m) = easypub_migration(&opts)? {
                        m.apply_to_plan(&mut sp);
                    }
                }
                project.plan = sp;
            }
            project.extras = saved.extras.clone();
            project.view_state = saved.view_state.clone();
        }
        // NG-026：显式导入的错字词对/拼音词表写入项目词典，另存不丢失。
        if has("--review") {
            project.extras.review_pairs = pairs.clone();
        }
        if has("--pinyin") {
            project.extras.pinyin_pairs = pinyin.clone();
        }
        // 显式导出配置写回 extras，保证另存项目与本次成书配置一致。
        if has("--epub3") || saved_project.is_none() {
            project.extras.epub_version = Some(match options.version {
                EpubVersion::V3 => 3,
                _ => 2,
            });
        }
        // Custom 主题仅可能来自 --easypub-migrate 的行高/字号映射（--style 无 custom 预设）。
        if has("--style")
            || saved_project.is_none()
            || options.style.theme == novel_genius_core::epub_style::Theme::Custom
        {
            project.extras.theme = Some(
                match options.style.theme {
                    novel_genius_core::epub_style::Theme::Webnovel => "webnovel",
                    novel_genius_core::epub_style::Theme::Classic => "classic",
                    novel_genius_core::epub_style::Theme::Custom => "custom",
                    _ => "simple",
                }
                .to_owned(),
            );
            if options.style.theme == novel_genius_core::epub_style::Theme::Custom {
                project.extras.custom_style = Some(options.style.clone());
            }
        }
        if has("--cover") || saved_project.is_none() {
            project.extras.cover = match &options.cover {
                Cover::Image { bytes, mime } => Some(novel_genius_core::project::ProjectCover {
                    mime: mime.clone(),
                    bytes: bytes.clone(),
                }),
                Cover::Text => None,
            };
        }
        if has("--embed-font") || saved_project.is_none() {
            project.extras.font_path = opts.embed_font.as_ref().map(|p| p.display().to_string());
            project.extras.embed_font = Some(options.embed_font.is_some());
        }
        if has("--format") || saved_project.is_none() {
            project.extras.kindle_format = Some(kindle_format_label(opts.formats).to_owned());
        }
        // NG-046：跨目录另存时把资源基准固定为原资源目录（绝对路径），
        // 避免可移植项目另存后相对插图漂移到新目录、误用同名图。
        let orig_base = fs::canonicalize(&resource_base).unwrap_or_else(|_| resource_base.clone());
        let target_parent = path.parent().unwrap_or(Path::new("."));
        let target_canon =
            fs::canonicalize(target_parent).unwrap_or_else(|_| target_parent.to_path_buf());
        if target_canon != orig_base {
            project.extras.resource_base = Some(orig_base.display().to_string());
        }
        // NG-099：相对字体路径固定为绝对，基于其**实际解析基准**——项目输入为原
        // 项目目录（字体按项目目录解析），TXT 直接成书为调用时 CWD（--embed-font
        // 按 CWD 读取）。与插图资源基准无关，也不以是否跨资源目录为前提：只要字体
        // 是相对路径就固定，避免另存到任意目录后字体漂移到新项目目录而丢失。
        if let Some(fp) = project.extras.font_path.clone() {
            if Path::new(&fp).is_relative() {
                // 区分字体来源（R12 P1-04）：显式 --embed-font 按调用 CWD 读取；
                // 继承项目字体按原项目目录（相对打开项目时也绝对化）；TXT 直接成书
                // 按 CWD。最终拼接结果再绝对化，避免相对项目目录导致字体路径漂移。
                // CWD 绝对化（canonicalize 解析 Windows 短名等），字体缺失也保留
                // 正确的绝对预期位置。
                let cwd_canon = || {
                    std::env::current_dir()
                        .ok()
                        .map(|d| fs::canonicalize(&d).unwrap_or(d))
                };
                let font_base = if has("--embed-font") {
                    cwd_canon()
                } else if is_project {
                    // 仅文件名打开项目时 parent() 为空路径，项目目录即调用 CWD；
                    // 非空父目录绝对化（相对打开也正确）。
                    match source.parent().filter(|d| !d.as_os_str().is_empty()) {
                        Some(d) => fs::canonicalize(d).ok(),
                        None => cwd_canon(),
                    }
                } else {
                    cwd_canon()
                }
                .unwrap_or_else(|| target_parent.to_path_buf());
                let joined = font_base.join(&fp);
                // 不依赖字体文件存在才绝对化：缺失时保留正确的绝对预期位置。
                let abs = fs::canonicalize(&joined).unwrap_or_else(|_| {
                    if joined.is_absolute() {
                        joined
                    } else {
                        std::env::current_dir()
                            .map(|c| c.join(&joined))
                            .unwrap_or(joined)
                    }
                });
                project.extras.font_path = Some(abs.display().to_string());
            }
        }
        // 完整记录本次 CLI 制作（报告 §2.5 处理历史）。
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        project.extras.history.insert(
            0,
            novel_genius_core::project::ProcessingRecord {
                at,
                action: "CLI 成书".into(),
                detail: format!(
                    "{} · {} 章 · 输出 {}",
                    match options.version {
                        EpubVersion::V3 => "EPUB3",
                        _ => "EPUB2",
                    },
                    outcome.book.chapters.len(),
                    dir.display()
                ),
            },
        );
        project.extras.history.truncate(50);
        // 原子拒覆盖新建（save_new）：即便并发另存同一目标，落盘时也拒绝覆盖，
        // 不依赖前面的 try_exists 检查（检查-写入存在并发窗口）。
        project
            .save_new(path)
            .map_err(|e| Error::Book(format!("保存项目失败（目标已存在或不可写）：{e}")))?;
        println!("项目存档：{}", path.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    // Rust 运行时默认把 SIGPIPE 设为 SIG_IGN：管道消费方（head/less）提前关闭后，
    // 后续 println! 会 panic 并以退出码 101 结束。CLI 面向脚本与管道场景，先恢复
    // 系统默认的「以 SIGPIPE 信号终止」语义（shell 显示 141），不再视为程序崩溃。
    #[cfg(unix)]
    // SAFETY：进程启动最早期调用，单线程且无其他信号处理注册，无竞态。
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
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
