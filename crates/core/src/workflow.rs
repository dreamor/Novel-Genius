//! 一次计算得到可预览、可提交、可发布的书籍快照。未启用的规则不参与执行。
use crate::{
    automation::{Changes, Plan},
    document,
    epub::ExportOptions,
    heading,
    kindle::{self, KindleFormat},
    model::OwnedBook,
    preset::builtin_presets,
    publication,
    rulelib::{RuleEntry, RuleLibrary},
    rules::Pipeline,
    verify, Error, Result,
};
use serde::Serialize;
use std::{collections::BTreeMap, fs, io::Write, path::Path, time::Duration};

pub struct Workflow {
    plan: Plan,
    pipeline: Option<Pipeline>,
    remove_blank: bool,
    pairs: Vec<(String, String)>,
    /// 用户确认的拼音→汉字词表（默认空）。仅整段命中才还原正文，先于简繁转换。
    pinyin_pairs: Vec<(String, String)>,
    pub delete_duplicates: bool,
    pub renumber: Option<(u64, bool)>,
}

#[derive(Serialize)]
pub struct Analysis {
    pub chapters: usize,
    pub headings: usize,
    pub empty: usize,
    pub body_chars: i64,
    // 仅记录一基章序，不在报告中写出正文、标题或规则样例。
    pub issues: BTreeMap<heading::IssueKind, Vec<usize>>,
    pub duplicate_groups: Vec<Vec<usize>>,
}

fn body_chars(book: &OwnedBook) -> i64 {
    book.chapters
        .iter()
        .flat_map(|c| c.body.chars())
        .filter(|c| !c.is_whitespace())
        .count() as i64
}

impl Analysis {
    pub fn new(book: &OwnedBook) -> Self {
        let mut issues: BTreeMap<heading::IssueKind, Vec<usize>> = BTreeMap::new();
        for issue in heading::analyze(book) {
            issues.entry(issue.kind).or_default().push(issue.index + 1);
        }
        let mut duplicate_groups = heading::duplicate_exact(book);
        for index in duplicate_groups.iter_mut().flatten() {
            *index += 1;
        }
        Self {
            chapters: book.chapters.len(),
            headings: book.chapters.iter().filter(|c| c.heading.is_some()).count(),
            empty: book
                .chapters
                .iter()
                .filter(|c| c.body.trim().is_empty())
                .count(),
            body_chars: body_chars(book),
            issues,
            duplicate_groups,
        }
    }
}

#[derive(Default, Serialize)]
pub struct RuleStats {
    pub literal_hits: usize,
    pub applied: usize,
    pub conflicts: usize,
    pub deletions: usize,
    pub highlights: usize,
    pub blank_lines_removed: usize,
}

#[derive(Serialize)]
pub struct Report {
    pub plan: Plan,
    pub rule_stats: RuleStats,
    pub before: Analysis,
    pub after: Analysis,
    pub author_missing: bool,
    pub rules: String,
    pub rules_delta: i64,
    pub corrections: usize,
    pub corrections_delta: i64,
    pub deleted: usize,
    pub deleted_delta: i64,
    pub formatting: Changes,
    pub other_delta: i64,
}

impl Report {
    pub fn summary(&self) -> String {
        let f = &self.formatting;
        let warnings: usize = self.after.issues.values().map(Vec::len).sum();
        format!(
            "{} 章 · 标题规范化 {} 章 · 按章号重排：移动 {} 章 · 缩进 {} 段 · 续行 {} 处 · 正文替换 {} 处 · 非空白正文 {:+} 字 · 告警 {warnings}{}",
            self.after.chapters, f.titles, f.moved, f.indents, f.joined, self.corrections,
            self.after.body_chars - self.before.body_chars,
            if self.author_missing { " · 未识别作者" } else { "" }
        )
    }

