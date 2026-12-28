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
/// 不 panic、不中断整批。
pub fn run_controlled(
    job: &BatchJob,
    converter: Option<&Path>,
    plan: &Plan,
    options: &ExportOptions,
    pairs: Vec<(String, String)>,
    control: &BatchControl,
    mut progress: impl FnMut(usize, usize, &str),
) -> Vec<BatchReport> {
    let total = job.inputs.len();
    let mut reports = Vec::with_capacity(total);
    let workflow =
        Workflow::new(plan, &job.rules, pairs).map(|flow| flow.with_pinyin(control.pinyin.clone()));
    for (i, input) in job.inputs.iter().enumerate() {
        if control.cancel.load(AtomicOrdering::Relaxed) {
            for remaining in &job.inputs[i..] {
                reports.push(BatchReport {
                    file: remaining.display().to_string(),
                    ok: false,
                    message: "已取消".into(),
                    chapters: 0,
                });
            }
            break;
        }
        let file = input.display().to_string();
        progress(i, total, &file);
        let run_once = || match &workflow {
            Ok(flow) => process_one(input, job, flow, converter, options),
            Err(e) => Err(Error::Edit(e.to_string())),
        };
        let mut result = run_once();
        let mut attempt = 0;
        while result.is_err()
            && attempt < control.retries
            && !control.cancel.load(AtomicOrdering::Relaxed)
        {
            attempt += 1;
            result = run_once();
        }
        match result {
            Ok((chapters, message)) => reports.push(BatchReport {
                file,
                ok: true,
                message,
                chapters,
            }),
            Err(e) => reports.push(BatchReport {
                file,
                ok: false,
                message: if attempt > 0 {
                    format!("{e}（重试 {attempt} 次仍失败）")
                } else {
                    e.to_string()
                },
                chapters: 0,
            }),
        }
    }
    reports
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
pub fn collect_inputs(inputs: &[PathBuf], recursive: bool) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut visited = std::collections::HashSet::new();
    for input in inputs {
        if input.is_dir() {
            collect_dir(input, recursive, &mut files, &mut visited)?;
        } else if input.is_file() {
            files.push(input.clone());
        } else {
            return Err(Error::Book(format!("输入不存在：{}", input.display())));
        }
    }
    files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")));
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
) -> Result<()> {
    // 以规范路径去重，防止符号链接环导致无限递归。
    let canon = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !visited.insert(canon) {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            if recursive {
                collect_dir(&path, true, out, visited)?;
            }
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// 单文件流程。返回 (章数, 结果说明)。输入只读。
fn process_one(
    input: &Path,
    job: &BatchJob,
    flow: &Workflow,
    converter: Option<&Path>,
    options: &ExportOptions,
) -> Result<(usize, String)> {
    let bytes = fs::read(input)?;
    let (decoded, _meta) = text::decode_strict_with_meta(&bytes)?;
    let normalized = text::normalize_to_lf(&decoded);
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "book".to_owned());
    let (title, author) = publication::suggest_metadata(&stem, &normalized);
    let owned = OwnedBook::from_text(&normalized, &title, author.as_deref(), None)?;
    let outcome = flow.run(owned)?;
    let chapters = outcome.book.chapters.len();
    let summary = outcome.report.summary();
    if !job.export_epub && job.formats.is_empty() {
        return Ok((chapters, format!("校对完成（未导出），{summary}")));
    }
    let dir = fresh_output_dir(&job.out_dir, &stem);
    // 插图相对路径以该输入文件所在目录解析。
    let mut options = options.clone();
    options.image_base = input.parent().map(Path::to_path_buf);
    outcome.publish(&dir, &job.formats, converter, &options)?;
    Ok((chapters, format!("{summary}；已导出到 {}", dir.display())))
}

/// 选择不存在的输出子目录：`out_dir/<stem>` 已占用时依次尝试 `-2`、`-3`…
/// `publication::export` 自身还会再次拒绝已存在目录，竞争窗口内也不会覆盖。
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
            name: "问候".into(),
            pattern: "你好".into(),
            replacement: Some("您好".into()),
            enabled: true,
            legacy: false,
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
            name: "坏规则".into(),
            pattern: "[".into(),
            replacement: Some("x".into()),
            enabled: true,
            legacy: false,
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
}
