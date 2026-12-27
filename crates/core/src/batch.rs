//! 批量校对 + 导出：逐文件 读取 → 严格解码 → LF 归一 → 保守元数据建议 →
//! 分章 → 已授权规则（校验编辑边界）→ 按章排版 → 按选定样式导出到 `out_dir/<主名>/`。
//!
//! 输入只读，绝不写回；输出目录已存在时自动改用 `<主名>-2`、`<主名>-3`…
//! 的新子目录，不覆盖旧结果。单个文件失败只记入报告，不中断整批。
//! `formats` 为空且 `export_epub` 为 true 时只导出 EPUB，不依赖 Calibre。

use crate::{
    automation::Plan, document, epub::ExportOptions, kindle::KindleFormat, model::OwnedBook,
    publication, rulelib::RuleLibrary, rules::Pipeline, text, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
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
    mut progress: impl FnMut(usize, usize, &str),
) -> Vec<BatchReport> {
    let total = job.inputs.len();
    let mut reports = Vec::with_capacity(total);
    let (pipe, errors) = job.rules.to_pipeline();
    let pipeline = (pipe.rules_len() != 0
        || (job.rules.literals_enabled && !job.rules.literals.is_empty()))
    .then_some(pipe);
    let invalid = if errors.is_empty() {
        plan.validate().err().map(|e| e.to_string())
    } else {
        Some(format!("规则编译失败: {}", errors.join("; ")))
    };
    for (i, input) in job.inputs.iter().enumerate() {
        let file = input.display().to_string();
        progress(i, total, &file);
        if let Some(message) = &invalid {
            reports.push(BatchReport {
                file,
                ok: false,
                message: message.clone(),
                chapters: 0,
            });
            continue;
        }
        match process_one(input, job, pipeline.as_ref(), converter, plan, options) {
            Ok((chapters, message)) => reports.push(BatchReport {
                file,
                ok: true,
                message,
                chapters,
            }),
            Err(e) => reports.push(BatchReport {
                file,
                ok: false,
                message: e.to_string(),
                chapters: 0,
            }),
        }
    }
    reports
}

/// 单文件流程。返回 (章数, 结果说明)。输入只读。
fn process_one(
    input: &Path,
    job: &BatchJob,
    pipeline: Option<&Pipeline>,
    converter: Option<&Path>,
    plan: &Plan,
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
    let mut owned = OwnedBook::from_text(&normalized, &title, author.as_deref(), None)?;
    if let Some(pipe) = pipeline {
        // 坐标相对各阶段输入；与单本预览一样拒绝跨标题、正文或章节边界的编辑。
        let preview = pipe.preview(&normalized)?;
        owned = document::apply_stages(&owned, &preview.stages())?;
    }
    plan.apply(&mut owned)?;
    let chapters = owned.chapters.len();
    if !job.export_epub && job.formats.is_empty() {
        return Ok((chapters, format!("校对完成（未导出），{chapters} 章")));
    }
    let dir = fresh_output_dir(&job.out_dir, &stem);
    publication::export_with_options(&owned.as_book(), &dir, &job.formats, converter, options)?;
    Ok((chapters, format!("已导出到 {}", dir.display())))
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
}