    /// 面向用户的分项处理报告（每类改动数量与字数变化 + 异常清单）。
    /// 只读描述，不含原文片段；供桌面结果面板与 CLI 报告呈现。
    pub fn detail_lines(&self) -> Vec<String> {
        let f = &self.formatting;
        let mut lines = vec![
            format!("章节识别　{} 章", self.after.chapters),
            format!("标题规范化　{} 章", f.titles),
            format!("按章号重排　移动 {} 章", f.moved),
            format!("统一正文缩进　{} 段", f.indents),
            format!("硬回车续行　{} 处", f.joined),
            format!(
                "正文替换　{} 处（{:+} 字）",
                self.corrections, self.corrections_delta
            ),
            format!("解码汉字实体　{} 处（{:+} 字）", f.decoded, f.entity_delta),
            format!("省略号规范　{} 处（{:+} 字）", f.ellipsis, f.ellipsis_delta),
            format!("破折号规范　{} 处（{:+} 字）", f.dash, f.dash_delta),
            format!("直引号转弯　{} 处", f.quotes),
            format!("屏蔽码还原　{} 处", f.masks),
            format!(
                "标点连击归一　{} 处（{:+} 字）",
                f.punct_runs, f.punct_runs_delta
            ),
            format!(
                "删除重复章　{} 章（{:+} 字）",
                self.deleted, self.deleted_delta
            ),
            format!(
                "非空白正文　{} → {}（{:+} 字）",
                self.before.body_chars,
                self.after.body_chars,
                self.after.body_chars - self.before.body_chars
            ),
        ];
        for (kind, idxs) in &self.after.issues {
            if !idxs.is_empty() {
                lines.push(format!("需注意　{} {} 处", kind.label(), idxs.len()));
            }
        }
        if self.author_missing {
            lines.push("需注意　未识别作者（Kindle 可能显示 Unknown）".into());
        }
        lines
    }
}

pub struct Outcome {
    pub book: OwnedBook,
    pub report: Report,
    pub examples: Vec<String>,
}

impl Workflow {
    pub fn new(plan: &Plan, library: &RuleLibrary, pairs: Vec<(String, String)>) -> Result<Self> {
        plan.validate()?;
        let mut plan = plan.clone();
        let mut rules = library.clone();
        let mut remove_blank = false;
        // 仅把定义完全相同的内置预设提升为结构操作，不能只按可编辑名称匹配。
        for preset in builtin_presets().iter().filter(|p| matches!(p.id, 29 | 31)) {
            let expected = RuleEntry::from(preset.to_rule());
            for r in rules.rules.iter_mut().filter(|r| r.enabled) {
                if r.name == expected.name
                    && r.pattern == expected.pattern
                    && r.replacement == expected.replacement
                    && r.legacy == expected.legacy
                {
                    r.enabled = false;
                    if preset.id == 29 {
                        remove_blank = true;
                    } else {
                        plan.blank_lines.get_or_insert(1);
                    }
                }
            }
        }
        let (pipe, errors) = rules.to_pipeline();
        if !errors.is_empty() {
            return Err(Error::Book(format!("规则编译失败：{}", errors.join("；"))));
        }
        let pipeline = (pipe.rules_len() > 0
            || (rules.literals_enabled && !rules.literals.is_empty()))
        .then_some(pipe);
        if pairs
            .iter()
            .any(|(a, b)| a.is_empty() || a.contains(['\r', '\n']) || b.contains(['\r', '\n']))
        {
            return Err(Error::Edit("词对不能为空匹配或跨行".into()));
        }
        Ok(Self {
            plan,
            pipeline,
            remove_blank,
            pairs,
            pinyin_pairs: Vec::new(),
            delete_duplicates: false,
            renumber: None,
        })
    }

    /// 附加用户确认的拼音→汉字词表（显式导入即授权）。仅整段命中才还原正文，
    /// 在字对替换之后、简繁转换之前执行；空词表为无操作。
    pub fn with_pinyin(mut self, pairs: Vec<(String, String)>) -> Self {
        self.pinyin_pairs = pairs;
        self
    }

