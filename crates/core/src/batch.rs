//! 批量校对 + 导出：逐文件 读取 → 严格解码 → LF 归一 → 保守元数据建议 →
//! 分章 → 已授权规则（校验编辑边界）→ 按章排版 → 按选定样式导出到 `out_dir/<主名>/`。
//!
//! 输入只读，绝不写回；输出目录已存在时自动改用 `<主名>-2`、`<主名>-3`…
//! 的新子目录，不覆盖旧结果。单个文件失败只记入报告，不中断整批。
//! `formats` 为空且 `export_epub` 为 true 时只导出 EPUB，不依赖 Calibre。

use crate::{
    automation::Plan, epub::ExportOptions, kindle::KindleFormat, model::OwnedBook, publication,
    rulelib::RuleLibrary, text, workflow::Workflow, Error, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
};

/// 一批输入文件共享同一规则库与导出设置。
#[derive(Debug, Clone)]
pub struct BatchJob {
    pub inputs: Vec<PathBuf>,
    pub rules: RuleLibrary,
    pub out_dir: PathBuf,
    /// 需要 Calibre 的 Kindle 格式；为空则不调用外部转换器。
    pub formats: Vec<KindleFormat>,
    /// 是否导出 EPUB。EPUB 同时是 Kindle 转换的中间产物：只要 `formats`
    /// 非空就总会生成；本开关只决定“无 Kindle 格式时是否仍导出 EPUB”。
    /// 两者皆否时只校对统计，不产生任何输出文件。
    pub export_epub: bool,
}

/// 单个输入文件的处理结果。`chapters` 在校对后的文本上统计；失败为 0。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReport {
    pub file: String,
    pub ok: bool,
    pub message: String,
    pub chapters: usize,
}

/// 顺序处理整批文件。`progress(已完成索引从 0 起, 总数, 当前文件路径)`
/// 在每个文件开始前回调一次。规则编译失败属整批错误：所有文件记为失败。
/// 本函数不 panic、不中断，错误全部落入 [`BatchReport`]。
pub fn run(
    job: &BatchJob,
    converter: Option<&Path>,
    progress: impl FnMut(usize, usize, &str),
) -> Vec<BatchReport> {
    run_with_plan(
        job,
        converter,
        &Plan::default(),
        &ExportOptions::default(),
        progress,
    )
}

/// 与单本共用排版方案和 EPUB 样式；规则只编译一次，不隐式开启字典或导入规则。
pub fn run_with_plan(
    job: &BatchJob,
    converter: Option<&Path>,
    plan: &Plan,
    options: &ExportOptions,
    progress: impl FnMut(usize, usize, &str),
) -> Vec<BatchReport> {
    run_with_pairs(job, converter, plan, options, Vec::new(), progress)
}

pub fn run_with_pairs(
    job: &BatchJob,
    converter: Option<&Path>,
    plan: &Plan,
    options: &ExportOptions,
    pairs: Vec<(String, String)>,
    progress: impl FnMut(usize, usize, &str),
) -> Vec<BatchReport> {
    run_controlled(
        job,
        converter,
        plan,
        options,
        pairs,
        &BatchControl::default(),
        progress,
    )
}

/// 批处理控制项：用户拼音词表、协作取消标志、失败重试次数。
#[derive(Clone)]
pub struct BatchControl {
    /// 用户确认的拼音→汉字词表（与单本/桌面同一 `Workflow::with_pinyin`）。
    pub pinyin: Vec<(String, String)>,
    /// 置 true 后不再开始新文件，剩余文件记为「已取消」；正在处理的当前文件不中断。
    pub cancel: std::sync::Arc<AtomicBool>,
    /// 单个文件失败后的额外重试次数（0 表示不重试）；重试期间仍响应取消。
    pub retries: usize,
}

impl Default for BatchControl {
    fn default() -> Self {
        Self {
            pinyin: Vec::new(),
            cancel: std::sync::Arc::new(AtomicBool::new(false)),
            retries: 0,
        }
    }
}

/// 完整批处理：在 [`run_with_pairs`] 基础上支持用户拼音词表、协作取消与失败重试
/// （见 [`BatchControl`]）。规则只编译一次；输入只读；单文件失败/取消只记入报告，
/// 不 panic、不中断整批。每本书只分配一个输出目录，重试按阶段续跑（见
/// [`crate::workflow::PublishProgress`]），不重复生成半成品目录。
pub fn run_controlled(
    job: &BatchJob,
    converter: Option<&Path>,
    plan: &Plan,
    options: &ExportOptions,
    pairs: Vec<(String, String)>,
    control: &BatchControl,
    progress: impl FnMut(usize, usize, &str),
) -> Vec<BatchReport> {
    run_controlled_with_hooks(
        job,
        converter,
        plan,
        options,
        pairs,
        control,
        &BatchHooks::default(),
        progress,
    )
}

/// 批处理会话钩子（P1-05）：`resume` 提供上次的逐书进度（已完成的书跳过，
/// 失败/中断的书沿用同一输出目录与发布阶段续跑）；`persist` 在每本书
/// 状态变化后回调，供界面把进度实时落盘，而不是整批结束才写会话。
#[derive(Clone, Default)]
pub struct BatchHooks {
    pub resume: Vec<BookProgress>,
    pub persist: Option<PersistHook>,
}

/// 逐书进度持久化回调（共享不可变，供界面实时落盘）。
pub type PersistHook = std::sync::Arc<dyn Fn(&[BookProgress]) + Send + Sync>;

/// 与 [`run_controlled`] 相同，另带会话续跑与逐书持久化钩子。
// 参数与 run_controlled 一一对应再加 hooks；拆分会破坏两个入口的对称性。
#[allow(clippy::too_many_arguments)]
pub fn run_controlled_with_hooks(
    job: &BatchJob,
    converter: Option<&Path>,
    plan: &Plan,
    options: &ExportOptions,
    pairs: Vec<(String, String)>,
    control: &BatchControl,
    hooks: &BatchHooks,
    mut progress: impl FnMut(usize, usize, &str),
) -> Vec<BatchReport> {
    let total = job.inputs.len();
    let mut reports = Vec::with_capacity(total);
    // 逐书进度：优先沿用上次会话状态（续跑），否则从 Pending 开始。
    // RefCell 便于发布阶段回调在 attempt_one 执行中即时落盘（NG-057）。
    let books = std::cell::RefCell::new(
        job.inputs
            .iter()
            .map(|input| {
                let file = input.display().to_string();
                let mut bp = hooks
                    .resume
                    .iter()
                    .find(|b| b.file == file)
                    .cloned()
                    .unwrap_or(BookProgress {
                        file: file.clone(),
                        ..BookProgress::default()
                    });
                // NG-020/044：输入文件在上次处理后已修改 → 作废该书旧进度整体重处理，
                // 绝不沿用旧的已完成阶段（避免旧 TXT 与新 EPUB 混用）。内容校验值
                // 确保同大小同时间的修改也能识别；旧会话无校验值时退回大小+时间。
                if bp.stage != BookStage::Pending
                    && (bp.input_size > 0 || bp.input_mtime > 0 || bp.input_hash != 0)
                {
                    if let Some((size, mtime, hash)) = input_fingerprint(input) {
                        let changed = size != bp.input_size
                            || mtime != bp.input_mtime
                            || (bp.input_hash != 0 && hash != bp.input_hash);
                        if changed {
                            bp = BookProgress {
                                file,
                                message: "原始小说在上次处理后已修改，将重新处理".into(),
                                ..BookProgress::default()
                            };
                        }
                    }
                }
                bp
            })
            .collect::<Vec<BookProgress>>(),
    );
    let persist = |books: &[BookProgress]| {
        if let Some(p) = &hooks.persist {
            p(books);
        }
    };
    persist(&books.borrow());
    // PublicationContext：本批次唯一身份与实际处理方案版本（生效配置指纹），
    // 随每本书制作写入身份标记供清单溯源（不参与归属门禁）。
    let profile_version =
        crate::service::organize_fingerprint(plan, &job.rules, &pairs, &control.pinyin);
    let batch_id = {
        use std::hash::{BuildHasher, Hasher};
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let rnd = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        format!("{nanos:x}-{rnd:016x}")
    };
    // 统一服务层装配（报告 §7.2）：批处理与桌面/CLI 单本共用同一处理入口。
    let request = crate::service::ProcessingRequest::new(
        plan.clone(),
        job.rules.clone(),
        pairs,
        control.pinyin.clone(),
    );
    let workflow = crate::service::prepare(&request);
    // 转换器缺失是确定性错误：整批立即失败，不逐本尝试、不重试、不产出半成品。
    let converter_missing = (!job.formats.is_empty()
        && crate::kindle::calibre::locate(converter).is_none())
    .then(|| {
        format!(
            "未找到 Calibre 转换器 ebook-convert（指定路径：{}）。请安装 Calibre 或指定正确路径；仅导出 EPUB 可去掉 Kindle 格式。",
            converter.map_or_else(|| "自动探测".to_owned(), |p| p.display().to_string())
        )
    });
    for (i, input) in job.inputs.iter().enumerate() {
        if control.cancel.load(AtomicOrdering::Relaxed) {
            let mut b = books.borrow_mut();
            for (remaining, book) in job.inputs[i..].iter().zip(&mut b[i..]) {
                // NG-034：已完成的书保持 Done，不得因再取消被误标为取消。
                if book.stage == BookStage::Done {
                    reports.push(BatchReport {
                        file: remaining.display().to_string(),
                        ok: true,
                        message: book.message.clone(),
                        chapters: book.chapters,
                    });
                    continue;
                }
                book.stage = BookStage::Cancelled;
                book.message = "已取消".into();
                reports.push(BatchReport {
                    file: remaining.display().to_string(),
                    ok: false,
                    message: "已取消".into(),
                    chapters: 0,
                });
            }
            drop(b);
            persist(&books.borrow());
            break;
        }
        let file = input.display().to_string();
        // 上次已完成的书：NG-035/045 按执行配置校验全部预期产物仍存在才沿用，
        // 缺失（TXT/EPUB/各 Kindle 格式/报告）则重新处理。
        if books.borrow()[i].stage == BookStage::Done {
            let (dir, input_hash, epub_hash, session_pid) = {
                let b = books.borrow();
                (
                    b[i].dir.clone(),
                    b[i].input_hash,
                    b[i].epub_hash,
                    b[i].publish.publication_id,
                )
            };
            // NG-090：Done 续跑须重新确认输入版本——排队/处理期间原始小说被修改
            // 即重做，不能仅凭上次记录的摘要沿用（输入哈希为 0 的旧会话也重做）。
            let input_unchanged = input_hash != 0
                && fs::read(input)
                    .map(|bytes| fnv1a(&bytes) == input_hash)
                    .unwrap_or(false);
            let artifacts_ok = input_unchanged
                && dir
                    .as_ref()
                    .map(|d| {
                        // 仅校对（无导出）不产文件，视为有效。
                        if !job.export_epub && job.formats.is_empty() {
                            return true;
                        }
                        // NG-090：Done 与其他状态同一内容标准——绑定身份与产物摘要。
                        done_artifacts_bound(
                            d,
                            &job.formats,
                            &file,
                            input_hash,
                            epub_hash,
                            session_pid,
                        )
                        // R13/NG-074：资源内容版本变化（图片/字体/封面）须重做。
                        && done_resources_unchanged(d, input, options)
                    })
                    .unwrap_or(false);
            if artifacts_ok {
                let b = books.borrow();
                reports.push(BatchReport {
                    file,
                    ok: true,
                    message: b[i].message.clone(),
                    chapters: b[i].chapters,
                });
                continue;
            }
            books.borrow_mut()[i] = BookProgress {
                file: file.clone(),
                message: "已完成产物缺失或输入已变化，将重新处理".into(),
                ..BookProgress::default()
            };
        }
        progress(i, total, &file);
        if let Some(message) = &converter_missing {
            {
                let mut b = books.borrow_mut();
                b[i].stage = BookStage::Failed;
                b[i].message = message.clone();
            }
            reports.push(BatchReport {
                file,
                ok: false,
                message: message.clone(),
                chapters: 0,
            });
            persist(&books.borrow());
            continue;
        }
        // NG-062：读取与版本校验同一操作——读一次字节，基于实际内容算指纹，
        // 与上次已完成阶段的输入版本比较；排队/处理期间被修改则作废全部已
        // 完成阶段，绝不复用旧 TXT 配新 EPUB。同一份字节直接用于解码整理。
        let input_bytes = fs::read(input);
        if let Ok(bytes) = &input_bytes {
            let hash = fnv1a(bytes);
            let (prev_hash, prev_size) = {
                let b = books.borrow();
                (b[i].input_hash, b[i].input_size)
            };
            if prev_hash != 0 && (hash != prev_hash || bytes.len() as u64 != prev_size) {
                let mut b = books.borrow_mut();
                b[i].publish = Default::default();
                b[i].dir = None;
                b[i].message = "原始小说在上次处理后已修改，将重新处理".into();
            }
            let mut b = books.borrow_mut();
            b[i].input_size = bytes.len() as u64;
            b[i].input_hash = hash;
            if let Ok(meta) = fs::metadata(input) {
                if let Some(d) = meta
                    .modified()
                    .ok()
                    .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                {
                    b[i].input_mtime = d.as_secs();
                }
            }
        }
        let mut state = BookState {
            outcome: None,
            dir: books.borrow()[i].dir.clone(),
            publish: crate::workflow::PublishProgress::restore(books.borrow()[i].publish.clone()),
            ..BookState::default()
        };
        // 产物内容验证统一在 attempt_one 的 reconcile_progress 中按当前书稿执行。
        books.borrow_mut()[i].stage = BookStage::Running;
        persist(&books.borrow());
        // NG-057：发布阶段回调即时落盘当前书的目录与阶段进度。
        let stage_cb = |snap: &crate::workflow::PublishSnapshot, dir: Option<&Path>| {
            {
                let mut b = books.borrow_mut();
                b[i].publish = snap.clone();
                if let Some(d) = dir {
                    b[i].dir = Some(d.to_path_buf());
                }
            }
            persist(&books.borrow());
        };
        let mut result = attempt_one(
            input,
            input_bytes.as_deref().ok(),
            job,
            &workflow,
            converter,
            options,
            &mut state,
            &control.cancel,
            &stage_cb,
            &batch_id,
            &profile_version,
        );
        // NG-034：每次尝试后立即落盘目录与发布阶段，制作中异常退出也可续跑。
        {
            let mut b = books.borrow_mut();
            b[i].dir = state.dir.clone();
            b[i].publish = state.publish.snapshot();
            // NG-094：备用读取路径的版本也在此落盘（主读取路径已在前面记录）。
            if state.input_hash != 0 {
                b[i].input_hash = state.input_hash;
                b[i].input_size = state.input_size;
                b[i].input_mtime = state.input_mtime;
            }
        }
        persist(&books.borrow());
        let mut attempt = 0;
        while result.is_err()
            && attempt < control.retries
            && !control.cancel.load(AtomicOrdering::Relaxed)
            && matches!(&result, Err(e) if !deterministic_error(e))
        {
            attempt += 1;
            result = attempt_one(
                input,
                input_bytes.as_deref().ok(),
                job,
                &workflow,
                converter,
                options,
                &mut state,
                &control.cancel,
                &stage_cb,
                &batch_id,
                &profile_version,
            );
            {
                let mut b = books.borrow_mut();
                b[i].dir = state.dir.clone();
                b[i].publish = state.publish.snapshot();
                if state.input_hash != 0 {
                    b[i].input_hash = state.input_hash;
                    b[i].input_size = state.input_size;
                    b[i].input_mtime = state.input_mtime;
                }
            }
            persist(&books.borrow());
        }
        match result {
            Ok((chapters, message)) => {
                // NG-090/095：记录验证时绑定的 EPUB 内容摘要（非事后重读磁盘），
                // Done 续跑据此绑定内容，制作期间被替换的 EPUB 不会被认证为正确。
                let epub_hash = state.publish.verified_hash("book.epub").unwrap_or(0);
                {
                    let mut b = books.borrow_mut();
                    b[i].stage = BookStage::Done;
                    b[i].chapters = chapters;
                    b[i].message = message.clone();
                    b[i].epub_hash = epub_hash;
                }
                reports.push(BatchReport {
                    file,
                    ok: true,
                    message,
                    chapters,
                })
            }
            Err(e) => {
                let message = if attempt > 0 {
                    format!("{e}（重试 {attempt} 次仍失败）")
                } else {
                    e.to_string()
                };
                {
                    let mut b = books.borrow_mut();
                    b[i].stage = if control.cancel.load(AtomicOrdering::Relaxed) {
                        BookStage::Cancelled
                    } else {
                        BookStage::Failed
                    };
                    b[i].message = message.clone();
                }
                reports.push(BatchReport {
                    file,
                    ok: false,
                    message,
                    chapters: 0,
                })
            }
        }
        persist(&books.borrow());
    }
    reports
}

/// 确定性错误：重试必然得到同样结果（编码损坏、规则编译失败、转换器无法启动、
/// 插图缺失、编辑冲突等），直接报告用户，不消耗重试次数。
fn deterministic_error(e: &Error) -> bool {
    match e {
        Error::Encoding(_) | Error::Import { .. } | Error::RegexCompile { .. } | Error::Edit(_) => {
            true
        }
        Error::Book(m) => {
            m.contains("规则编译失败")
                || m.contains("无法启动")
                || m.contains("插图无法嵌入")
                || m.contains("插图缺失")
                || m.contains("制作前检查未通过")
        }
        _ => false,
    }
}

/// 单本书的跨尝试状态：整理结果与输出目录只产生一次，发布进度按阶段累积。
#[derive(Default)]
struct BookState {
    outcome: Option<crate::workflow::Outcome>,
    dir: Option<PathBuf>,
    publish: crate::workflow::PublishProgress,
    /// NG-094：本次实际使用字节的内容版本（主读取/备用读取都记录），
    /// 供调用方落盘，确保备用读取路径也有版本依据。
    input_hash: u64,
    input_size: u64,
    /// NG-094：备用读取路径同步记录修改时间，三项输入版本元数据完整。
    input_mtime: u64,
}

/// 一次尝试：未完成的阶段才执行。读取/解码/整理只做一次；输出目录只分配一次；
/// TXT/EPUB/各格式按 [`crate::workflow::PublishProgress`] 跳过已完成部分。
#[allow(clippy::too_many_arguments)]
fn attempt_one(
    input: &Path,
    input_bytes: Option<&[u8]>,
    job: &BatchJob,
    workflow: &Result<Workflow>,
    converter: Option<&Path>,
    options: &ExportOptions,
    state: &mut BookState,
    cancel: &AtomicBool,
    on_stage: &dyn Fn(&crate::workflow::PublishSnapshot, Option<&Path>),
    batch_id: &str,
    profile_version: &str,
) -> Result<(usize, String)> {
    if state.outcome.is_none() {
        let flow = workflow.as_ref().map_err(|e| Error::Edit(e.to_string()))?;
        // NG-062：优先使用版本校验时已读取的同一份字节，避免重复读大文件。
        // NG-083：备用读取路径（首次读取失败）未经版本校验，强制重置已完成
        // 阶段，绝不复用可能属于旧版本的产物。
        let bytes = match input_bytes {
            Some(b) => b.to_vec(),
            None => {
                state.publish = Default::default();
                state.dir = None;
                fs::read(input)?
            }
        };
        // NG-094：无论主读取还是备用读取，都基于实际使用的字节记录内容版本，
        // 供调用方落盘——备用读取路径同样有版本依据，续跑可校验输入是否变化。
        state.input_hash = fnv1a(&bytes);
        state.input_size = bytes.len() as u64;
        // NG-094：备用读取路径也同步记录修改时间，三项输入版本元数据完整。
        state.input_mtime = fs::metadata(input)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let (decoded, _meta) = text::decode_strict_with_meta(&bytes)?;
        let normalized = text::normalize_to_lf(&decoded);
        let stem = input
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "book".to_owned());
        let (title, author) = publication::suggest_metadata(&stem, &normalized);
        let owned = OwnedBook::from_text(&normalized, &title, author.as_deref(), None)?;
        state.outcome = Some(flow.run(owned)?);
    }
    let outcome = state.outcome.as_ref().expect("outcome prepared");
    let chapters = outcome.book.chapters.len();
    let summary = outcome.report.summary();
    if !job.export_epub && job.formats.is_empty() {
        return Ok((chapters, format!("校对完成（未导出），{summary}")));
    }
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "book".to_owned());
    if state.dir.is_none() {
        state.dir = Some(fresh_output_dir(&job.out_dir, &stem));
    }
    let mut dir = state.dir.clone().expect("dir allocated");
    // 插图相对路径以该输入文件所在目录解析。
    let mut options = options.clone();
    options.image_base = input.parent().map(Path::to_path_buf);
    // 批处理输出根目录按需创建（与 publish_staged 同一行为），使制作前检查的
    // 输出目录可用性判断基于真实存在的上级目录。
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)?;
    }
    // NG-060：批处理复用与 CLI/桌面同一制作前检查（service::preflight）。阻断级
    // （2）错误直接失败该书（此时尚未发布，不产生半成品目录）；风险级（1）计入
    // 报告提示，统一所有成书入口的检查口径（空章/重号/缺作者/缺图/Calibre 等）。
    let risky_rules = job
        .rules
        .rules
        .iter()
        .filter(|r| r.enabled && r.replacement.as_deref() == Some(""))
        .count()
        + usize::from(job.rules.literals_enabled && !job.rules.literals.is_empty());
    let checks = crate::service::preflight(crate::service::PreflightInput {
        book: &outcome.book,
        image_base: options.image_base.as_deref(),
        dir: &dir,
        formats: &job.formats,
        converter,
        epub_version: options.version,
        font_missing: false,
        risky_rules,
    });
    // 插图缺失属 EPUB 阶段失败：由 publish_staged 在写出 TXT 后按阶段报错（保留
    // 部分产物供 Failed 续跑校验，NG-063），不在此预先阻断；其余阻断级（书名/
    // 输出目录不可用）才整本拒绝。插图缺失与风险级一并计入报告提示。
    let blocks: Vec<&str> = checks
        .iter()
        .filter(|(lv, t)| *lv == 2 && !t.contains("插图缺失"))
        .map(|(_, t)| t.as_str())
        .collect();
    if !blocks.is_empty() {
        return Err(Error::Book(format!(
            "制作前检查未通过：{}",
            blocks.join("；")
        )));
    }
    let preflight_warnings: Vec<String> = checks
        .iter()
        .filter(|(lv, t)| *lv == 1 || (*lv == 2 && t.contains("插图缺失")))
        .map(|(_, t)| t.clone())
        .collect();
    // NG-090/091/092/093：按当前书稿内容 + 目录归属验证磁盘已有产物，统一所有
    // 恢复状态。归属不符（他书/他版本）或无标记目录不接管、不修改，另配新目录。
    let book_id = input.display().to_string();
    let owned = outcome.reconcile_progress(
        &mut state.publish,
        &dir,
        &job.formats,
        job.export_epub,
        &options,
        &book_id,
        state.input_hash,
    );
    // NG-106：拒绝接管必须可报告——把具体原因写进结果消息，不再静默换目录。
    let mut resume_note = String::new();
    if !owned {
        // 目录属其他书籍/版本或来源不明：绝不改写其中文件，重新分配全新目录。
        let reason = resume_reject_reason(
            &dir,
            &book_id,
            state.input_hash,
            state.publish.publication_id(),
        );
        resume_note = format!(
            "；注：原目录 {} 归属校验未通过（{reason}），已改用新目录，原目录未改动",
            dir.display()
        );
        state.publish = Default::default();
        dir = fresh_output_dir(&job.out_dir, &stem);
        state.dir = Some(dir.clone());
    }
    // PublicationContext：批次/方案版本身份随制作写入身份标记（清单溯源，不参与
    // 归属门禁）。续跑沿用会话已记录值，首次制作填入本批次/本方案版本。
    state
        .publish
        .set_publication_context(batch_id, profile_version);
    // NG-057：每完成一个发布阶段即回调落盘（含当前输出目录）。
    let dir_owned = dir.clone();
    let stage_cb = |snap: &crate::workflow::PublishSnapshot| {
        on_stage(snap, Some(dir_owned.as_path()));
    };
    outcome.publish_staged(
        &dir,
        &job.formats,
        converter,
        &options,
        &mut state.publish,
        Some(cancel),
        Some(&stage_cb),
        Some((&book_id, state.input_hash)),
    )?;
    let warning_suffix = if preflight_warnings.is_empty() {
        String::new()
    } else {
        format!("；制作前检查注意：{}", preflight_warnings.join("、"))
    };
    Ok((
        chapters,
        format!(
            "{summary}；已导出到 {}{warning_suffix}{resume_note}",
            dir.display()
        ),
    ))
}

/// 文件名自然排序：数字段按数值比较（「第2章」<「第10章」），其余按字符；
/// 数值相同则前导零少者在前。用于批处理按文件名稳定排序。
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                if x.is_ascii_digit() && y.is_ascii_digit() {
                    let na: String = ai.by_ref().take_while(char::is_ascii_digit).collect();
                    let nb: String = bi.by_ref().take_while(char::is_ascii_digit).collect();
                    let ta = na.trim_start_matches('0');
                    let tb = nb.trim_start_matches('0');
                    let ord = ta
                        .len()
                        .cmp(&tb.len())
                        .then_with(|| ta.cmp(tb))
                        .then_with(|| na.len().cmp(&nb.len()));
                    if ord != Ordering::Equal {
                        return ord;
                    }
                } else {
                    ai.next();
                    bi.next();
                    let ord = x.cmp(&y);
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
            }
        }
    }
}

/// 把输入路径展开为去重、自然排序的 TXT 文件列表：目录按 `recursive` 递归收集，
/// 文件直接纳入；仅保留 `.txt`（不区分大小写）。输入不存在时报错。
///
/// 这是不掌握输出目录的兼容入口。导出批处理应使用
/// [`collect_inputs_with_output`]，避免把上一轮 `book.txt` 当作新输入。
pub fn collect_inputs(inputs: &[PathBuf], recursive: bool) -> Result<Vec<PathBuf>> {
    collect_inputs_inner(inputs, recursive, None)
}

/// 输出目录标记文件名（P1-06）：凡含此文件的目录都视为历史输出，
/// 递归扫描时整目录跳过——即使本次选择了不同的输出目录，
/// 也不会把上一轮产物当作新输入。
pub const OUTPUT_MARKER: &str = ".novel-genius-output.json";

/// 在输出目录写入标记（幂等）。单本发布与批处理共用。
pub fn mark_output_dir(dir: &Path) -> Result<()> {
    let marker = dir.join(OUTPUT_MARKER);
    if marker.exists() {
        return Ok(());
    }
    let json = serde_json::json!({
        "tool": "novel-genius",
        "kind": "output",
        "at": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    });
    fs::write(
        &marker,
        serde_json::to_vec_pretty(&json).map_err(|e| Error::Book(e.to_string()))?,
    )?;
    Ok(())
}

/// 路径自身或任一祖先目录带输出标记。
fn is_marked_output(path: &Path) -> bool {
    path.ancestors().any(|a| a.join(OUTPUT_MARKER).is_file())
}

/// NG-091/095：成书身份标记文件名——记录目录归属（书籍标识 + 输入内容版本）
/// 与各已验证产物内容摘要，恢复时据此核对归属，禁止接管其他任务/书籍的目录。
pub const PUBLICATION_MARKER: &str = ".novel-genius-publication.json";

/// NG-090/091/092/095：成书身份——目录归属（book_id + 输入内容版本）与每个
/// 已验证产物的内容摘要。TXT/EPUB/各 Kindle 格式一并绑定，恢复时据此证明
/// 所有格式出自同一书稿，并禁止接管其他书籍/版本的目录。
#[derive(Debug, Clone)]
pub struct PublicationIdentity {
    pub book_id: String,
    pub input_hash: u64,
    /// 文件名 → 已验证内容 FNV-1a 摘要（book.txt/book.epub/book.azw3…）。
    pub files: std::collections::BTreeMap<String, u64>,
    /// R13/NG-095：Kindle 文件名 → 来源 EPUB 内容摘要。恢复时核对 Kindle 是否由
    /// 当前 EPUB 转换而来；上游 EPUB 变化则依赖它的 Kindle 失效（旧标记缺省为空）。
    pub sources: std::collections::BTreeMap<String, u64>,
    /// R14/NG-074：资源内容版本清单（插图/字体/封面 → 内容摘要）。
    /// None=旧版标记无资源清单（未知，退回仅产物摘要校验）；Some(空)=确认未使用
    /// 资源；Some(清单)=确认使用了具体资源。新版含空→非空变化也须比较重做。
    pub resources: Option<std::collections::BTreeMap<String, u64>>,
    /// R14/NG-091：独立制作任务身份（每次制作唯一，独立于 book_id/input_hash）。
    /// None=旧版标记无任务身份；Some=该目录归属此制作任务。恢复时会话任务身份
    /// 与目录不符则不接管，避免同一书稿不同制作任务相互改写成品。
    pub publication_id: Option<u64>,
    /// PublicationContext 收敛：所属批次身份（一次批处理运行唯一，组合同批多本
    /// 制作）。None=旧版标记/单本制作无批次。仅作清单溯源，不参与归属门禁。
    pub batch_id: Option<String>,
    /// PublicationContext 收敛：实际处理方案版本（生效配置指纹，见
    /// service::organize_fingerprint）。None=旧版标记未记录。仅作清单溯源。
    pub profile_version: Option<String>,
}

/// 写入成书身份标记（幂等覆盖）：book_id（输入文件标识）、input_hash（输入内容
/// 版本）、files（各已验证产物内容摘要）。
pub fn write_publication_identity(
    dir: &Path,
    book_id: &str,
    input_hash: u64,
    files: &std::collections::BTreeMap<String, u64>,
) -> Result<()> {
    write_publication_identity_with_sources(
        dir,
        book_id,
        input_hash,
        files,
        &std::collections::BTreeMap::new(),
    )
}

/// 写成书身份标记，附 Kindle 来源 EPUB 摘要（R13/NG-095）。
pub fn write_publication_identity_with_sources(
    dir: &Path,
    book_id: &str,
    input_hash: u64,
    files: &std::collections::BTreeMap<String, u64>,
    sources: &std::collections::BTreeMap<String, u64>,
) -> Result<()> {
    write_publication_identity_full(
        dir,
        book_id,
        input_hash,
        files,
        sources,
        &std::collections::BTreeMap::new(),
        None,
        None,
        None,
    )
}

/// 写成书身份标记，附 Kindle 来源 EPUB 摘要、资源内容版本清单与制作任务/批次/
/// 方案版本身份（R13/NG-074/NG-095、PublicationContext 收敛）。
#[allow(clippy::too_many_arguments)]
pub fn write_publication_identity_full(
    dir: &Path,
    book_id: &str,
    input_hash: u64,
    files: &std::collections::BTreeMap<String, u64>,
    sources: &std::collections::BTreeMap<String, u64>,
    resources: &std::collections::BTreeMap<String, u64>,
    publication_id: Option<u64>,
    batch_id: Option<&str>,
    profile_version: Option<&str>,
) -> Result<()> {
    let json = serde_json::json!({
        "tool": "novel-genius",
        "kind": "publication",
        "book_id": book_id,
        "input_hash": input_hash,
        "files": files,
        "sources": sources,
        "resources": resources,
        "publication_id": publication_id,
        "batch_id": batch_id,
        "profile_version": profile_version,
    });
    let bytes = serde_json::to_vec_pretty(&json).map_err(|e| Error::Book(e.to_string()))?;
    // NG-095：原子落盘（同目录临时文件 + 改名），中途失败不留半份身份标记，
    // 避免恢复时读到损坏身份而退回弱校验。
    use std::io::Write;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&bytes)?;
    tmp.persist(dir.join(PUBLICATION_MARKER))
        .map_err(|e| e.error)?;
    Ok(())
}