    pub fn run(&self, mut book: OwnedBook) -> Result<Outcome> {
        if self
            .pinyin_pairs
            .iter()
            .any(|(a, b)| a.is_empty() || a.contains(['\r', '\n']) || b.contains(['\r', '\n']))
        {
            return Err(Error::Edit("拼音词对不能为空匹配或跨行".into()));
        }
        let before = Analysis::new(&book);
        let mut rules = String::new();
        let mut rule_stats = RuleStats::default();
        let mut examples = Vec::new();
        if let Some(pipe) = &self.pipeline {
            let text = book.to_text();
            let preview = pipe.preview_with_limits(&text, None, Some(Duration::from_secs(60)))?;
            rules = preview.summary();
            let stats = preview.stats();
            rule_stats.literal_hits = stats.literal_hits;
            rule_stats.applied = stats.applied;
            rule_stats.conflicts = stats.conflicts;
            rule_stats.deletions = stats.deletions;
            rule_stats.highlights = stats.highlights;
            examples = preview.examples(16);
            book = document::apply_stages(&book, &preview.stages())?;
        }
        let after_rules = if self.pipeline.is_some() {
            body_chars(&book)
        } else {
            before.body_chars
        };
        let mut corrections = 0;
        for c in &mut book.chapters {
            if self.remove_blank {
                c.body = c
                    .body
                    .split_inclusive('\n')
                    .filter(|line| {
                        let blank = line.trim().is_empty();
                        rule_stats.blank_lines_removed += usize::from(blank);
                        !blank
                    })
                    .collect();
            }
            for (wrong, right) in &self.pairs {
                let hits = c.body.matches(wrong).count();
                if hits != 0 {
                    c.body = c.body.replace(wrong, right);
                    corrections += hits;
                }
            }
            // 拼音还原：仅用户确认词表整段命中，只动正文，先于简繁转换。
            if !self.pinyin_pairs.is_empty() {
                let (restored, n) = crate::review::pinyin_restore(&c.body, &self.pinyin_pairs);
                if n != 0 {
                    c.body = restored;
                    corrections += n;
                }
            }
        }
        let after_pairs = if corrections > 0 {
            body_chars(&book)
        } else {
            after_rules
        };
        // 去重先于标题/标点规范化，避免仅格式相似的章节被视为逐字相同。
        let mut deleted = 0;
        if self.delete_duplicates {
            let mut remove: Vec<_> = heading::duplicate_exact(&book)
                .iter()
                .flat_map(|g| g.iter().skip(1).copied())
                .collect();
            deleted = remove.len();
            remove.sort_unstable();
            for i in remove.into_iter().rev() {
                book.chapters.remove(i);
            }
        }
        let after_delete = if deleted > 0 {
            body_chars(&book)
        } else {
            after_pairs
        };
        let formatting = self.plan.apply_counted(&mut book)?;
        if let Some((start, reset)) = self.renumber {
            heading::renumber(&mut book, start, reset)?;
        }
        let after = Analysis::new(&book);
        let report = Report {
            rules_delta: after_rules - before.body_chars,
            corrections_delta: after_pairs - after_rules,
            deleted_delta: after_delete - after_pairs,
            other_delta: after.body_chars
                - after_delete
                - formatting.entity_delta
                - formatting.ellipsis_delta
                - formatting.dash_delta
                + formatting.masks as i64,
            plan: self.plan.clone(),
            rule_stats,
            before,
            after,
            author_missing: book.author.as_deref().is_none_or(|a| a.trim().is_empty()),
            rules,
            corrections,
            deleted,
            formatting,
        };
        Ok(Outcome {
            book,
            report,
            examples,
        })
    }
}

/// 同目录暂存，不覆盖已存在的文件（包括指向输入的别名）。
pub fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    tmp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

#[derive(Serialize)]
struct TxtRoundTrip {
    default_chapters: usize,
    boundaries_match: bool,
    first_mismatch: Option<usize>,
}

/// 在已逐字节核对的 TXT 上只做诊断。分段长度和标题有无共同确定每个标题和正文起止位置。
fn check_txt(book: &OwnedBook, text: &str) -> TxtRoundTrip {
    let parsed = crate::chapter::split(text, &book.title, book.author.as_deref(), None);
    let chapters = parsed.as_ref().map_or(&[][..], |b| b.chapters.as_slice());
    let first_mismatch = book
        .chapters
        .iter()
        .zip(chapters)
        .position(|(a, b)| {
            a.heading.as_deref().map(str::len) != b.heading.map(str::len)
                || a.body.len() != b.body.len()
        })
        .or_else(|| {
            (book.chapters.len() != chapters.len()).then(|| book.chapters.len().min(chapters.len()))
        })
        .map(|i| i + 1);
    TxtRoundTrip {
        default_chapters: chapters.len(),
        boundaries_match: parsed.is_ok() && first_mismatch.is_none(),
        first_mismatch,
    }
}

fn convert_and_check(exe: &Path, epub: &Path, dest: &Path, format: KindleFormat) -> Result<()> {
    kindle::calibre::convert_epub(exe, epub, dest, format)?;
    let info =
        kindle::inspect(&fs::read(dest)?).map_err(|e| Error::Book(format!("容器复查失败：{e}")))?;
    if info.format != format {
        return Err(Error::Book("实际版本与请求不符".into()));
    }
    Ok(())
}