/// 读取成书身份标记；缺失/损坏返回 None。files 缺省为空（旧标记兼容）。
pub fn publication_identity(dir: &Path) -> Option<PublicationIdentity> {
    let s = fs::read_to_string(dir.join(PUBLICATION_MARKER)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    let book_id = v.get("book_id")?.as_str()?.to_owned();
    let input_hash = v.get("input_hash")?.as_u64()?;
    let mut files = std::collections::BTreeMap::new();
    if let Some(obj) = v.get("files").and_then(|f| f.as_object()) {
        for (name, val) in obj {
            if let Some(h) = val.as_u64() {
                files.insert(name.clone(), h);
            }
        }
    }
    let mut sources = std::collections::BTreeMap::new();
    if let Some(obj) = v.get("sources").and_then(|f| f.as_object()) {
        for (name, val) in obj {
            if let Some(h) = val.as_u64() {
                sources.insert(name.clone(), h);
            }
        }
    }
    // None=旧版无 resources 字段；Some=新版（含空清单）。
    let resources = v.get("resources").and_then(|f| f.as_object()).map(|obj| {
        let mut m = std::collections::BTreeMap::new();
        for (name, val) in obj {
            if let Some(h) = val.as_u64() {
                m.insert(name.clone(), h);
            }
        }
        m
    });
    // None=旧版无 publication_id 字段；Some=该目录归属此制作任务。
    let publication_id = v.get("publication_id").and_then(|f| f.as_u64());
    let batch_id = v
        .get("batch_id")
        .and_then(|f| f.as_str())
        .map(str::to_owned);
    let profile_version = v
        .get("profile_version")
        .and_then(|f| f.as_str())
        .map(str::to_owned);
    Some(PublicationIdentity {
        book_id,
        input_hash,
        files,
        sources,
        resources,
        publication_id,
        batch_id,
        profile_version,
    })
}

/// 统一恢复归属门禁（PublicationContext 收敛）：Done 与 Running/Cancelled 共用
/// 同一目录归属判定，不再各维护一套标准。依次核对：本工具输出标记 → 完整身份
/// 标记 → 书籍标识与输入内容版本相符 → 独立制作任务身份相符。任一不满足返回
/// None（不接管/不隔离/不改写，另配新目录）。
/// `session_pid` 为会话记录的制作任务身份。NG-106（二轮/P0）：会话**从未取得
/// 制作身份**（None——未完成过 EPUB 阶段的失败/中断进度）而目录已有归属
/// （Some）时必须拒绝——会话不拥有该目录，绝不接管。旧实现「双方都有 ID 才
/// 比较」，无 ID 会话恰好全部跳过，导致覆盖他任务成品。双方都无身份（旧标记/
/// 旧会话）仍走产物摘要兼容路径（NG-093 向后兼容）。
/// NG-155/156（五轮/P0）：归属门禁结论——区分「可信归属」与「旧版内容
/// 一致证据」。`Owned`＝制作身份明确一致，拥有目录的完整修改权；
/// `LegacyVerified`＝双方都无制作身份且 EPUB 摘要一致——内容一致只证明
/// 两个任务制作过相同成品（同书稿同配置完全可能），**不证明任务归属**：
/// 只允许 Done 完整验证后的只读复用，任何可写恢复（隔离/改写/重做）
/// 都另配新目录。
#[derive(Debug, Clone)]
pub enum ResumeGate {
    /// 制作身份明确一致：可写恢复（续跑/隔离/补格式/重做）。
    Owned(PublicationIdentity),
    /// 旧版兼容 + 内容一致：只读复用（Done 完整验证）；可写恢复拒绝。
    LegacyVerified(PublicationIdentity),
}

pub fn identity_gate(
    dir: &Path,
    book_id: &str,
    input_hash: u64,
    session_pid: Option<u64>,
    session_verified_epub: Option<u64>,
) -> Option<ResumeGate> {
    if !dir.join(OUTPUT_MARKER).is_file() {
        return None;
    }
    let id = publication_identity(dir)?;
    if id.book_id != book_id || id.input_hash != input_hash {
        return None;
    }
    // NG-141/142（四轮/P0 复现）：完整身份组合矩阵的穷尽匹配——连续几轮
    // 逐格补 if 均遗漏合法状态组合（本轮复现：会话有 ID 仅 TXT 摘要 + 旧版
    // 无 ID 目录仍被接管）。放行仅两种：
    // (同 ID, 同 ID)＝制作身份明确一致；(None, None)＝旧版兼容且会话持有
    // 与目录一致的已验证 EPUB 摘要。其余（含 (Some, None)/(None, Some)/
    // (异 ID)）一律拒绝。
    match (session_pid, id.publication_id) {
        (Some(a), Some(b)) if a == b => Some(ResumeGate::Owned(id)),
        (None, None) => match session_verified_epub {
            Some(h) if id.files.get("book.epub") == Some(&h) => {
                Some(ResumeGate::LegacyVerified(id))
            }
            _ => None,
        },
        _ => None,
    }
}

/// 文件内容 FNV-1a 摘要（产物内容绑定）。
pub fn content_hash(path: &Path) -> Option<u64> {
    let bytes = fs::read(path).ok()?;
    Some(fnv1a(&bytes))
}

/// 字节内容 FNV-1a 摘要（NG-095）：在**验证那一刻**对实际回读内容计算摘要并
/// 绑定，而非发布结束后重读磁盘——避免制作期间被替换的文件被事后认证为正确。
pub fn hash_bytes(bytes: &[u8]) -> u64 {
    fnv1a(bytes)
}

/// 与 [`collect_inputs`] 相同，但排除当前输出目录及其全部子目录。
///
/// 输入目录与输出目录相同、输入位于输出目录内，或目录通过符号链接指向输出目录时，
/// 都不会收集其中的 TXT。另外，直接传入输出目录内的文件也会被排除。
/// `out_dir` 应传本次 [`BatchJob::out_dir`]，而不是某本书的动态输出子目录。
pub fn collect_inputs_with_output(
    inputs: &[PathBuf],
    recursive: bool,
    out_dir: &Path,
) -> Result<Vec<PathBuf>> {
    collect_inputs_inner(inputs, recursive, Some(out_dir))
}

fn collect_inputs_inner(
    inputs: &[PathBuf],
    recursive: bool,
    out_dir: Option<&Path>,
) -> Result<Vec<PathBuf>> {
    let out_dir = out_dir.map(normalized_path);
    let mut files = Vec::new();
    let mut visited = std::collections::HashSet::new();
    for input in inputs {
        if out_dir
            .as_deref()
            .is_some_and(|out| normalized_path(input).starts_with(out))
            || is_marked_output(input)
        {
            continue;
        } else if input.is_dir() {
            collect_dir(
                input,
                recursive,
                &mut files,
                &mut visited,
                out_dir.as_deref(),
            )?;
        } else if input.is_file() {
            files.push(input.clone());
        } else {
            return Err(Error::Book(format!("输入不存在：{}", input.display())));
        }
    }
    files.retain(|p| {
        p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"))
            && out_dir
                .as_deref()
                .is_none_or(|out| !normalized_path(p).starts_with(out))
            && !is_marked_output(p)
    });
    files.sort_by(|a, b| {
        let an = a
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bn = b
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        natural_cmp(&an, &bn).then_with(|| a.cmp(b))
    });
    files.dedup();
    Ok(files)
}

fn collect_dir(
    dir: &Path,
    recursive: bool,
    out: &mut Vec<PathBuf>,
    visited: &mut std::collections::HashSet<PathBuf>,
    out_dir: Option<&Path>,
) -> Result<()> {
    // 以规范路径去重，防止符号链接环导致无限递归。
    let canon = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if out_dir.is_some_and(|out| canon.starts_with(out)) {
        return Ok(());
    }
    // 历史输出目录（带标记）整目录跳过，与本次输出目录是否相同无关（P1-06）。
    if dir.join(OUTPUT_MARKER).is_file() {
        return Ok(());
    }
    if !visited.insert(canon) {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            if recursive {
                collect_dir(&path, true, out, visited, out_dir)?;
            }
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// 已有路径用真实路径比较；尚不存在的输出目录则至少消除相对路径和 `.`/`..`，
/// 保证下一轮创建产物后能与前一次的绝对路径判断保持一致。
fn normalized_path(path: &Path) -> PathBuf {
    if let Ok(path) = fs::canonicalize(path) {
        return path;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

/// 选择不存在的输出子目录：`out_dir/<stem>` 已占用时依次尝试 `-2`、`-3`…
/// `publication::export` 自身还会再次拒绝已存在目录，竞争窗口内也不会覆盖。
/// 每本书只在首次尝试时分配一次；失败重试沿用同一目录续跑失败阶段。
fn fresh_output_dir(out_dir: &Path, stem: &str) -> PathBuf {
    let base = out_dir.join(stem);
    if !base.exists() {
        return base;
    }
    let mut n = 2usize;
    loop {
        let candidate = out_dir.join(format!("{stem}-{n}"));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// 批处理执行配置快照（P1-05）：续跑使用**启动时保存**的配置，
/// 而不是当前界面配置。字体字节不入存档，按 `font_path` 重新加载。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchConfig {
    pub plan: Plan,
    pub rules: RuleLibrary,
    pub pairs: Vec<(String, String)>,
    pub pinyin: Vec<(String, String)>,
    pub formats: Vec<KindleFormat>,
    pub export_epub: bool,
    pub retries: usize,
    /// 导出选项（embed_font 字节剥离，续跑时按 font_path 重载）。
    pub options: ExportOptions,
    #[serde(default)]
    pub converter: Option<PathBuf>,
    #[serde(default)]
    pub font_path: Option<PathBuf>,
}

/// 单本书的批处理阶段（P1-05 逐书持久化）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BookStage {
    #[default]
    Pending,
    Running,
    Done,
    Failed,
    Cancelled,
}

/// 单本书的跨会话进度：输出目录与发布阶段都持久化，
/// 中断后续跑沿用同一目录，只重跑未完成阶段。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BookProgress {
    pub file: String,
    pub dir: Option<PathBuf>,
    pub publish: crate::workflow::PublishSnapshot,
    pub stage: BookStage,
    pub chapters: usize,
    pub message: String,
    /// NG-020/044：开始处理时记录的输入文件指纹（字节数 + 修改时间 + 内容校验值）。
    /// 续跑时据此校验输入是否仍是上次那一版，避免旧 TXT 与新 EPUB 混用；
    /// 内容校验值确保同大小同时间的修改也能识别。
    pub input_size: u64,
    pub input_mtime: u64,
    #[serde(default)]
    pub input_hash: u64,
    /// NG-090：首次制作成功后记录的已验证 EPUB 内容摘要。Done 续跑据此绑定
    /// 内容——磁盘 EPUB 摘要不符（如被换成他书）即重做，而非仅 ZIP 可读。
    #[serde(default)]
    pub epub_hash: u64,
}

/// 输入文件指纹（字节数, 修改时间 epoch 秒）；不可读返回 None。
/// 输入文件指纹（字节数, 修改时间 epoch 秒, 内容 FNV-1a 校验值）。
/// NG-044：内容校验值为最终版本依据——同大小、同修改时间但内容变化也能识别；
/// 大小/时间作为辅助。不可读返回 None。
/// 内容 FNV-1a 校验值（NG-062：基于实际读取字节计算，作为版本最终依据）。
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// NG-077：Done 状态产物有效性——不仅存在，还须非空、EPUB 可作 ZIP 打开、
/// report.json 标记 ok，各 Kindle 格式非空。0 字节/损坏不得判成功。
fn artifacts_valid(d: &Path, formats: &[KindleFormat]) -> bool {
    let nonempty = |p: PathBuf| fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false);
    if !nonempty(d.join("book.txt")) || !nonempty(d.join("book.epub")) {
        return false;
    }
    let epub_zip_ok = fs::File::open(d.join("book.epub"))
        .ok()
        .and_then(|f| zip::ZipArchive::new(f).ok())
        .is_some();
    if !epub_zip_ok {
        return false;
    }
    let report_ok = fs::read_to_string(d.join("report.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("ok").and_then(|o| o.as_bool()))
        .unwrap_or(false);
    if !report_ok {
        return false;
    }
    formats
        .iter()
        .all(|f| nonempty(d.join(publication::filename(*f))))
}

/// NG-090/091/092：Done 续跑的内容绑定校验——在结构有效（[`artifacts_valid`]）
/// 之上，还须身份归属相符（book_id + 输入版本）、会话记录的 EPUB 摘要与身份
/// 标记一致、且每个预期产物的磁盘内容摘要与身份标记记录逐一相符。任一不符
/// （如 EPUB/Kindle 被换成他书、输入已改、标记缺失）即重做，绝不沿用。
fn done_artifacts_bound(
    d: &Path,
    formats: &[KindleFormat],
    book_id: &str,
    input_hash: u64,
    epub_hash: u64,
    session_publication_id: Option<u64>,
) -> bool {
    if !artifacts_valid(d, formats) {
        return false;
    }
    // NG-093/统一恢复门禁：Done 与 Running/Cancelled 共用 identity_gate（输出标记
    // + 完整身份 + 书籍/输入版本 + 制作任务身份），不再各维护一套归属标准。
    // NG-129：旧版兼容目录须会话持有匹配的已验证 EPUB 摘要（本函数另有的
    // epub_hash 检查与门禁同一证据）。
    // NG-155/156（五轮）：Done 是**只读复用**——Owned 与 LegacyVerified 都允许
    // （LegacyVerified 的内容一致证据足以支撑只读复用，且本函数有完整的
    // 逐产物磁盘摘要复核）；可写恢复见 reconcile_progress（拒绝 LegacyVerified）。
    let id = match identity_gate(
        d,
        book_id,
        input_hash,
        session_publication_id,
        Some(epub_hash),
    ) {
        Some(crate::batch::ResumeGate::Owned(id)) => id,
        Some(crate::batch::ResumeGate::LegacyVerified(id)) => id,
        None => return false,
    };
    // 会话记录与身份标记双重绑定 EPUB 摘要（标记连同产物被整体替换也能识别）。
    if epub_hash == 0 || id.files.get("book.epub").copied() != Some(epub_hash) {
        return false;
    }
    let mut expected: Vec<&str> = vec!["book.txt", "book.epub"];
    for f in formats {
        expected.push(publication::filename(*f));
    }
    for name in expected {
        let recorded = id.files.get(name).copied();
        let actual = content_hash(&d.join(name));
        if recorded.is_none() || recorded != actual {
            return false;
        }
    }
    // R14/P1-03：Done 同步检查 Kindle 来源 EPUB（与 Failed/Running/Cancelled 同标准），
    // 来源与当前 EPUB 不一致不得跳过。
    for f in formats {
        let name = publication::filename(*f);
        if let Some(&src) = id.sources.get(name) {
            if src != epub_hash {
                return false;
            }
        }
    }
    true
}

/// R13/NG-074：Done 续跑核对资源内容版本——按当前输入与导出配置重算插图/字体/封面
/// 摘要，与身份记录的资源清单比较；变化则须重做。旧标记无资源清单时视为不变。
fn done_resources_unchanged(d: &Path, input: &Path, options: &ExportOptions) -> bool {
    let Some(id) = publication_identity(d) else {
        return true;
    };
    // None=旧版无资源清单（未知）跳过；Some（含空）须实际比较。
    let Some(recorded) = &id.resources else {
        return true;
    };
    let Ok(bytes) = fs::read(input) else {
        return false;
    };
    let Ok((decoded, _meta)) = text::decode_strict_with_meta(&bytes) else {
        return false;
    };
    let normalized = text::normalize_to_lf(&decoded);
    // 书名须非空（核心分章拒绝空书名）；资源检测只关心正文插图引用，用输入文件名
    // 作占位书名即可，不能因空书名构造失败而误判资源变化导致带资源书籍永远重做。
    let title = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "资源校验".to_owned());
    let Ok(book) = OwnedBook::from_text(&normalized, &title, None, None) else {
        return false;
    };
    let mut opts = options.clone();
    opts.image_base = input.parent().map(Path::to_path_buf);
    crate::epub::resource_manifest(&book, &opts) == *recorded
}

pub fn input_fingerprint(path: &Path) -> Option<(u64, u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let bytes = fs::read(path).ok()?;
    Some((meta.len(), mtime, fnv1a(&bytes)))
}

/// 批处理会话快照（报告 §10 任务列表持久化与续跑）：输入/输出/递归/结果，
/// 以及执行配置与逐书阶段进度（P1-05）。旧版会话缺省新字段，仍可加载。
/// 关闭程序后仍可查看上次结果，并按保存的配置对失败/中断文件续跑。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchSession {
    pub inputs: Vec<PathBuf>,
    pub out_dir: PathBuf,
    pub recursive: bool,
    pub reports: Vec<BatchReport>,
    /// 启动时的执行配置（旧会话为 None，续跑回退当前配置并提示）。
    #[serde(default)]
    pub config: Option<BatchConfig>,
    /// 逐书进度（含进行中状态），每本书结束后更新。
    #[serde(default)]
    pub books: Vec<BookProgress>,
    /// 整批是否已正常结束（false=中断/取消，可续跑）。
    #[serde(default)]
    pub finished: bool,
}

/// 批处理会话存档路径（config_dir/batch-session.json）。
pub fn session_path() -> Option<PathBuf> {
    crate::project::config_dir().map(|d| d.join("batch-session.json"))
}

/// 保存批处理会话（原子写，写入指定的会话文件路径）。
pub fn save_session_in(path: &Path, session: &BatchSession) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_vec_pretty(session).map_err(|e| Error::Book(e.to_string()))?;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    let mut tmp = match dir {
        Some(d) => tempfile::NamedTempFile::new_in(d)?,
        None => tempfile::NamedTempFile::new()?,
    };
    use std::io::Write;
    tmp.write_all(&json)?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// 读取指定的批处理会话存档（不存在或损坏返回 None）。
pub fn load_session_in(path: &Path) -> Option<BatchSession> {
    let s = fs::read_to_string(path).ok()?;
    serde_json::from_str(&s).ok()
}

/// 保存批处理会话（原子写）。
pub fn save_session(session: &BatchSession) -> Result<()> {
    let Some(path) = session_path() else {
        return Err(Error::Book("无法确定配置目录".into()));
    };
    save_session_in(&path, session)
}

/// 读取上次批处理会话（不存在返回 None）。
pub fn load_session() -> Option<BatchSession> {
    let path = session_path()?;
    load_session_in(&path)
}

/// 续跑目录预检结论（NG-106）：会话记录的输出目录在续跑前的归属审计结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeDirVerdict {
    /// 归属校验通过，续跑沿用该目录。
    Owned,
    /// 归属校验未通过：目录属其他任务/书籍/版本，或输入已变化，不得接管。
    Rejected,
    /// 无既有目录（或尚未开始制作），续跑将分配新目录。
    Fresh,
}

/// 单本书的续跑目录预检结果：reason 为人话原因，供续跑确认面板展示。
#[derive(Debug, Clone)]
pub struct ResumeDirAudit {
    pub file: String,
    pub dir: Option<PathBuf>,
    pub verdict: ResumeDirVerdict,
    pub reason: String,
}

/// 续跑目录归属预检（NG-106）：在确认面板阶段逐书核对会话记录的输出目录——
/// 输入指纹（大小/修改时间/内容摘要）→ [`identity_gate`] 归属（输出标记 +
/// 完整身份标记 + 书籍/输入版本 + 制作任务身份）→ 会话级批次身份比对。
/// 批次比对只出现在本预检层（`identity_gate` 本体保持「批次仅溯源、不参与
/// 门禁」的语义）。运行中的 `reconcile_progress` 门禁仍是最终强制；本预检
/// 负责提前报告并拒收，消除「静默换目录」。
pub fn audit_resume_dirs(session: &BatchSession) -> Vec<ResumeDirAudit> {
    session
        .books
        .iter()
        .map(|bp| {
            let (verdict, reason) = match &bp.dir {
                None => (ResumeDirVerdict::Fresh, "尚无输出目录".to_owned()),
                Some(dir) => audit_one_dir(Path::new(&bp.file), dir, bp),
            };
            ResumeDirAudit {
                file: bp.file.clone(),
                dir: bp.dir.clone(),
                verdict,
                reason,
            }
        })
        .collect()
}

/// 单书预检：返回（结论, 原因）。判定顺序与运行时门禁一致，输入指纹从严。
fn audit_one_dir(input: &Path, dir: &Path, bp: &BookProgress) -> (ResumeDirVerdict, String) {
    // 输入指纹：原始小说仍可读且未变化（与续跑消费时的重置判定同一标准）。
    if bp.stage != BookStage::Pending
        && (bp.input_size > 0 || bp.input_mtime > 0 || bp.input_hash != 0)
    {
        match input_fingerprint(input) {
            None => {
                return (ResumeDirVerdict::Rejected, "原始小说无法读取".to_owned());
            }
            Some((size, mtime, hash)) => {
                let changed = size != bp.input_size
                    || mtime != bp.input_mtime
                    || (bp.input_hash != 0 && hash != bp.input_hash);
                if changed {
                    return (
                        ResumeDirVerdict::Rejected,
                        "原始小说在上次处理后已修改".to_owned(),
                    );
                }
            }
        }
    }
    // 当前内容摘要：与运行时 state.input_hash 同口径（实际读取字节计算），
    // 旧会话缺省 input_hash=0 时也能与身份标记比对。
    let Some(bytes) = fs::read(input).ok() else {
        return (ResumeDirVerdict::Rejected, "原始小说无法读取".to_owned());
    };
    let current_hash = fnv1a(&bytes);
    let book_id = input.display().to_string();
    match identity_gate(
        dir,
        &book_id,
        current_hash,
        bp.publish.publication_id,
        bp.publish.verified_hashes.get("book.epub").copied(),
    ) {
        // NG-155/156（五轮）：预检与运行时可写门禁同一权限口径——
        // LegacyVerified（旧版内容一致）不判 Owned，只读复用仅在 Done 路径。
        Some(crate::batch::ResumeGate::Owned(id)) => {
            // 会话级批次身份（仅预检层比对，比运行时门禁更严：他批次的目录
            // 不接管，避免同书稿不同批次的成品被续跑改写）。
            if let (Some(session_batch), Some(dir_batch)) = (&bp.publish.batch_id, &id.batch_id) {
                if session_batch != dir_batch {
                    return (
                        ResumeDirVerdict::Rejected,
                        format!("目录属其他批次（{dir_batch}）"),
                    );
                }
            }
            (ResumeDirVerdict::Owned, String::new())
        }
        Some(crate::batch::ResumeGate::LegacyVerified(_)) => (
            ResumeDirVerdict::Rejected,
            "旧版目录仅有内容一致性证据（两个独立任务可能生成相同成品），只允许只读复用；续跑将改用新目录".to_owned(),
        ),
        None => (
            ResumeDirVerdict::Rejected,
            resume_reject_reason(dir, &book_id, current_hash, bp.publish.publication_id),
        ),
    }
}

/// NG-106：目录拒绝接管的具体原因（与 [`identity_gate`] 同一判定顺序），
/// 供续跑预检与运行时拒绝分支共用，消除「静默换目录」。
fn resume_reject_reason(
    dir: &Path,
    book_id: &str,
    input_hash: u64,
    session_pid: Option<u64>,
) -> String {
    if !dir.join(OUTPUT_MARKER).is_file() {
        return "目录缺少输出标记，来源不明".to_owned();
    }
    let Some(id) = publication_identity(dir) else {
        return "目录缺少成书身份标记，归属无法确认".to_owned();
    };
    if id.book_id != book_id {
        return format!("目录属其他书籍（{}）", id.book_id);
    }
    if id.input_hash != input_hash {
        return "输入内容版本不符（目录属其他版本书稿）".to_owned();
    }
    if let (Some(session_pid), Some(dir_pid)) = (session_pid, id.publication_id) {
        if session_pid != dir_pid {
            return "制作任务身份不符（目录属其他制作任务）".to_owned();
        }
    }
    "归属校验未通过".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rulelib::RuleEntry;
    use std::io::Read;

    /// 自造临时输入：文件名带书名号与作者标签，正文含待删字面词与待替换词。
    fn write_input(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, "第1章 开始\n你好广告世界\n第2章 结束\n再见\n").unwrap();
        path
    }

    fn proofread_rules() -> RuleLibrary {
        let mut rules = RuleLibrary {
            literals_enabled: true,
            ..RuleLibrary::default()
        };
        rules.literals.push("广告".into());
        rules.rules.push(RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "问候".into(),
            pattern: "你好".into(),
            replacement: Some("您好".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        rules
    }

    fn read_epub_entry(epub: &Path, entry: &str) -> String {
        let file = fs::File::open(epub).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        let mut s = String::new();
        zip.by_name(entry).unwrap().read_to_string(&mut s).unwrap();
        s
    }

    #[test]
    fn epub_only_batch_applies_rules_and_keeps_inputs() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let input = write_input(&in_dir, "《测试书》作者：张三.txt");
        let before = fs::read(&input).unwrap();
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![input.clone()],
            rules: proofread_rules(),
            out_dir: out_dir.clone(),
            formats: vec![], // 不依赖 Calibre
            export_epub: true,
        };
        let mut seen = Vec::new();
        let reports = run(&job, None, |i, total, file| {
            assert_eq!(total, 1);
            seen.push((i, file.to_owned()));
        });
        assert_eq!(seen, vec![(0, input.display().to_string())]);
        assert_eq!(reports.len(), 1);
        let r = &reports[0];
        assert!(r.ok, "{}", r.message);
        assert_eq!(r.chapters, 2);
        let epub = out_dir.join("《测试书》作者：张三").join("book.epub");
        assert!(epub.exists(), "{}", r.message);
        // 校对确实生效：字面词被删、替换词生效；元数据来自文件名。
        let chapter = read_epub_entry(&epub, "OEBPS/chapter0.html");
        assert!(chapter.contains("您好世界"), "{chapter}");
        assert!(!chapter.contains("广告"), "{chapter}");
        let opf = read_epub_entry(&epub, "OEBPS/content.opf");
        assert!(opf.contains("<dc:title>测试书</dc:title>"), "{opf}");
        assert!(opf.contains("<dc:creator>张三</dc:creator>"), "{opf}");
        // 输入只读。
        assert_eq!(fs::read(&input).unwrap(), before);
        // 重跑同一批：输出进新子目录，不覆盖旧结果。
        let again = run(&job, None, |_, _, _| {});
        assert!(again[0].ok, "{}", again[0].message);
        assert!(out_dir
            .join("《测试书》作者：张三-2")
            .join("book.epub")
            .exists());
        assert!(epub.exists());
    }

    #[test]
    fn per_file_errors_do_not_abort_batch() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("不存在.txt");
        let bad = tmp.path().join("坏编码.txt");
        fs::write(&bad, [0xFF, 0xFE, 0x41]).unwrap(); // UTF-16LE 半个码元
        let good = write_input(tmp.path(), "正常.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![missing.clone(), bad.clone(), good.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let mut count = 0;
        let reports = run(&job, None, |_, total, _| {
            assert_eq!(total, 3);
            count += 1;
        });
        assert_eq!(count, 3);
        assert_eq!(reports.len(), 3);
        assert!(!reports[0].ok);
        assert!(!reports[1].ok);
        assert!(
            reports[1].message.contains("编码"),
            "{}",
            reports[1].message
        );
        assert!(reports[2].ok, "{}", reports[2].message);
        assert_eq!(reports[2].chapters, 2);
        assert!(out_dir.join("正常").join("book.epub").exists());
        assert!(!out_dir.join("不存在").exists());
        assert!(!out_dir.join("坏编码").exists());
    }

    #[test]
    fn no_export_when_epub_disabled_and_formats_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let input = write_input(tmp.path(), "只校对.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![input],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: false,
        };
        let reports = run(&job, None, |_, _, _| {});
        assert!(reports[0].ok, "{}", reports[0].message);
        assert_eq!(reports[0].chapters, 2);
        assert!(!out_dir.exists());
    }

    #[test]
    fn rule_compile_failure_fails_every_file() {
        let tmp = tempfile::tempdir().unwrap();
        let a = write_input(tmp.path(), "甲.txt");
        let b = write_input(tmp.path(), "乙.txt");
        let mut rules = RuleLibrary::default();
        rules.rules.push(RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "坏规则".into(),
            pattern: "[".into(),
            replacement: Some("x".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a, b],
            rules,
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports = run(&job, None, |_, _, _| {});
        assert_eq!(reports.len(), 2);
        for r in &reports {
            assert!(!r.ok);
            assert!(r.message.contains("规则编译失败"), "{}", r.message);
            assert_eq!(r.chapters, 0);
        }
        assert!(!out_dir.exists());
    }

    #[test]
    fn crlf_input_normalized_and_empty_batch() {
        let tmp = tempfile::tempdir().unwrap();
        let input = tmp.path().join("换行.txt");
        fs::write(&input, "第1章 起\r\n甲\r\n第2章 承\r\n乙\r\n").unwrap();
        let job = BatchJob {
            inputs: vec![input],
            rules: RuleLibrary::default(),
            out_dir: tmp.path().join("out"),
            formats: vec![],
            export_epub: true,
        };
        let reports = run(&job, None, |_, _, _| {});
        assert!(reports[0].ok, "{}", reports[0].message);
        assert_eq!(reports[0].chapters, 2);
        let empty = BatchJob {
            inputs: vec![],
            ..job.clone()
        };
        assert!(run(&empty, None, |_, _, _| {}).is_empty());
    }

    #[test]
    fn natural_sort_orders_numbers_numerically() {
        assert_eq!(natural_cmp("第2章", "第10章"), Ordering::Less);
        assert_eq!(natural_cmp("第10章", "第2章"), Ordering::Greater);
        assert_eq!(natural_cmp("第2章", "第2章"), Ordering::Equal);
        assert_eq!(natural_cmp("第02章", "第2章"), Ordering::Greater); // 前导零多者后
        assert_eq!(natural_cmp("a", "b"), Ordering::Less);
        let mut names = vec!["第10章.txt", "第2章.txt", "第1章.txt"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, vec!["第1章.txt", "第2章.txt", "第10章.txt"]);
    }

    #[test]
    fn collect_inputs_expands_dirs_recursively_and_sorts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        let sub = root.join("子目录");
        fs::create_dir_all(&sub).unwrap();
        fs::write(root.join("第10章.txt"), "x").unwrap();
        fs::write(root.join("第2章.txt"), "x").unwrap();
        fs::write(sub.join("第1章.txt"), "x").unwrap();
        fs::write(root.join("忽略.epub"), "x").unwrap();
        // 非递归：仅顶层 TXT
        let flat = collect_inputs(std::slice::from_ref(&root), false).unwrap();
        assert_eq!(flat.len(), 2);
        assert_eq!(flat[0].file_name().unwrap(), "第2章.txt");
        assert_eq!(flat[1].file_name().unwrap(), "第10章.txt");
        // 递归：含子目录，自然排序
        let deep = collect_inputs(std::slice::from_ref(&root), true).unwrap();
        assert_eq!(deep.len(), 3);
        assert_eq!(deep[0].file_name().unwrap(), "第1章.txt");
        assert_eq!(deep[2].file_name().unwrap(), "第10章.txt");
        // 不存在报错
        assert!(collect_inputs(&[tmp.path().join("无")], false).is_err());
    }

    #[test]
    fn collect_inputs_with_output_excludes_same_nested_and_direct_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        let source = root.join("原稿");
        let out = root.join("输出");
        let nested = out.join("书名").join("更深层");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&nested).unwrap();
        let original = write_input(&source, "原稿.txt");
        let previous = nested.join("previous.txt");
        write_input(&out.join("书名"), "book.txt");
        fs::write(&previous, "第1章\n旧产物\n").unwrap();
        let mut similar_prefix = out.as_os_str().to_owned();
        similar_prefix.push("-旧版");
        let similar_prefix = PathBuf::from(similar_prefix);
        fs::create_dir_all(&similar_prefix).unwrap();
        let sibling = write_input(&similar_prefix, "另一本.txt");

        let files = collect_inputs_with_output(std::slice::from_ref(&root), true, &out).unwrap();
        assert_eq!(files, vec![original, sibling]);
        assert!(
            collect_inputs_with_output(std::slice::from_ref(&out), true, &out)
                .unwrap()
                .is_empty()
        );
        assert!(
            collect_inputs_with_output(std::slice::from_ref(&nested), true, &out)
                .unwrap()
                .is_empty()
        );
        assert!(collect_inputs_with_output(&[previous], true, &out)
            .unwrap()
            .is_empty());

        // 相同真实路径即使写法不同，也不能绕过输出目录排除。
        let equivalent = root.join("原稿").join("..").join("输出");
        assert!(collect_inputs_with_output(&[equivalent], true, &out)
            .unwrap()
            .is_empty());
    }

    /// P1-06 回归：换了输出目录后，带标记的历史输出仍被递归扫描排除。
    #[test]
    fn marked_history_output_is_excluded_with_different_out_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        let source = root.join("原稿");
        fs::create_dir_all(&source).unwrap();
        let original = write_input(&source, "原稿.txt");
        let old_out = root.join("旧输出");
        fs::create_dir_all(old_out.join("书名")).unwrap();
        write_input(&old_out.join("书名"), "book.txt");
        mark_output_dir(&old_out).unwrap();
        // 本次输出目录与历史输出不同：历史产物仍不得成为输入。
        let new_out = root.join("新输出");
        let files =
            collect_inputs_with_output(std::slice::from_ref(&root), true, &new_out).unwrap();
        assert_eq!(files, vec![original]);
        // 直接传入历史输出目录/其中文件同样排除。
        assert!(collect_inputs(std::slice::from_ref(&old_out), true)
            .unwrap()
            .is_empty());
        assert!(
            collect_inputs(&[old_out.join("书名").join("book.txt")], false)
                .unwrap()
                .is_empty()
        );
    }

    /// P1-05 回归：续跑跳过已完成的书，失败的书修复后重跑；逐书进度实时持久化。
    #[test]
    fn resume_skips_done_books_and_persists_per_book_progress() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = write_input(&in_dir, "a.txt");
        let b = in_dir.join("b.txt");
        // b 初始为非法编码（UTF-16LE BOM 后奇数字节，确定性解码错误，不重试）。
        fs::write(&b, [0xFF, 0xFE, 0x41]).unwrap();
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone(), b.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let saved: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = saved.clone();
        let hooks = BatchHooks {
            resume: vec![],
            persist: Some(std::sync::Arc::new(move |books: &[BookProgress]| {
                *sink.lock().unwrap() = books.to_vec();
            })),
        };
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        assert!(reports[0].ok);
        assert!(!reports[1].ok);
        let books = saved.lock().unwrap().clone();
        assert_eq!(books[0].stage, BookStage::Done);
        assert_eq!(books[1].stage, BookStage::Failed);
        assert!(books[0].dir.is_some());
        // 修复 b 后续跑：a 已完成不再处理（不产生 -2 目录），b 成功。
        fs::write(&b, "第1章\n修复后的正文\n").unwrap();
        let hooks = BatchHooks {
            resume: books,
            persist: None,
        };
        let mut seen = Vec::new();
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |i, _, file| seen.push((i, file.to_owned())),
        );
        assert_eq!(seen, vec![(1, b.display().to_string())]);
        assert!(reports[0].ok && reports[1].ok, "{reports:?}");
        assert!(!out_dir.join("a-2").exists());
        assert!(out_dir.join("b").join("book.epub").exists());
    }

    /// R14 P1-01：带插图书籍 Done 续跑无修改须跳过（修复空书名资源检查回归）。
    #[test]
    fn resume_skips_done_book_with_illustration() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = in_dir.join("a.txt");
        fs::write(&a, "第1章\n![图](p.png)\n").unwrap();
        fs::write(in_dir.join("p.png"), b"image-bytes").unwrap();
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let saved: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = saved.clone();
        let hooks = BatchHooks {
            resume: vec![],
            persist: Some(std::sync::Arc::new(move |b: &[BookProgress]| {
                *sink.lock().unwrap() = b.to_vec();
            })),
        };
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        assert!(reports[0].ok);
        let books = saved.lock().unwrap().clone();
        assert_eq!(books[0].stage, BookStage::Done);
        // 无任何修改续跑：须跳过，不重做、不产生 -2 目录。
        let hooks = BatchHooks {
            resume: books,
            persist: None,
        };
        let mut seen = Vec::new();
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |i, _, f| seen.push((i, f.to_owned())),
        );
        assert!(reports[0].ok);
        assert!(
            seen.is_empty(),
            "带资源 Done 无修改须跳过，不得重做：{seen:?}"
        );
        assert!(!out_dir.join("a-2").exists(), "不得产生重复目录");
    }

    /// R14/P1-03：Done 快速路径同步检查 Kindle 来源 EPUB，来源不一致须拒绝。
    #[test]
    fn done_rejects_kindle_source_mismatch() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let book = OwnedBook::from_text("第1章\n正文。\n", "书", None, None).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        outcome
            .publish(&dir, &[], None, &ExportOptions::default())
            .unwrap();
        let epub_hash = content_hash(&dir.join("book.epub")).unwrap();
        let input_hash = 123u64;
        fs::write(dir.join("book.azw3"), b"fake-azw3").unwrap();
        let mut files = std::collections::BTreeMap::new();
        files.insert(
            "book.txt".to_owned(),
            content_hash(&dir.join("book.txt")).unwrap(),
        );
        files.insert("book.epub".to_owned(), epub_hash);
        files.insert(
            "book.azw3".to_owned(),
            content_hash(&dir.join("book.azw3")).unwrap(),
        );
        let mut sources = std::collections::BTreeMap::new();
        sources.insert("book.azw3".to_owned(), epub_hash + 1); // 来源不一致
        write_publication_identity_full(
            &dir,
            "书",
            input_hash,
            &files,
            &sources,
            &std::collections::BTreeMap::new(),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(
            !done_artifacts_bound(
                &dir,
                &[KindleFormat::Kf8],
                "书",
                input_hash,
                epub_hash,
                None
            ),
            "Kindle 来源与当前 EPUB 不一致 Done 须拒绝"
        );
        // 来源一致则通过。
        sources.insert("book.azw3".to_owned(), epub_hash);
        write_publication_identity_full(
            &dir,
            "书",
            input_hash,
            &files,
            &sources,
            &std::collections::BTreeMap::new(),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(done_artifacts_bound(
            &dir,
            &[KindleFormat::Kf8],
            "书",
            input_hash,
            epub_hash,
            None
        ));
    }

    /// R14/NG-091：Done 快速路径同步检查独立制作任务身份——会话任务身份与目录
    /// 不符须拒绝（同书稿不同制作任务不得相互沿用）；相符或旧会话 None 则通过。
    #[test]
    fn done_rejects_other_publication_task() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let book = OwnedBook::from_text("第1章\n正文。\n", "书", None, None).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        outcome
            .publish(&dir, &[], None, &ExportOptions::default())
            .unwrap();
        let epub_hash = content_hash(&dir.join("book.epub")).unwrap();
        let input_hash = 123u64;
        let mut files = std::collections::BTreeMap::new();
        files.insert(
            "book.txt".to_owned(),
            content_hash(&dir.join("book.txt")).unwrap(),
        );
        files.insert("book.epub".to_owned(), epub_hash);
        write_publication_identity_full(
            &dir,
            "书",
            input_hash,
            &files,
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            Some(42),
            None,
            None,
        )
        .unwrap();
        assert!(
            done_artifacts_bound(&dir, &[], "书", input_hash, epub_hash, Some(42)),
            "同一制作任务 Done 须沿用"
        );
        assert!(
            !done_artifacts_bound(&dir, &[], "书", input_hash, epub_hash, Some(43)),
            "不同制作任务 Done 须拒绝"
        );
        // NG-106（二轮）：无制作身份的旧会话面对已有归属目录同样拒绝——
        // 该目录由（更新版本的）其他运行制作，绝不接管（旧语义退回摘要校验
        // 正是 P0 覆盖路径）；双方都无身份的兼容路径由旧标记场景覆盖。
        assert!(
            !done_artifacts_bound(&dir, &[], "书", input_hash, epub_hash, None),
            "无任务身份的会话不得沿用他人制作目录"
        );
    }

    /// NG-020：输入文件在上次处理后被修改，续跑必须整体重新处理该书，
    /// 不得沿用旧的已完成阶段（避免旧 TXT 与新 EPUB 混用）。
    #[test]
    fn resume_reprocesses_book_whose_input_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = write_input(&in_dir, "a.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let saved: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = saved.clone();
        let hooks = BatchHooks {
            resume: vec![],
            persist: Some(std::sync::Arc::new(move |b: &[BookProgress]| {
                *sink.lock().unwrap() = b.to_vec();
            })),
        };
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        assert!(reports[0].ok);
        let books = saved.lock().unwrap().clone();
        assert_eq!(books[0].stage, BookStage::Done);
        assert!(books[0].input_size > 0);
        // 修改输入（改变长度确保指纹不同）。
        fs::write(&a, "第1章 开始\n全新修订的正文内容更长\n第2章 结束\n再见\n").unwrap();
        let hooks = BatchHooks {
            resume: books,
            persist: None,
        };
        let mut seen = Vec::new();
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |i, _, f| seen.push((i, f.to_owned())),
        );
        assert_eq!(
            seen,
            vec![(0, a.display().to_string())],
            "输入已修改须重新处理而非跳过"
        );
        assert!(reports[0].ok);
        // 新产物反映新正文（扫描输出目录下的 book.txt）。
        let mut found_new = false;
        for entry in fs::read_dir(&out_dir).unwrap() {
            let txt = entry.unwrap().path().join("book.txt");
            if let Ok(s) = fs::read_to_string(&txt) {
                if s.contains("全新修订") {
                    found_new = true;
                }
            }
        }
        assert!(found_new, "重新处理须产出新正文");
    }

    /// NG-044：同大小、同修改时间但内容变化，续跑仍须识别并重新处理。
    #[test]
    fn resume_detects_same_size_same_mtime_content_change() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = in_dir.join("a.txt");
        fs::write(&a, "第1章\n旧版正文。\n").unwrap();
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let saved: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = saved.clone();
        let hooks = BatchHooks {
            resume: vec![],
            persist: Some(std::sync::Arc::new(move |b: &[BookProgress]| {
                *sink.lock().unwrap() = b.to_vec();
            })),
        };
        run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        let books = saved.lock().unwrap().clone();
        assert_eq!(books[0].stage, BookStage::Done);
        let orig_mtime = fs::metadata(&a).unwrap().modified().unwrap();
        // 等长不同内容，并把修改时间还原为原值（模拟时间戳未变）。
        fs::write(&a, "第1章\n新版正文。\n").unwrap();
        fs::File::options()
            .write(true)
            .open(&a)
            .unwrap()
            .set_modified(orig_mtime)
            .unwrap();
        let hooks = BatchHooks {
            resume: books,
            persist: None,
        };
        let mut seen = Vec::new();
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |i, _, f| seen.push((i, f.to_owned())),
        );
        assert_eq!(seen, vec![(0, a.display().to_string())], "内容变化须重处理");
        assert!(reports[0].ok);
        // 重处理分配新目录，扫描输出找到含新正文的产物。
        let mut found = false;
        for entry in fs::read_dir(&out_dir).unwrap() {
            let txt = entry.unwrap().path().join("book.txt");
            if let Ok(s) = fs::read_to_string(&txt) {
                if s.contains("新版正文") {
                    found = true;
                }
            }
        }
        assert!(found, "重处理须产出新正文");
    }

    /// NG-045：仅删除部分产物（EPUB），续跑须重新处理而非报告成功。
    #[test]
    fn resume_reprocesses_when_only_epub_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = write_input(&in_dir, "a.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let saved: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = saved.clone();
        let hooks = BatchHooks {
            resume: vec![],
            persist: Some(std::sync::Arc::new(move |b: &[BookProgress]| {
                *sink.lock().unwrap() = b.to_vec();
            })),
        };
        run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        let books = saved.lock().unwrap().clone();
        let dir = books[0].dir.clone().unwrap();
        fs::remove_file(dir.join("book.epub")).unwrap(); // 只删 EPUB
        let hooks = BatchHooks {
            resume: books,
            persist: None,
        };
        let mut seen = Vec::new();
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |i, _, f| seen.push((i, f.to_owned())),
        );
        assert_eq!(
            seen,
            vec![(0, a.display().to_string())],
            "EPUB 缺失须重处理"
        );
        assert!(reports[0].ok);
        // 重处理分配新目录并重新生成 EPUB。
        let regenerated = fs::read_dir(&out_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .any(|d| d.join("book.epub").is_file());
        assert!(regenerated, "须重新生成 EPUB");
    }

    /// NG-063：Failed 状态续跑也校验部分产物——TXT 被删则重做，不报成功。
    #[test]
    fn resume_failed_state_verifies_partial_artifacts() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = in_dir.join("a.txt");
        fs::write(&a, "第1章\n正文\n![图](pic.png)\n").unwrap();
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let saved: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = saved.clone();
        let hooks = BatchHooks {
            resume: vec![],
            persist: Some(std::sync::Arc::new(move |b: &[BookProgress]| {
                *sink.lock().unwrap() = b.to_vec();
            })),
        };
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        assert!(!reports[0].ok, "图片缺失首跑应失败");
        let books = saved.lock().unwrap().clone();
        assert_eq!(books[0].stage, BookStage::Failed);
        let dir = books[0].dir.clone().unwrap();
        assert!(dir.join("book.txt").is_file());
        assert!(!dir.join("book.epub").is_file());
        // 删除已写出的 TXT，补齐图片。
        fs::remove_file(dir.join("book.txt")).unwrap();
        let png: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x64, 0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92,
            0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        fs::write(in_dir.join("pic.png"), png).unwrap();
        let hooks = BatchHooks {
            resume: books,
            persist: None,
        };
        let mut seen = Vec::new();
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |i, _, f| seen.push((i, f.to_owned())),
        );
        assert_eq!(
            seen,
            vec![(0, a.display().to_string())],
            "Failed 状态须重处理"
        );
        assert!(reports[0].ok);
        let complete = fs::read_dir(&out_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .any(|d| d.join("book.txt").is_file() && d.join("book.epub").is_file());
        assert!(complete, "须重新生成完整 TXT+EPUB");
    }

    /// NG-060：批处理复用统一制作前检查——风险项（空章/重号/缺作者）计入报告，
    /// 与 CLI/桌面同一 service::preflight 口径；插图缺失按阶段失败不预先阻断。
    #[test]
    fn batch_report_includes_unified_preflight_warnings() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = in_dir.join("a.txt");
        // 含空章 + 重号，文件名无作者署名。
        fs::write(&a, "第1章 甲\n正文。\n第1章 乙\n \n").unwrap();
        let job = BatchJob {
            inputs: vec![a],
            rules: RuleLibrary::default(),
            out_dir: tmp.path().join("out"),
            formats: vec![],
            export_epub: true,
        };
        let reports = run(&job, None, |_, _, _| {});
        assert!(reports[0].ok, "{}", reports[0].message);
        assert!(
            reports[0].message.contains("制作前检查注意"),
            "报告须含统一制作前检查提示：{}",
            reports[0].message
        );
        assert!(
            reports[0].message.contains("空章"),
            "{}",
            reports[0].message
        );
        assert!(
            reports[0].message.contains("重号"),
            "{}",
            reports[0].message
        );
        assert!(
            reports[0].message.contains("作者"),
            "{}",
            reports[0].message
        );
    }

    /// PublicationContext：批处理把批次身份与方案版本写入每本身份标记（同批共享
    /// 批次身份，每本独立制作任务身份），供清单溯源。
    #[test]
    fn batch_writes_publication_context_batch_and_profile() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = write_input(&in_dir, "a.txt");
        let b = write_input(&in_dir, "b.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a, b],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports = run(&job, None, |_, _, _| {});
        assert!(reports.iter().all(|r| r.ok), "{reports:?}");
        let ids: Vec<_> = fs::read_dir(&out_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|d| d.join("book.epub").is_file())
            .map(|d| publication_identity(&d).expect("须有身份标记"))
            .collect();
        assert_eq!(ids.len(), 2);
        let batch_id = ids[0].batch_id.as_deref().expect("须记录批次身份");
        assert!(
            ids.iter()
                .all(|id| id.batch_id.as_deref() == Some(batch_id)),
            "同批制作共享批次身份"
        );
        assert!(
            ids.iter().all(|id| id.profile_version.is_some()),
            "须记录方案版本"
        );
        assert!(ids.iter().all(|id| id.publication_id.is_some()));
        assert_ne!(
            ids[0].publication_id, ids[1].publication_id,
            "每本独立制作任务身份"
        );
    }

    /// 统一恢复归属门禁：identity_gate 集中输出标记/完整身份/书籍/输入版本/制作
    /// 任务身份判定，Done 与 Running/Cancelled 共用同一标准。
    #[test]
    fn identity_gate_unifies_attribution_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        fs::create_dir_all(&dir).unwrap();
        mark_output_dir(&dir).unwrap();
        let mut files = std::collections::BTreeMap::new();
        files.insert("book.epub".to_owned(), 111u64);
        write_publication_identity_full(
            &dir,
            "书",
            222,
            &files,
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            Some(42),
            Some("batch-x"),
            Some("prof-y"),
        )
        .unwrap();
        let id = match identity_gate(&dir, "书", 222, Some(42), None) {
            Some(crate::batch::ResumeGate::Owned(id)) => id,
            _ => panic!("归属相符须通过且为 Owned"),
        };
        assert_eq!(id.batch_id.as_deref(), Some("batch-x"));
        assert_eq!(id.profile_version.as_deref(), Some("prof-y"));
        assert!(identity_gate(&dir, "他书", 222, Some(42), None).is_none());
        assert!(identity_gate(&dir, "书", 999, Some(42), None).is_none());
        assert!(identity_gate(&dir, "书", 222, Some(43), None).is_none());
        // NG-106（二轮）：无制作身份的会话面对**已有归属**的目录 → 拒绝接管
        // （旧语义「跳过比对仍通过」正是覆盖他任务成品的 P0 缺口）；
        // 双方都无身份（旧标记/旧会话）的兼容路径见
        // identity_gate_rejects_session_without_pid_on_owned_dir。
        assert!(identity_gate(&dir, "书", 222, None, None).is_none());
        // 无输出标记 → 拒绝。
        fs::remove_file(dir.join(OUTPUT_MARKER)).unwrap();
        assert!(identity_gate(&dir, "书", 222, Some(42), None).is_none());
    }

    /// NG-106：续跑预检识别他任务目录并给出具体原因；运行时拒绝接管带原因
    /// 报告，不再静默换目录，原目录文件不动。
    #[test]
    fn resume_audit_rejects_foreign_task_dir_and_reports_reason() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let input = write_input(&in_dir, "书.txt");
        let bytes = fs::read(&input).unwrap();
        let input_hash = fnv1a(&bytes);
        // 他任务目录：完整标记（书籍/输入版本相符）但任务身份与会话不符。
        let out_dir = tmp.path().join("out");
        let foreign = out_dir.join("书");
        fs::create_dir_all(&foreign).unwrap();
        mark_output_dir(&foreign).unwrap();
        write_publication_identity_full(
            &foreign,
            &input.display().to_string(),
            input_hash,
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            Some(999),
            Some("batch-other"),
            None,
        )
        .unwrap();
        let marker_before = fs::read(foreign.join(PUBLICATION_MARKER)).unwrap();
        let session = BatchSession {
            inputs: vec![input.clone()],
            out_dir: out_dir.clone(),
            recursive: false,
            reports: vec![],
            config: None,
            books: vec![BookProgress {
                file: input.display().to_string(),
                dir: Some(foreign.clone()),
                stage: BookStage::Failed,
                input_size: bytes.len() as u64,
                input_mtime: fs::metadata(&input)
                    .unwrap()
                    .modified()
                    .unwrap()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs(),
                input_hash,
                publish: crate::workflow::PublishSnapshot {
                    publication_id: Some(42),
                    batch_id: Some("batch-self".into()),
                    ..Default::default()
                },
                ..Default::default()
            }],
            finished: false,
        };
        let audit = audit_resume_dirs(&session);
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].verdict, ResumeDirVerdict::Rejected);
        assert!(
            audit[0].reason.contains("制作任务身份"),
            "原因须点明任务身份不符：{}",
            audit[0].reason
        );
        // 运行时同场景：拒绝接管带原因报告，原目录标记不动，另配新目录。
        let job = BatchJob {
            inputs: vec![input.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: session.books.clone(),
                persist: None,
            },
            |_, _, _| {},
        );
        assert!(reports[0].ok, "{}", reports[0].message);
        assert!(
            reports[0].message.contains("归属校验未通过"),
            "拒绝接管必须写进结果消息：{}",
            reports[0].message
        );
        assert_eq!(
            fs::read(foreign.join(PUBLICATION_MARKER)).unwrap(),
            marker_before,
            "他任务目录不得改动"
        );
        assert!(out_dir.join("书-2").join("book.epub").is_file());
    }

    /// NG-106：会话级批次比对只出现在预检层——书籍/输入/任务身份都相符但
    /// 目录属其他批次时，预检拒绝，运行时门禁（批次仅溯源）仍放行。
    #[test]
    fn resume_audit_flags_batch_id_mismatch() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let input = write_input(&in_dir, "书.txt");
        let bytes = fs::read(&input).unwrap();
        let input_hash = fnv1a(&bytes);
        let out_dir = tmp.path().join("out");
        let dir = out_dir.join("书");
        fs::create_dir_all(&dir).unwrap();
        mark_output_dir(&dir).unwrap();
        write_publication_identity_full(
            &dir,
            &input.display().to_string(),
            input_hash,
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            Some(42),
            Some("batch-other"),
            None,
        )
        .unwrap();
        let session = BatchSession {
            inputs: vec![input.clone()],
            out_dir,
            recursive: false,
            reports: vec![],
            config: None,
            books: vec![BookProgress {
                file: input.display().to_string(),
                dir: Some(dir),
                stage: BookStage::Failed,
                input_size: bytes.len() as u64,
                input_mtime: fs::metadata(&input)
                    .unwrap()
                    .modified()
                    .unwrap()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs(),
                input_hash,
                publish: crate::workflow::PublishSnapshot {
                    publication_id: Some(42),
                    batch_id: Some("batch-self".into()),
                    ..Default::default()
                },
                ..Default::default()
            }],
            finished: false,
        };
        let audit = audit_resume_dirs(&session);
        assert_eq!(audit[0].verdict, ResumeDirVerdict::Rejected);
        assert!(
            audit[0].reason.contains("其他批次"),
            "原因须点明批次归属：{}",
            audit[0].reason
        );
    }

    /// NG-106：正常制作后的会话目录预检应判 Owned（含批次一致）。
    #[test]
    fn resume_audit_accepts_owned_dir_after_run() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let input = write_input(&in_dir, "书.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![input.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let captured: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink: PersistHook = {
            let captured = captured.clone();
            std::sync::Arc::new(move |books: &[BookProgress]| {
                *captured.lock().unwrap() = books.to_vec();
            })
        };
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![],
                persist: Some(sink),
            },
            |_, _, _| {},
        );
        assert!(reports[0].ok, "{}", reports[0].message);
        let books = captured.lock().unwrap().clone();
        assert_eq!(books.len(), 1);
        let session = BatchSession {
            inputs: vec![input.clone()],
            out_dir,
            recursive: false,
            reports: vec![],
            config: None,
            books,
            finished: true,
        };
        let audit = audit_resume_dirs(&session);
        assert_eq!(audit[0].verdict, ResumeDirVerdict::Owned, "{:?}", audit[0]);
        assert!(audit[0].reason.is_empty());
    }

    /// NG-106：原始小说修改后预检拒绝（输入指纹从严）。
    #[test]
    fn resume_audit_flags_input_change() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let input = write_input(&in_dir, "书.txt");
        let bytes = fs::read(&input).unwrap();
        let input_hash = fnv1a(&bytes);
        let out_dir = tmp.path().join("out");
        let dir = out_dir.join("书");
        fs::create_dir_all(&dir).unwrap();
        mark_output_dir(&dir).unwrap();
        write_publication_identity_full(
            &dir,
            &input.display().to_string(),
            input_hash,
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            Some(42),
            Some("batch-self"),
            None,
        )
        .unwrap();
        let session = BatchSession {
            inputs: vec![input.clone()],
            out_dir,
            recursive: false,
            reports: vec![],
            config: None,
            books: vec![BookProgress {
                file: input.display().to_string(),
                dir: Some(dir),
                stage: BookStage::Done,
                input_size: bytes.len() as u64,
                input_mtime: fs::metadata(&input)
                    .unwrap()
                    .modified()
                    .unwrap()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs(),
                input_hash,
                publish: crate::workflow::PublishSnapshot {
                    publication_id: Some(42),
                    batch_id: Some("batch-self".into()),
                    ..Default::default()
                },
                ..Default::default()
            }],
            finished: false,
        };
        assert_eq!(
            audit_resume_dirs(&session)[0].verdict,
            ResumeDirVerdict::Owned
        );
        // 输入被修改（内容变化，大小/时间可不变）：预检转为拒绝。
        fs::write(&input, "第1章\n内容已改。\n").unwrap();
        let audit = audit_resume_dirs(&session);
        assert_eq!(audit[0].verdict, ResumeDirVerdict::Rejected);
        assert!(
            audit[0].reason.contains("已修改"),
            "原因须点明输入变化：{}",
            audit[0].reason
        );
    }

    /// NG-106（二轮/P0 复现）：**无制作身份的失败会话**（publication_id=None，
    /// 未完成过 EPUB 阶段）指向已被他任务成功拥有的目录时，预检与运行时门禁
    /// 都必须拒绝接管——旧实现「双方都有 ID 才比较」，无 ID 会话恰好全部跳过，
    /// 导致覆盖他任务成品（上轮新增测试只构造了双方都有 ID 的场景，未覆盖此路径）。
    #[test]
    fn resume_without_publication_id_never_takes_over_owned_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let input = write_input(&in_dir, "a.txt");
        let out_dir = tmp.path().join("out");
        // 任务 B：不同规则（你好→您好）正常制作成功，拥有 out/a。
        let mut rules_b = RuleLibrary::default();
        rules_b.rules.push(RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "任务B规则".into(),
            pattern: "你好".into(),
            replacement: Some("您好".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        let job_b = BatchJob {
            inputs: vec![input.clone()],
            rules: rules_b,
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports_b = run(&job_b, None, |_, _, _| {});
        assert!(reports_b[0].ok, "{}", reports_b[0].message);
        let dir_b = out_dir.join("a");
        let txt_b = fs::read_to_string(dir_b.join("book.txt")).unwrap();
        let epub_b = fs::read(dir_b.join("book.epub")).unwrap();
        let marker_b = fs::read(dir_b.join(PUBLICATION_MARKER)).unwrap();
        assert!(txt_b.contains("您好"), "任务 B 规则须生效：{txt_b}");
        // 任务 A 的失败进度：dir 指向 B 的目录，但从未取得制作身份（pid/batch 均 None）。
        let bytes = fs::read(&input).unwrap();
        let progress_a = BookProgress {
            file: input.display().to_string(),
            dir: Some(dir_b.clone()),
            stage: BookStage::Failed,
            input_size: bytes.len() as u64,
            input_mtime: fs::metadata(&input)
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            input_hash: fnv1a(&bytes),
            ..BookProgress::default()
        };
        // 预检必须拒绝（旧实现返回 Owned——P0 复现）。
        let session_a = BatchSession {
            inputs: vec![input.clone()],
            out_dir: out_dir.clone(),
            recursive: false,
            reports: vec![],
            config: None,
            books: vec![progress_a.clone()],
            finished: false,
        };
        let audit = audit_resume_dirs(&session_a);
        assert_eq!(
            audit[0].verdict,
            ResumeDirVerdict::Rejected,
            "无制作身份的会话不得判为 Owned：{:?}",
            audit[0]
        );
        // 运行时同场景：B 的成品字节不变，A 另配新目录，拒绝须写明原因。
        let job_a = BatchJob {
            inputs: vec![input.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports_a = run_controlled_with_hooks(
            &job_a,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![progress_a],
                persist: None,
            },
            |_, _, _| {},
        );
        assert!(reports_a[0].ok, "{}", reports_a[0].message);
        assert!(
            reports_a[0].message.contains("归属校验未通过"),
            "拒绝接管须写明原因：{}",
            reports_a[0].message
        );
        assert_eq!(
            fs::read_to_string(dir_b.join("book.txt")).unwrap(),
            txt_b,
            "任务 B 的 book.txt 不得被改写"
        );
        assert_eq!(fs::read(dir_b.join("book.epub")).unwrap(), epub_b);
        assert_eq!(fs::read(dir_b.join(PUBLICATION_MARKER)).unwrap(), marker_b);
        // A 另配新目录制作成功。
        assert!(out_dir.join("a-2").join("book.epub").is_file());
    }

    /// NG-129（三轮/P0 复现）：任务 B 成品的身份标记为**旧版兼容格式**（真实
    /// book_id/input_hash/TXT/EPUB 摘要，但无 publication_id/batch_id），任务 A
    /// 的失败进度**没有任何已验证摘要**——旧实现「双方都无 ID 走兼容路径 +
    /// 条件式摘要比对被跳过」导致 A 接管并隔离改写 B 的成品。空手会话不得仅凭
    /// 输入相同接管旧目录。
    #[test]
    fn resume_without_pid_and_hashes_cannot_take_over_legacy_output() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let input = write_input(&in_dir, "a.txt");
        let out_dir = tmp.path().join("out");
        // 任务 B：不同规则（你好→您好）正常制作成功，拥有 out/a。
        let mut rules_b = RuleLibrary::default();
        rules_b.rules.push(RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "任务B规则".into(),
            pattern: "你好".into(),
            replacement: Some("您好".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        let job_b = BatchJob {
            inputs: vec![input.clone()],
            rules: rules_b,
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports_b = run(&job_b, None, |_, _, _| {});
        assert!(reports_b[0].ok, "{}", reports_b[0].message);
        let dir_b = out_dir.join("a");
        // 把 B 的身份标记改写为旧版兼容格式：保留真实摘要，去掉制作身份。
        let id = publication_identity(&dir_b).unwrap();
        write_publication_identity(&dir_b, &id.book_id, id.input_hash, &id.files).unwrap();
        let legacy = publication_identity(&dir_b).unwrap();
        assert!(
            legacy.publication_id.is_none() && legacy.batch_id.is_none(),
            "前置：已改为旧版兼容身份"
        );
        let txt_b = fs::read_to_string(dir_b.join("book.txt")).unwrap();
        let epub_b = fs::read(dir_b.join("book.epub")).unwrap();
        let report_b = fs::read(dir_b.join("report.json")).unwrap();
        let marker_b = fs::read(dir_b.join(PUBLICATION_MARKER)).unwrap();
        assert!(txt_b.contains("您好"), "任务 B 规则须生效：{txt_b}");
        // 任务 A 的失败进度：无制作身份（pid=None）、无任何已验证摘要。
        let bytes = fs::read(&input).unwrap();
        let progress_a = BookProgress {
            file: input.display().to_string(),
            dir: Some(dir_b.clone()),
            stage: BookStage::Failed,
            input_size: bytes.len() as u64,
            input_mtime: fs::metadata(&input)
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            input_hash: fnv1a(&bytes),
            ..BookProgress::default()
        };
        assert!(
            progress_a.publish.verified_hashes.is_empty(),
            "前置：空手会话（无已验证摘要）"
        );
        // 预检必须拒绝（旧实现返回 Owned——P0 复现）。
        let session_a = BatchSession {
            inputs: vec![input.clone()],
            out_dir: out_dir.clone(),
            recursive: false,
            reports: vec![],
            config: None,
            books: vec![progress_a.clone()],
            finished: false,
        };
        let audit = audit_resume_dirs(&session_a);
        assert_eq!(
            audit[0].verdict,
            ResumeDirVerdict::Rejected,
            "空手会话不得判为 Owned：{:?}",
            audit[0]
        );
        // 运行时同场景：B 的成品逐字节不变，不得产生 .corrupt-*，A 另配新目录。
        let job_a = BatchJob {
            inputs: vec![input.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports_a = run_controlled_with_hooks(
            &job_a,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![progress_a],
                persist: None,
            },
            |_, _, _| {},
        );
        assert!(reports_a[0].ok, "{}", reports_a[0].message);
        assert!(
            reports_a[0].message.contains("归属校验未通过"),
            "拒绝接管须写明原因：{}",
            reports_a[0].message
        );
        assert_eq!(
            fs::read_to_string(dir_b.join("book.txt")).unwrap(),
            txt_b,
            "任务 B 的 book.txt 不得被改写"
        );
        assert_eq!(fs::read(dir_b.join("book.epub")).unwrap(), epub_b);
        assert_eq!(fs::read(dir_b.join("report.json")).unwrap(), report_b);
        assert_eq!(fs::read(dir_b.join(PUBLICATION_MARKER)).unwrap(), marker_b);
        assert!(
            !dir_b.to_string_lossy().contains("corrupt")
                && fs::read_dir(&dir_b).unwrap().all(|e| !e
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains("corrupt")),
            "不得产生 .corrupt-* 隔离文件"
        );
        assert!(out_dir.join("a-2").join("book.epub").is_file());
    }

    /// NG-141（四轮/P0 复现）：身份组合矩阵第四格——**会话有制作 ID**（真实
    /// 失败于 EPUB 阶段、仅 TXT 摘要）+ **旧版无 ID 目录**（他任务成品以
    /// write_publication_identity 记录）仍被接管改写。穷尽匹配后该组合
    /// (Some, None) 拒绝；矩阵其余三格（None+Some、异 ID、None+None 无证据）
    /// 保持拒绝。A 的失败进度为真实运行产物（缺图失败），非手工伪造。
    #[test]
    fn session_with_pid_cannot_take_over_legacy_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        // 自造输入含图片引用但不提供 x.svg：A 将失败于 EPUB 阶段（真实失败进度）。
        let input = in_dir.join("a.txt");
        fs::write(&input, "第1章 起\n你好。\n![图](x.svg)\n").unwrap();
        let out_dir = tmp.path().join("out");
        // 任务 A：真实运行、缺图失败——已取得制作 ID 与 TXT 摘要。
        let mut rules_a = RuleLibrary::default();
        rules_a.rules.push(RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "任务A规则".into(),
            pattern: "你好".into(),
            replacement: Some("您好".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        let job_a = BatchJob {
            inputs: vec![input.clone()],
            rules: rules_a,
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        // 用持久化钩子捕获 A 的真实失败进度。
        let progress_slot: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let slot = progress_slot.clone();
        let persist = std::sync::Arc::new(move |books: &[BookProgress]| {
            *slot.lock().unwrap() = books.to_vec();
        });
        let reports_a = run_controlled_with_hooks(
            &job_a,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![],
                persist: Some(persist),
            },
            |_, _, _| {},
        );
        assert!(!reports_a[0].ok, "缺图须失败：{}", reports_a[0].message);
        let progress_a = progress_slot.lock().unwrap()[0].clone();
        assert!(
            progress_a.publish.publication_id.is_some(),
            "前置：A 已取得制作 ID（真实失败进度）"
        );
        assert!(
            progress_a.publish.verified_hashes.contains_key("book.txt")
                && !progress_a.publish.verified_hashes.contains_key("book.epub"),
            "前置：A 仅 TXT 摘要（EPUB 阶段失败）"
        );
        // 归档 A 的部分目录，补齐图片（审查场景：B 正常成书）。
        let dir_a = out_dir.join("a");
        let archive = tmp.path().join("archive");
        fs::create_dir_all(&archive).unwrap();
        for entry in fs::read_dir(&dir_a).unwrap() {
            let p = entry.unwrap().path();
            let _ = fs::rename(&p, archive.join(p.file_name().unwrap()));
        }
        let _ = fs::remove_dir(&dir_a);
        let svg: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>";
        fs::write(in_dir.join("x.svg"), svg).unwrap();
        let mut rules_b = RuleLibrary::default();
        rules_b.rules.push(RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "任务B规则".into(),
            pattern: "你好".into(),
            replacement: Some("再见".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        let job_b = BatchJob {
            inputs: vec![input.clone()],
            rules: rules_b,
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports_b = run(&job_b, None, |_, _, _| {});
        assert!(reports_b[0].ok, "{}", reports_b[0].message);
        // 把 B 的身份标记改写为旧版兼容格式（真实摘要，无制作身份）。
        let id = publication_identity(&dir_a).unwrap();
        write_publication_identity(&dir_a, &id.book_id, id.input_hash, &id.files).unwrap();
        let legacy = publication_identity(&dir_a).unwrap();
        assert!(legacy.publication_id.is_none(), "前置：旧版兼容身份");
        let txt_b = fs::read_to_string(dir_a.join("book.txt")).unwrap();
        let epub_b = fs::read(dir_a.join("book.epub")).unwrap();
        let marker_b = fs::read(dir_a.join(PUBLICATION_MARKER)).unwrap();
        assert!(txt_b.contains("再见"), "任务 B 规则须生效：{txt_b}");
        // 预检必须拒绝（旧实现返回 Owned——四轮 P0 复现）。
        let session_a = BatchSession {
            inputs: vec![input.clone()],
            out_dir: out_dir.clone(),
            recursive: false,
            reports: vec![],
            config: None,
            books: vec![progress_a.clone()],
            finished: false,
        };
        let audit = audit_resume_dirs(&session_a);
        assert_eq!(
            audit[0].verdict,
            ResumeDirVerdict::Rejected,
            "有 ID 会话不得接管无 ID 旧目录：{:?}",
            audit[0]
        );
        // 运行时同场景：B 成品逐字节不变，A 另配新目录。
        let job_a2 = BatchJob {
            inputs: vec![input.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports_a2 = run_controlled_with_hooks(
            &job_a2,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![progress_a],
                persist: None,
            },
            |_, _, _| {},
        );
        assert!(reports_a2[0].ok, "{}", reports_a2[0].message);
        assert!(
            reports_a2[0].message.contains("归属校验未通过"),
            "拒绝接管须写明原因：{}",
            reports_a2[0].message
        );
        assert_eq!(
            fs::read_to_string(dir_a.join("book.txt")).unwrap(),
            txt_b,
            "任务 B 的 book.txt 不得被改写"
        );
        assert_eq!(fs::read(dir_a.join("book.epub")).unwrap(), epub_b);
        assert_eq!(fs::read(dir_a.join(PUBLICATION_MARKER)).unwrap(), marker_b);
        assert!(
            fs::read_dir(&dir_a).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("corrupt")),
            "不得产生 .corrupt-* 隔离文件"
        );
        assert!(out_dir.join("a-2").join("book.epub").is_file());
    }

    /// NG-155/156（五轮/P0 复现）：**两个独立任务真实生成完全相同的 EPUB**（
    /// 同书稿同配置——正常现象），目录身份切换为旧版兼容格式（双方无制作 ID）
    /// 后，旧实现把「内容一致」当作归属证据授权可写恢复——任务 A 续跑隔离并
    /// 改写了任务 B 的成品。内容一致 ≠ 任务归属：旧版目录只允许 Done 只读
    /// 复用，任何可写恢复另配新目录。
    #[test]
    fn identical_epub_content_does_not_grant_write_access_to_legacy_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        // 含图输入（A/B 用同一份真实资源独立制作）。
        let svg: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>";
        fs::write(in_dir.join("x.svg"), svg).unwrap();
        let input = in_dir.join("a.txt");
        fs::write(&input, "第1章 起\n见 ![图](x.svg)\n").unwrap();
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![input.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        // 任务 A 真实制作成功，捕获 EPUB 阶段进度（带 pid 与已验证摘要）。
        let slot_a: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sa = slot_a.clone();
        let persist_a = std::sync::Arc::new(move |b: &[BookProgress]| {
            *sa.lock().unwrap() = b.to_vec();
        });
        let reports_a = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![],
                persist: Some(persist_a),
            },
            |_, _, _| {},
        );
        assert!(reports_a[0].ok, "{}", reports_a[0].message);
        let dir_a = out_dir.join("a");
        let epub_a = fs::read(dir_a.join("book.epub")).unwrap();
        // 归档 A 目录，任务 B 独立制作（相同输入/配置 → 字节级相同成品）。
        let archive = tmp.path().join("archive");
        fs::create_dir_all(&archive).unwrap();
        for e in fs::read_dir(&dir_a).unwrap() {
            let p = e.unwrap().path();
            let _ = fs::rename(&p, archive.join(p.file_name().unwrap()));
        }
        let _ = fs::remove_dir(&dir_a);
        let slot_b: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sb = slot_b.clone();
        let persist_b = std::sync::Arc::new(move |b: &[BookProgress]| {
            *sb.lock().unwrap() = b.to_vec();
        });
        let reports_b = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![],
                persist: Some(persist_b),
            },
            |_, _, _| {},
        );
        assert!(reports_b[0].ok, "{}", reports_b[0].message);
        let epub_b = fs::read(dir_a.join("book.epub")).unwrap();
        assert_eq!(epub_a, epub_b, "前置：同书稿同配置生成字节级相同成品");
        // 把 B 的身份标记与 B 的进度都切换为旧版兼容格式（真实摘要，无制作 ID）。
        let id = publication_identity(&dir_a).unwrap();
        write_publication_identity(&dir_a, &id.book_id, id.input_hash, &id.files).unwrap();
        let progress_b = slot_b.lock().unwrap()[0].clone();
        let mut legacy_progress = progress_b.clone();
        legacy_progress.publish.publication_id = None;
        legacy_progress.publish.batch_id = None;
        // 模拟中断（可写恢复路径；Done 只读复用在测试末尾单独验证）。
        legacy_progress.stage = BookStage::Failed;
        let txt_b = fs::read_to_string(dir_a.join("book.txt")).unwrap();
        let epub_b2 = fs::read(dir_a.join("book.epub")).unwrap();
        let marker_b = fs::read(dir_a.join(PUBLICATION_MARKER)).unwrap();
        // 预检必须拒绝（旧实现返回 Owned——五轮 P0 复现）。
        let session = BatchSession {
            inputs: vec![input.clone()],
            out_dir: out_dir.clone(),
            recursive: false,
            reports: vec![],
            config: None,
            books: vec![legacy_progress.clone()],
            finished: false,
        };
        let audit = audit_resume_dirs(&session);
        assert_eq!(
            audit[0].verdict,
            ResumeDirVerdict::Rejected,
            "内容一致不判 Owned：{:?}",
            audit[0]
        );
        // 运行时：B 的成品逐字节不变（旧实现隔离改写）。
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![legacy_progress.clone()],
                persist: None,
            },
            |_, _, _| {},
        );
        assert!(reports[0].ok, "{}", reports[0].message);
        assert!(
            reports[0].message.contains("归属校验未通过"),
            "拒绝须写明原因：{}",
            reports[0].message
        );
        assert_eq!(fs::read_to_string(dir_a.join("book.txt")).unwrap(), txt_b);
        assert_eq!(fs::read(dir_a.join("book.epub")).unwrap(), epub_b2);
        assert_eq!(fs::read(dir_a.join(PUBLICATION_MARKER)).unwrap(), marker_b);
        assert!(
            fs::read_dir(&dir_a).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("corrupt")),
            "不得产生 .corrupt-* 隔离文件"
        );
        // Done 只读复用路径：LegacyVerified 允许完整验证复用（跳过重做）。
        let mut done_progress = legacy_progress;
        done_progress.stage = BookStage::Done;
        let done_reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![done_progress],
                persist: None,
            },
            |_, _, _| {},
        );
        assert!(done_reports[0].ok, "{}", done_reports[0].message);
        assert_eq!(
            fs::read(dir_a.join("book.epub")).unwrap(),
            epub_b2,
            "Done 只读复用不改写成"
        );
    }

    /// NG-141 补格（五轮矩阵建议）：**Cancelled 状态 + Kindle 阶段部分完成**
    /// 的会话恢复异 ID 目录（含完整 Kindle 产物）——归属不符拒绝，即使会话
    /// 记录了 Kindle 摘要与身份。运行时同场景：目录成品不变。
    #[test]
    fn cancelled_session_with_kindle_progress_rejects_foreign_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let input = write_input(&in_dir, "c.txt");
        let out_dir = tmp.path().join("out");
        // 任务 B 正常制作。
        let job = BatchJob {
            inputs: vec![input.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let reports_b = run(&job, None, |_, _, _| {});
        assert!(reports_b[0].ok, "{}", reports_b[0].message);
        let dir_b = out_dir.join("c");
        let txt_b = fs::read_to_string(dir_b.join("book.txt")).unwrap();
        // 任务 A：Cancelled 进度（模拟 Kindle 阶段中断）指向 B 的目录，
        // 带 pid（与 B 不同）与已验证 TXT/EPUB 摘要——异 ID 拒绝。
        let bytes = fs::read(&input).unwrap();
        let progress_a = BookProgress {
            file: input.display().to_string(),
            dir: Some(dir_b.clone()),
            stage: BookStage::Cancelled,
            input_size: bytes.len() as u64,
            input_mtime: fs::metadata(&input)
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            input_hash: fnv1a(&bytes),
            publish: crate::workflow::PublishSnapshot {
                publication_id: Some(12345),
                epub_done: true,
                txt_checked: true,
                ..Default::default()
            },
            ..Default::default()
        };
        // 预检拒绝（异 ID）。
        let session = BatchSession {
            inputs: vec![input.clone()],
            out_dir: out_dir.clone(),
            recursive: false,
            reports: vec![],
            config: None,
            books: vec![progress_a.clone()],
            finished: false,
        };
        let audit = audit_resume_dirs(&session);
        assert_eq!(audit[0].verdict, ResumeDirVerdict::Rejected);
        // 运行时：B 成品不变，A 另配新目录。
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &BatchHooks {
                resume: vec![progress_a],
                persist: None,
            },
            |_, _, _| {},
        );
        assert!(reports[0].ok, "{}", reports[0].message);
        assert!(reports[0].message.contains("归属校验未通过"));
        assert_eq!(fs::read_to_string(dir_b.join("book.txt")).unwrap(), txt_b);
        assert!(out_dir.join("c-2").join("book.epub").is_file());
    }

    /// NG-106（二轮）：门禁单元——会话无制作身份而目录已有归属 → 拒绝；
    /// 双方都无身份（旧目录/旧会话）仍走产物摘要兼容路径。
    #[test]
    fn identity_gate_rejects_session_without_pid_on_owned_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        fs::create_dir_all(&dir).unwrap();
        mark_output_dir(&dir).unwrap();
        write_publication_identity_full(
            &dir,
            "书",
            222,
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            Some(999),
            Some("batch-b"),
            None,
        )
        .unwrap();
        // 无身份会话 + 已归属目录 → 拒绝（P0 复现路径）。
        assert!(
            identity_gate(&dir, "书", 222, None, None).is_none(),
            "会话从未取得制作身份，目录却已有他人归属——必须拒绝接管"
        );
        // 有身份会话 + 身份相符 → 通过。
        assert!(identity_gate(&dir, "书", 222, Some(999), None).is_some());
        // 有身份会话 + 身份不符 → 拒绝（既有语义）。
        assert!(identity_gate(&dir, "书", 222, Some(42), None).is_none());
        // NG-129（三轮）：双方都无身份（旧版兼容标记）→ 须有共同产物证据——
        // 空手会话拒绝；持有与目录一致的已验证 EPUB 摘要才允许兼容接管。
        let old = tmp.path().join("old");
        fs::create_dir_all(&old).unwrap();
        mark_output_dir(&old).unwrap();
        let mut old_files = std::collections::BTreeMap::new();
        old_files.insert("book.epub".to_owned(), 777u64);
        write_publication_identity_full(
            &old,
            "书",
            222,
            &old_files,
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(
            identity_gate(&old, "书", 222, None, None).is_none(),
            "空手会话（无任何已验证摘要）不得接管旧目录（NG-129）"
        );
        assert!(
            identity_gate(&old, "书", 222, None, Some(778)).is_none(),
            "摘要与目录记录不一致不得接管"
        );
        assert!(
            identity_gate(&old, "书", 222, None, Some(777)).is_some(),
            "持有与目录一致的已验证摘要方可兼容接管"
        );
    }

    /// NG-076/091：中断目录中混入他书 EPUB，续跑须按归属/内容识别，不接管、
    /// 不修改他书目录，另配新目录重做，不报告成功。
    #[test]
    fn resume_rejects_epub_from_other_book() {
        use crate::workflow::Workflow;
        let tmp = tempfile::tempdir().unwrap();
        // 先制作「第一本」的完整 EPUB。
        let book_a = OwnedBook::from_text("第1章\n第一本。\n", "第一本", None, None).unwrap();
        let outcome_a = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book_a)
            .unwrap();
        let out_dir = tmp.path().join("out");
        let fake_dir = out_dir.join("b");
        outcome_a
            .publish(&fake_dir, &[], None, &ExportOptions::default())
            .unwrap();
        mark_output_dir(&fake_dir).unwrap();
        // 「第二本」输入，状态 Failed，进度声称已完成，目录指向混入的他书产物。
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let b = in_dir.join("b.txt");
        fs::write(&b, "第1章\n第二本。\n").unwrap();
        let job = BatchJob {
            inputs: vec![b.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let books = vec![BookProgress {
            file: b.display().to_string(),
            dir: Some(fake_dir.clone()),
            publish: crate::workflow::PublishSnapshot {
                dir_created: true,
                txt_checked: true,
                epub_done: true,
                ..Default::default()
            },
            stage: BookStage::Failed,
            ..Default::default()
        }];
        let hooks = BatchHooks {
            resume: books,
            persist: None,
        };
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        assert!(reports[0].ok);
        // NG-091：他书目录绝不修改——fake_dir 仍是「第一本」原样（含其 EPUB）。
        let foreign_txt = fs::read_to_string(fake_dir.join("book.txt")).unwrap();
        assert!(foreign_txt.contains("第一本"), "{foreign_txt}");
        assert!(!foreign_txt.contains("第二本"), "{foreign_txt}");
        // 成品另配新目录（b-2），内容为「第二本」，TXT 与 EPUB 同源。
        let new_dir = out_dir.join("b-2");
        let txt = fs::read_to_string(new_dir.join("book.txt")).unwrap();
        assert!(txt.contains("第二本"), "{txt}");
        assert!(!txt.contains("第一本"), "{txt}");
        let mut zip =
            zip::ZipArchive::new(fs::File::open(new_dir.join("book.epub")).unwrap()).unwrap();
        let mut html = String::new();
        {
            use std::io::Read;
            zip.by_name("OEBPS/chapter0.html")
                .unwrap()
                .read_to_string(&mut html)
                .unwrap();
        }
        assert!(html.contains("第二本"), "{html}");
        assert!(!html.contains("第一本"), "他书 EPUB 不得被接管：{html}");
    }

    /// NG-077：Done 状态 EPUB 被截断为 0 字节，续跑须重做不得判成功。
    #[test]
    fn resume_done_zero_byte_epub_is_reprocessed() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = write_input(&in_dir, "a.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let saved: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = saved.clone();
        let hooks = BatchHooks {
            resume: vec![],
            persist: Some(std::sync::Arc::new(move |b: &[BookProgress]| {
                *sink.lock().unwrap() = b.to_vec();
            })),
        };
        run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        let books = saved.lock().unwrap().clone();
        assert_eq!(books[0].stage, BookStage::Done);
        let dir = books[0].dir.clone().unwrap();
        // 截断 EPUB 为 0 字节。
        fs::write(dir.join("book.epub"), b"").unwrap();
        let hooks = BatchHooks {
            resume: books,
            persist: None,
        };
        let mut seen = Vec::new();
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |i, _, f| seen.push((i, f.to_owned())),
        );
        assert_eq!(
            seen,
            vec![(0, a.display().to_string())],
            "0 字节 EPUB 须重做"
        );
        assert!(reports[0].ok);
        // 重做分配新目录，扫描找到非空 EPUB。
        let regenerated = fs::read_dir(&out_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .any(|d| {
                fs::metadata(d.join("book.epub"))
                    .map(|m| m.len() > 0)
                    .unwrap_or(false)
            });
        assert!(regenerated, "须重新生成非空 EPUB");
    }

    /// NG-035：已完成的产物被手工删除，续跑须重新处理而非直接跳过。
    #[test]
    fn resume_reprocesses_book_whose_artifacts_were_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = write_input(&in_dir, "a.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let saved: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = saved.clone();
        let hooks = BatchHooks {
            resume: vec![],
            persist: Some(std::sync::Arc::new(move |b: &[BookProgress]| {
                *sink.lock().unwrap() = b.to_vec();
            })),
        };
        run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        let books = saved.lock().unwrap().clone();
        let dir = books[0].dir.clone().unwrap();
        assert!(dir.join("book.epub").is_file());
        fs::remove_dir_all(&dir).unwrap();
        let hooks = BatchHooks {
            resume: books,
            persist: None,
        };
        let mut seen = Vec::new();
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |i, _, f| seen.push((i, f.to_owned())),
        );
        assert_eq!(
            seen,
            vec![(0, a.display().to_string())],
            "产物缺失须重新处理"
        );
        assert!(reports[0].ok);
        assert!(dir.join("book.epub").is_file(), "重新生成产物");
    }

    /// NG-090/091/092/093 验收矩阵辅助：先把单本书跑到 Done，再对其输出目录施加
    /// 变异并以指定状态续跑。返回报告、输出根目录、原目录与临时目录（须保持存活）。
    fn resume_after_mutation(
        stage: BookStage,
        mutate: impl Fn(&Path),
    ) -> (Vec<BatchReport>, PathBuf, PathBuf, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = write_input(&in_dir, "a.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        let saved: std::sync::Arc<std::sync::Mutex<Vec<BookProgress>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = saved.clone();
        let hooks = BatchHooks {
            resume: vec![],
            persist: Some(std::sync::Arc::new(move |b: &[BookProgress]| {
                *sink.lock().unwrap() = b.to_vec();
            })),
        };
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        assert!(reports[0].ok, "首跑须成功");
        let mut bp = saved.lock().unwrap()[0].clone();
        let orig_dir = bp.dir.clone().unwrap();
        mutate(&orig_dir);
        bp.stage = stage;
        let hooks = BatchHooks {
            resume: vec![bp],
            persist: None,
        };
        let reports = run_controlled_with_hooks(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl::default(),
            &hooks,
            |_, _, _| {},
        );
        (reports, out_dir, orig_dir, tmp)
    }

    /// 输出根目录下存在「当前书稿」的同源成品（TXT 与 EPUB 都含本书正文）。
    fn has_correct_product(out_dir: &Path) -> bool {
        fs::read_dir(out_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .any(|d| {
                let txt_ok = fs::read_to_string(d.join("book.txt"))
                    .map(|s| s.contains("你好广告世界"))
                    .unwrap_or(false);
                let epub_ok = fs::File::open(d.join("book.epub"))
                    .ok()
                    .and_then(|f| zip::ZipArchive::new(f).ok())
                    .and_then(|mut z| {
                        use std::io::Read;
                        let mut html = String::new();
                        z.by_name("OEBPS/chapter0.html")
                            .ok()?
                            .read_to_string(&mut html)
                            .ok()?;
                        Some(html.contains("你好广告世界"))
                    })
                    .unwrap_or(false);
                txt_ok && epub_ok
            })
    }

    /// 制作一份「他书」的有效 EPUB 字节（用于混入测试）。
    fn foreign_epub_bytes(tmp: &Path) -> Vec<u8> {
        let book = OwnedBook::from_text("第1章\n他书正文。\n", "他书", None, None).unwrap();
        let outcome =
            crate::workflow::Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
                .unwrap()
                .run(book)
                .unwrap();
        let dir = tmp.join("foreign");
        outcome
            .publish(&dir, &[], None, &ExportOptions::default())
            .unwrap();
        fs::read(dir.join("book.epub")).unwrap()
    }

    /// NG-090（P0-01）：Done 续跑 EPUB 被换成他书（ZIP 可读、报告 ok），仍须按
    /// 内容摘要识别并重做——四种状态统一同一内容标准。
    #[test]
    fn resume_foreign_epub_swap_all_states() {
        for stage in [
            BookStage::Done,
            BookStage::Failed,
            BookStage::Running,
            BookStage::Cancelled,
        ] {
            let foreign = {
                let tmp = tempfile::tempdir().unwrap();
                foreign_epub_bytes(tmp.path())
            };
            let (reports, out_dir, _orig, _tmp) = resume_after_mutation(stage, |d| {
                fs::write(d.join("book.epub"), &foreign).unwrap();
            });
            assert!(reports[0].ok, "{stage:?} 续跑须成功");
            assert!(
                has_correct_product(&out_dir),
                "{stage:?}：他书 EPUB 混入后须产出本书同源成品"
            );
        }
    }

    /// NG-091（P0-02）：目录身份标记属他书 → 不接管、不修改，另配新目录。
    #[test]
    fn resume_foreign_identity_all_states() {
        for stage in [
            BookStage::Done,
            BookStage::Failed,
            BookStage::Running,
            BookStage::Cancelled,
        ] {
            let (reports, out_dir, orig, _tmp) = resume_after_mutation(stage, |d| {
                let mut files = std::collections::BTreeMap::new();
                files.insert("book.txt".to_owned(), 1u64);
                files.insert("book.epub".to_owned(), 2u64);
                write_publication_identity(d, "其他书", 999, &files).unwrap();
            });
            assert!(reports[0].ok, "{stage:?} 续跑须成功");
            assert!(has_correct_product(&out_dir), "{stage:?} 须产出本书成品");
            // 原目录身份标记未被改写（不接管他书目录）。
            let id = publication_identity(&orig).unwrap();
            assert_eq!(id.book_id, "其他书", "{stage:?}：他书目录不得被修改");
            assert!(out_dir.join("a-2").exists(), "{stage:?} 须另配新目录");
        }
    }

    /// NG-093（P1-01）：进度指向无输出标记的目录 → 不接管（避免 File exists），
    /// 另配新目录；原目录不被写入标记。
    #[test]
    fn resume_unmarked_dir_all_states() {
        // NG-093：Done 与其他状态同一归属门禁，无标记目录都不接管。
        for stage in [
            BookStage::Done,
            BookStage::Failed,
            BookStage::Running,
            BookStage::Cancelled,
        ] {
            let (reports, out_dir, orig, _tmp) = resume_after_mutation(stage, |d| {
                fs::remove_file(d.join(OUTPUT_MARKER)).unwrap();
            });
            assert!(reports[0].ok, "{stage:?} 续跑须成功");
            assert!(has_correct_product(&out_dir), "{stage:?} 须产出本书成品");
            assert!(
                !orig.join(OUTPUT_MARKER).exists(),
                "{stage:?}：无标记目录不得被接管/写标记"
            );
            assert!(out_dir.join("a-2").exists(), "{stage:?} 须另配新目录");
        }
    }

    /// NG-090：EPUB 被删除，四种状态续跑都须重新生成同源成品。
    #[test]
    fn resume_deleted_epub_all_states() {
        for stage in [
            BookStage::Done,
            BookStage::Failed,
            BookStage::Running,
            BookStage::Cancelled,
        ] {
            let (reports, out_dir, _orig, _tmp) = resume_after_mutation(stage, |d| {
                fs::remove_file(d.join("book.epub")).unwrap();
            });
            assert!(reports[0].ok, "{stage:?} 续跑须成功");
            assert!(has_correct_product(&out_dir), "{stage:?} 须重新生成 EPUB");
        }
    }

    /// NG-094（P1-04）：备用读取路径（首读失败）也记录输入内容版本，
    /// 续跑据此识别输入变化。
    #[test]
    fn fallback_read_records_input_version() {
        let tmp = tempfile::tempdir().unwrap();
        let in_dir = tmp.path().join("in");
        fs::create_dir_all(&in_dir).unwrap();
        let a = write_input(&in_dir, "a.txt");
        let out_dir = tmp.path().join("out");
        let job = BatchJob {
            inputs: vec![a.clone()],
            rules: RuleLibrary::default(),
            out_dir: out_dir.clone(),
            formats: vec![],
            export_epub: true,
        };
        // 直接以 input_bytes=None 触发备用读取：构造 state 走 attempt_one。
        let workflow = crate::service::prepare(&crate::service::ProcessingRequest::new(
            Plan::default(),
            RuleLibrary::default(),
            vec![],
            vec![],
        ));
        let mut state = BookState::default();
        let cancel = AtomicBool::new(false);
        let result = attempt_one(
            &a,
            None,
            &job,
            &workflow,
            None,
            &ExportOptions::default(),
            &mut state,
            &cancel,
            &|_, _| {},
            "test-batch",
            "test-profile",
        );
        assert!(result.is_ok(), "{result:?}");
        assert_ne!(state.input_hash, 0, "备用读取须记录内容版本");
        assert_eq!(state.input_size, fs::metadata(&a).unwrap().len());
        // 版本与直接读取字节一致。
        let bytes = fs::read(&a).unwrap();
        assert_eq!(state.input_hash, fnv1a(&bytes));
        // NG-094：备用读取也同步记录修改时间，三项输入版本元数据完整。
        let expected_mtime = fs::metadata(&a)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(state.input_mtime, expected_mtime, "备用读取须记录修改时间");
    }

    #[test]
    fn recursive_batches_with_output_do_not_grow_inputs_over_three_rounds() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        let source = root.join("原稿");
        fs::create_dir_all(&source).unwrap();
        let original = write_input(&source, "原稿.txt");
        let out = root.join("输出");

        for round in 1..=3 {
            let inputs =
                collect_inputs_with_output(std::slice::from_ref(&root), true, &out).unwrap();
            assert_eq!(inputs, vec![original.clone()]);
            let job = BatchJob {
                inputs,
                rules: RuleLibrary::default(),
                out_dir: out.clone(),
                formats: vec![],
                export_epub: true,
            };
            let reports = run(&job, None, |_, _, _| {});
            assert_eq!(reports.len(), 1);
            assert!(reports[0].ok, "{}", reports[0].message);

            // 原稿始终只导出一份；旧产物目录的输出标记，即使不带输出目录
            // 参数的普通递归扫描也不会把它们当作输入（P1-06）。
            let all_txt = collect_inputs(std::slice::from_ref(&root), true).unwrap();
            assert_eq!(all_txt, vec![original.clone()]);
            let stem = if round == 1 {
                "原稿".into()
            } else {
                format!("原稿-{round}")
            };
            assert!(out.join(stem).join("book.txt").exists());
        }
    }

    #[test]
    fn missing_converter_fails_fast_without_retry_or_partial_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let input = write_input(tmp.path(), "a.txt");
        let out = tmp.path().join("retry");
        let job = BatchJob {
            inputs: vec![input],
            rules: RuleLibrary::default(),
            out_dir: out.clone(),
            formats: vec![KindleFormat::Kf8],
            export_epub: true,
        };
        let reports = run_controlled(
            &job,
            Some(&tmp.path().join("不存在-ebook-convert")),
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl {
                retries: 2,
                ..BatchControl::default()
            },
            |_, _, _| {},
        );
        assert_eq!(reports.len(), 1);
        assert!(!reports[0].ok);
        assert!(
            reports[0].message.contains("Calibre"),
            "{}",
            reports[0].message
        );
        // 确定性错误不重试，也不生成 a/、a-2/、a-3/ 之类的半成品目录。
        assert!(
            !reports[0].message.contains("重试"),
            "{}",
            reports[0].message
        );
        assert!(!out.exists() || fs::read_dir(&out).unwrap().count() == 0);
    }

    #[test]
    fn deterministic_decode_error_is_not_retried() {
        let tmp = tempfile::tempdir().unwrap();
        let bad = tmp.path().join("坏编码.txt");
        fs::write(&bad, [0xFF, 0xFE, 0x41]).unwrap();
        let job = BatchJob {
            inputs: vec![bad],
            rules: RuleLibrary::default(),
            out_dir: tmp.path().join("out"),
            formats: vec![],
            export_epub: true,
        };
        let reports = run_controlled(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl {
                retries: 3,
                ..BatchControl::default()
            },
            |_, _, _| {},
        );
        assert!(!reports[0].ok);
        assert!(
            !reports[0].message.contains("重试"),
            "{}",
            reports[0].message
        );
    }

    #[test]
    fn controlled_batch_applies_pinyin_and_cancels() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("b.txt");
        fs::write(&a, "第1章 起\n他dēng上山顶\n").unwrap();
        fs::write(&b, "第1章 承\n乙\n").unwrap();
        let job = BatchJob {
            inputs: vec![a, b],
            rules: RuleLibrary::default(),
            out_dir: tmp.path().join("out"),
            formats: vec![],
            export_epub: false, // 只校对统计，验证拼音命中
        };
        let pinyin = vec![("dēng".to_string(), "登".to_string())];
        // 拼音生效：报告含 corrections（summary 提及）；不取消则两文件都处理。
        let reports = run_controlled(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl {
                pinyin: pinyin.clone(),
                ..BatchControl::default()
            },
            |_, _, _| {},
        );
        assert_eq!(reports.len(), 2);
        assert!(reports.iter().all(|r| r.ok));
        // 预先取消：全部记为已取消，不处理。
        let cancelled = run_controlled(
            &job,
            None,
            &Plan::default(),
            &ExportOptions::default(),
            vec![],
            &BatchControl {
                pinyin,
                cancel: std::sync::Arc::new(AtomicBool::new(true)),
                ..BatchControl::default()
            },
            |_, _, _| {},
        );
        assert_eq!(cancelled.len(), 2);
        assert!(cancelled.iter().all(|r| !r.ok && r.message == "已取消"));
    }

    #[cfg(unix)]
    #[test]
    fn collect_inputs_survives_symlink_cycle() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("第1章.txt"), "x").unwrap();
        // 子目录指回父目录，形成符号链接环；访问集合应阻止无限递归。
        let sub = root.join("环");
        std::os::unix::fs::symlink(&root, &sub).unwrap();
        let files = collect_inputs(std::slice::from_ref(&root), true).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name().unwrap(), "第1章.txt");
    }

    #[test]
    fn batch_session_round_trips_and_keeps_failed_reports() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("batch-session.json");
        let session = BatchSession {
            inputs: vec![PathBuf::from("/tmp/a.txt"), PathBuf::from("/tmp/b.txt")],
            out_dir: PathBuf::from("/tmp/out"),
            recursive: true,
            reports: vec![
                BatchReport {
                    file: "/tmp/a.txt".into(),
                    ok: true,
                    message: "已完成".into(),
                    chapters: 2,
                },
                BatchReport {
                    file: "/tmp/b.txt".into(),
                    ok: false,
                    message: "已取消".into(),
                    chapters: 0,
                },
            ],
            config: None,
            books: Vec::new(),
            finished: false,
        };
        save_session_in(&path, &session).unwrap();
        let back = load_session_in(&path).unwrap();
        assert_eq!(back.inputs, session.inputs);
        assert_eq!(back.out_dir, PathBuf::from("/tmp/out"));
        assert!(back.recursive);
        assert_eq!(back.reports.len(), 2);
        assert!(back.reports[0].ok);
        assert!(!back.reports[1].ok);
        assert_eq!(back.reports[1].message, "已取消");
        // 缺失或损坏的会话文件返回 None，不阻断启动。
        assert!(load_session_in(&tmp.path().join("missing.json")).is_none());
        let bad = tmp.path().join("bad.json");
        fs::write(&bad, "{not json").unwrap();
        assert!(load_session_in(&bad).is_none());
    }
}