impl Outcome {
    /// 独占新目录。转换失败也保留已发布文件并记录失败，不能将部分结果报告为成功。
    pub fn publish(
        &self,
        dir: &Path,
        formats: &[KindleFormat],
        converter: Option<&Path>,
        options: &ExportOptions,
    ) -> Result<()> {
        if let Some(parent) = dir.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir(dir)?;
        let mut verified = BTreeMap::new();
        let mut warnings = Vec::new();
        let mut txt_roundtrip = None;
        let result = (|| -> Result<()> {
            let txt = self.book.to_text();
            let path = dir.join("book.txt");
            write_new(&path, txt.as_bytes())?;
            let read = fs::read_to_string(&path)?;
            if read != txt {
                return Err(Error::Book("TXT 回读内容不符".into()));
            }
            drop(txt);
            verified.insert("book.txt", "UTF-8 逐字节回读");
            let check = check_txt(&self.book, &read);
            if !check.boundaries_match {
                warnings.push(format!(
                    "TXT 默认分章（{} 章）未还原已确认的标题与正文边界（{} 章），电子书仍沿用已确认结构。",
                    check.default_chapters, self.book.chapters.len()
                ));
            }
            txt_roundtrip = Some(check);
            if !formats.is_empty() {
                if self.report.author_missing {
                    warnings.push(
                        "未填写作者，Kindle 可能显示 Unknown。可用 --author 指定署名。".into(),
                    );
                }
                let zero_width = read.matches('\u{200b}').count();
                if zero_width > 0 {
                    warnings.push(format!(
                        "原文含 {zero_width} 个 U+200B 零宽空格，Kindle 转换或回读时可能丢失。"
                    ));
                }
            }
            drop(read);
            for warning in &warnings {
                eprintln!("注意：{warning}");
            }

            // 只有 EPUB 回读通过才交给 Calibre；每种格式生成后立即独立复查。
            publication::write_outputs(&self.book.as_book(), dir, &[], None, options)?;
            let epub = dir.join("book.epub");
            verify::epub(&epub, &self.book, options)?;
            verified.insert("book.epub", "元数据、目录、章节与段落回读");
            let exe = kindle::calibre::executable(converter);
            let mut failures = Vec::new();
            for &format in formats {
                let name = publication::filename(format);
                match convert_and_check(&exe, &epub, &dir.join(name), format) {
                    Ok(()) => {
                        verified.insert(name, "仅检查容器结构与版本");
                    }
                    Err(e) => failures.push(format!("{name}：{e}")),
                }
            }
            if !failures.is_empty() {
                return Err(Error::Book(failures.join("；")));
            }
            Ok(())
        })();
        let json = serde_json::json!({
            "summary": self.report.summary(), "processing": self.report,
            "verified": verified, "ok": result.is_ok(),
            "txt_roundtrip": txt_roundtrip, "warnings": warnings,
            "error": result.as_ref().err().map(ToString::to_string),
        });
        write_new(
            &dir.join("report.json"),
            &serde_json::to_vec_pretty(&json).map_err(|e| Error::Book(e.to_string()))?,
        )?;
        result.map_err(|e| Error::Book(format!("{e}；部分产物及报告：{}", dir.display())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_chapter_counts_can_hide_different_boundaries() {
        let text = "第1章 起\n甲\n@私有标题\n第2章 承\n乙";
        let book = OwnedBook::from_text(text, "书", None, Some("^(第1章|@)")).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book.clone())
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        outcome
            .publish(&dir, &[], None, &ExportOptions::default())
            .unwrap();
        let raw = fs::read_to_string(dir.join("report.json")).unwrap();
        let report: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(report["ok"], true);
        assert_eq!(report["txt_roundtrip"]["default_chapters"], 2);
        assert_eq!(report["txt_roundtrip"]["boundaries_match"], false);
        assert!(report["warnings"][0].is_string());
        assert!(!raw.contains("私有标题"));
        assert_eq!(outcome.book, book);
        assert!(report["verified"]["book.epub"].is_string());
    }

    #[test]
    fn reports_effective_plan_and_rule_counts_without_examples() {
        let mut lib = RuleLibrary {
            literals: vec!["私有广告".into()],
            literals_enabled: true,
            ..Default::default()
        };
        for replacement in ["改", "新"] {
            let mut entry = RuleEntry::from(crate::rules::Rule::replace("词", "错", replacement));
            entry.enabled = true;
            lib.rules.push(entry);
        }
        let plan = Plan {
            reorder: true,
            ..Plan::default()
        };
        let text = "第2章 承\n私有广告错\n第1章 起\n私有正文";
        let book = OwnedBook::from_text(text, "书", None, None).unwrap();
        let outcome = Workflow::new(&plan, &lib, vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        outcome
            .publish(&dir, &[], None, &ExportOptions::default())
            .unwrap();
        let raw = fs::read_to_string(dir.join("report.json")).unwrap();
        let report: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(!raw.contains("私有"));
        assert_eq!(report["txt_roundtrip"]["boundaries_match"], true);
        assert_eq!(report["processing"]["plan"]["reorder"], true);
        let stats = &report["processing"]["rule_stats"];
        for key in ["literal_hits", "applied", "conflicts"] {
            assert_eq!(stats[key], 1);
        }
    }
}
