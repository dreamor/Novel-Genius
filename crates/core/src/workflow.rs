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
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::Write, path::Path, time::Duration};

/// 规则在当前书稿上的**实际执行命中数**（供卡片预览，与执行同口径）。
/// 内置结构预设按执行语义计数：删除空白行（预设 29）按 `trim().is_empty()` 计
/// 空白行（含不间断空格等正则未必列举的空白），而非正则原始匹配；空行整理
/// （预设 31）按可插入空行的非空章计。普通规则按全文（含标题）正则匹配计。
pub fn rule_execution_hits(book: &OwnedBook, entry: &RuleEntry) -> Result<usize> {
    for preset in builtin_presets().iter().filter(|p| matches!(p.id, 29 | 31)) {
        let expected = RuleEntry::from(preset.to_rule());
        if entry.pattern == expected.pattern
            && entry.replacement == expected.replacement
            && entry.legacy == expected.legacy
        {
            let n = if preset.id == 29 {
                book.chapters
                    .iter()
                    .map(|c| {
                        c.body
                            .split_inclusive('\n')
                            .filter(|l| l.trim().is_empty())
                            .count()
                    })
                    .sum()
            } else {
                book.chapters
                    .iter()
                    .filter(|c| !c.body.trim().is_empty())
                    .count()
            };
            return Ok(n);
        }
    }
    let rule = entry.to_rule().compile()?;
    Ok(rule.find_ranges(&book.to_text())?.len())
}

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
    /// NG-110：规则管线替换前后的受保护结构指纹差异数（提示不阻断）。
    pub structure_violations: usize,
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
    /// NG-110：规则管线替换前后的受保护结构指纹差异数（提示不阻断）。
    pub structure_violations: usize,
}

impl Report {
    pub fn summary(&self) -> String {
        let f = &self.formatting;
        let warnings: usize = self.after.issues.values().map(Vec::len).sum();
        let mut s = format!(
            "{} 章 · 标题规范化 {} 章 · 按章号重排：移动 {} 章 · 缩进 {} 段 · 续行 {} 处 · 正文替换 {} 处 · 非空白正文 {:+} 字 · 告警 {warnings}{}",
            self.after.chapters, f.titles, f.moved, f.indents, f.joined, self.corrections,
            self.after.body_chars - self.before.body_chars,
            if self.author_missing { " · 未识别作者" } else { "" }
        );
        // NG-110：结构完整性异常须在总摘要可见（fail-safe 提示）。
        if self.structure_violations > 0 {
            s.push_str(&format!(
                " · 图片/链接结构变化 {} 处",
                self.structure_violations
            ));
        }
        s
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
        // NG-054：仅按执行语义（表达式/替换/方言）识别内置预设并提升为结构操作，
        // 不依赖可编辑的展示名称——改名不改变行为/指纹/授权。
        for preset in builtin_presets().iter().filter(|p| matches!(p.id, 29 | 31)) {
            let expected = RuleEntry::from(preset.to_rule());
            for r in rules.rules.iter_mut().filter(|r| r.enabled) {
                if r.pattern == expected.pattern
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
            rule_stats.structure_violations = stats.structure_violations;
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
            // NG-131（三轮）：词对/拼音阶段承诺结构保持（alt 可转换、路径/URL/HTML
            // 不动）——阶段前后受保护结构指纹比对，替换文本拼出残缺语法（如把
            // `]` 换进图片描述）即计入 structure_violations 并在成书时阻断。
            let stage_before = crate::epub::structure_fingerprint(&c.body);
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
                if wrong.is_empty() || !c.body.contains(wrong.as_str()) {
                    continue;
                }
                // NG-040：词对替换保护图片路径/HTML/URL，只替换普通正文与 alt。
                let count = std::cell::Cell::new(0usize);
                c.body = crate::epub::transform_preserving_structure(&c.body, |s| {
                    count.set(count.get() + s.matches(wrong.as_str()).count());
                    s.replace(wrong.as_str(), right)
                });
                corrections += count.get();
            }
            // 拼音还原：仅用户确认词表整段命中，只动正文，先于简繁转换。
            if !self.pinyin_pairs.is_empty() {
                let pinyin_pairs = &self.pinyin_pairs;
                let count = std::cell::Cell::new(0usize);
                let restored = crate::epub::transform_preserving_structure(&c.body, |s| {
                    let (r, n) = crate::review::pinyin_restore(s, pinyin_pairs);
                    count.set(count.get() + n);
                    r
                });
                if count.get() != 0 {
                    c.body = restored;
                    corrections += count.get();
                }
            }
            // NG-131（三轮）：词对/拼音破坏结构（如 `甲→[甲]` 截断图片描述）计入。
            rule_stats.structure_violations +=
                crate::epub::structure_fingerprint(&c.body).diff_count(&stage_before);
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
            structure_violations: rule_stats.structure_violations,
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

/// NG-081：把损坏/不符的已有产物隔离为备份（改名而非删除），腾出原路径供
/// 重新制作，避免 persist_noclobber 的 File exists，也保留可疑文件供诊断。
fn quarantine(path: &Path) {
    if !path.is_file() {
        return;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut bak = path.as_os_str().to_owned();
    bak.push(format!(".corrupt-{secs}"));
    let _ = fs::rename(path, std::path::PathBuf::from(bak));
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

/// 转换并复查容器，返回**实际复查那份内容**的摘要（R12 P1-02：验证与摘要同份数据）。
/// Kindle 成品验证结果（R13 P1-01/NG-095）：内容摘要在临时文件阶段与容器复查绑定
/// 同份字节，并记录来源 EPUB 摘要。发布后仅一致性复查，不重新认定产物来源。
struct KindleArtifact {
    content_hash: u64,
    source_epub_hash: u64,
}

/// 从**已验证 EPUB 内存字节**转换并复查容器（R14/P0-02：每格式独立私有快照）。
/// 摘要取自临时阶段验证的字节；发布到正式路径后只做一致性复查（dest 内容须等于
/// 已验证字节），不依赖转换前后公开文件恰好相同，也不在成品目录留下共用工作快照。
fn convert_and_check(
    exe: &Path,
    epub_bytes: &[u8],
    dest: &Path,
    format: KindleFormat,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    source_epub_hash: u64,
) -> Result<KindleArtifact> {
    let (_info, temp_hash) = kindle::calibre::convert_epub_bytes(
        exe,
        epub_bytes,
        dest,
        format,
        cancel,
        kindle::calibre::DEFAULT_TIMEOUT,
    )?;
    // 发布后一致性复查：正式文件内容须与临时阶段验证的字节一致。
    let dest_bytes = fs::read(dest)?;
    if crate::batch::hash_bytes(&dest_bytes) != temp_hash {
        return Err(Error::Book("Kindle 发布后内容与验证不符".into()));
    }
    Ok(KindleArtifact {
        content_hash: temp_hash,
        source_epub_hash,
    })
}

/// 单本书的发布进度。失败重试复用同一输出目录：已完成的阶段不重做，
/// 只重跑失败阶段（如仅 AZW3 转换失败时，不重新读取、整理和打包整本书）。
#[derive(Default)]
pub struct PublishProgress {
    dir_created: bool,
    txt_checked: bool,
    pub epub_done: bool,
    pub formats_done: Vec<KindleFormat>,
    txt_roundtrip: Option<TxtRoundTrip>,
    warnings: Vec<String>,
    verified: BTreeMap<&'static str, &'static str>,
    /// NG-095：每个产物在**验证那一刻**绑定的内容摘要（文件名 → FNV-1a）。
    /// 发布结束前据此复查磁盘文件是否仍是验证过的那份；身份标记也由此写入，
    /// 绝不事后重读磁盘重新认证被替换的内容。
    verified_hashes: BTreeMap<String, u64>,
    /// R13/NG-095：Kindle 成品绑定的来源 EPUB 摘要（Kindle 文件名 → EPUB 摘要）。
    /// 恢复时据此核对 Kindle 是否由当前 EPUB 转换而来，上游变化则下游失效。
    kindle_sources: BTreeMap<String, u64>,
    /// R14/NG-074：EPUB 阶段实际读取的资源内容版本快照（插图/字体/封面）。
    /// 身份记录用此快照，而非发布结束后重读磁盘——避免把制作期间变化的资源
    /// 误记为成品实际使用的资源。
    resource_snapshot: BTreeMap<String, u64>,
    /// R14/NG-091：独立制作任务身份（每次制作唯一，独立于书籍输入路径/内容版本）。
    /// 首次发布生成并随会话持久化；恢复时与目录身份比对，不符则不接管另配新目录，
    /// 避免同一书稿的不同制作任务（不同方案/封面/版本）相互接管成品。
    publication_id: Option<u64>,
    /// PublicationContext 收敛：所属批次身份（批处理运行设置，单本制作为 None）。
    /// 随会话持久化并写入身份标记，仅作清单溯源。
    batch_id: Option<String>,
    /// PublicationContext 收敛：实际处理方案版本（生效配置指纹）。随会话持久化
    /// 并写入身份标记，仅作清单溯源。
    profile_version: Option<String>,
}

/// 可持久化的发布进度快照（P1-05 批处理断点续跑）：跨进程恢复阶段状态，
/// 续跑沿用同一输出目录，已完成的 TXT/EPUB/格式不重写。
/// `txt_roundtrip` 统计不持久化（恢复后报告中为 null，不影响产物）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PublishSnapshot {
    pub dir_created: bool,
    pub txt_checked: bool,
    pub epub_done: bool,
    pub formats_done: Vec<KindleFormat>,
    pub warnings: Vec<String>,
    pub verified: Vec<(String, String)>,
    /// NG-095：验证时绑定的产物内容摘要，跨进程续跑沿用（旧会话缺省为空）。
    #[serde(default)]
    pub verified_hashes: BTreeMap<String, u64>,
    /// R13：Kindle 来源 EPUB 摘要，跨进程续跑沿用（旧会话缺省为空）。
    #[serde(default)]
    pub kindle_sources: BTreeMap<String, u64>,
    /// R14：EPUB 阶段实际读取的资源内容版本快照，跨进程续跑沿用。
    #[serde(default)]
    pub resource_snapshot: BTreeMap<String, u64>,
    /// R14/NG-091：独立制作任务身份，跨进程续跑沿用（旧会话缺省 None）。
    #[serde(default)]
    pub publication_id: Option<u64>,
    /// PublicationContext：所属批次身份，跨进程续跑沿用（旧会话缺省 None）。
    #[serde(default)]
    pub batch_id: Option<String>,
    /// PublicationContext：实际处理方案版本，跨进程续跑沿用（旧会话缺省 None）。
    #[serde(default)]
    pub profile_version: Option<String>,
}

impl PublishProgress {
    /// R14/NG-091：制作任务身份（供批处理续跑预检读取会话/进行中状态）。
    pub fn publication_id(&self) -> Option<u64> {
        self.publication_id
    }

    /// NG-106（二轮）：恢复/续跑会话回填制作身份（如从成书身份标记读取）。
    /// 无身份的会话面对已有归属的目录会被门禁拒绝接管。
    pub fn set_publication_id(&mut self, pid: Option<u64>) {
        self.publication_id = pid;
    }

    /// PublicationContext：设置批次/方案版本身份（清单溯源，不参与归属门禁）。
    /// 续跑沿用会话已记录值（仅首次填入），避免重置制作所属批次/方案。
    pub fn set_publication_context(&mut self, batch_id: &str, profile_version: &str) {
        if self.batch_id.is_none() {
            self.batch_id = Some(batch_id.to_owned());
        }
        if self.profile_version.is_none() {
            self.profile_version = Some(profile_version.to_owned());
        }
    }

    /// 导出当前阶段进度供持久化。
    pub fn snapshot(&self) -> PublishSnapshot {
        PublishSnapshot {
            dir_created: self.dir_created,
            txt_checked: self.txt_checked,
            epub_done: self.epub_done,
            formats_done: self.formats_done.clone(),
            warnings: self.warnings.clone(),
            verified: self
                .verified
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            verified_hashes: self.verified_hashes.clone(),
            kindle_sources: self.kindle_sources.clone(),
            resource_snapshot: self.resource_snapshot.clone(),
            publication_id: self.publication_id,
            batch_id: self.batch_id.clone(),
            profile_version: self.profile_version.clone(),
        }
    }

    /// 从持久化快照恢复阶段进度。verified 键为静态字符串，
    /// 未知键丢弃（只影响报告展示，不影响阶段跳过）。
    pub fn restore(s: PublishSnapshot) -> Self {
        let mut verified = BTreeMap::new();
        for (k, v) in s.verified {
            let key: Option<&'static str> = match k.as_str() {
                "book.txt" => Some("book.txt"),
                "book.epub" => Some("book.epub"),
                other => match other {
                    "book.mobi" => Some("book.mobi"),
                    "book-legacy.mobi" => Some("book-legacy.mobi"),
                    "book.azw3" => Some("book.azw3"),
                    _ => None,
                },
            };
            let val: &'static str = match v.as_str() {
                "UTF-8 逐字节回读" => "UTF-8 逐字节回读",
                "元数据、目录、章节与段落回读" => "元数据、目录、章节与段落回读",
                "仅检查容器结构与版本" => "仅检查容器结构与版本",
                _ => continue,
            };
            if let Some(key) = key {
                verified.insert(key, val);
            }
        }
        Self {
            dir_created: s.dir_created,
            txt_checked: s.txt_checked,
            epub_done: s.epub_done,
            formats_done: s.formats_done,
            txt_roundtrip: None,
            warnings: s.warnings,
            verified,
            verified_hashes: s.verified_hashes,
            kindle_sources: s.kindle_sources,
            resource_snapshot: s.resource_snapshot,
            publication_id: s.publication_id,
            batch_id: s.batch_id,
            profile_version: s.profile_version,
        }
    }

    /// NG-095：取某产物在验证那一刻绑定的内容摘要（供 Done 续跑记录 EPUB 版本，
    /// 而非发布结束后重读磁盘——避免把制作期间被替换的内容认证为正确）。
    pub fn verified_hash(&self, name: &str) -> Option<u64> {
        self.verified_hashes.get(name).copied()
    }

    /// R14/P1-04：统一失效一个 Kindle 产物——同时清除完成状态、验证记录、内容摘要、
    /// 来源版本，避免分散清除遗漏报告中的已验证记录。
    fn invalidate_kindle(&mut self, format: KindleFormat) {
        let name = crate::publication::filename(format);
        self.formats_done.retain(|x| *x != format);
        self.verified.remove(name);
        self.verified_hashes.remove(name);
        self.kindle_sources.remove(name);
    }

    /// NG-063/066/073：恢复时按磁盘实际产物校验已完成阶段——文件缺失的阶段失效；
    /// 文件存在且可读的阶段接管为已完成（输入版本已在续跑前校验，产物属当前版本），
    /// 避免「EPUB 已发布但进度未保存」时重写触发 File exists。适用于所有恢复状态。
    pub fn prune_missing_artifacts(
        &mut self,
        dir: &Path,
        formats: &[KindleFormat],
        export_epub: bool,
    ) {
        if !dir.is_dir() {
            *self = Self::default();
            return;
        }
        self.dir_created = true;
        let exporting = export_epub || !formats.is_empty();
        if !exporting {
            return;
        }
        self.txt_checked = dir.join("book.txt").is_file();
        if !self.txt_checked {
            self.verified.remove("book.txt");
        }
        // EPUB 存在且 ZIP 可读才接管；损坏/截断则失效重做。
        let epub_path = dir.join("book.epub");
        let epub_ok = epub_path.is_file()
            && std::fs::File::open(&epub_path)
                .ok()
                .and_then(|f| zip::ZipArchive::new(f).ok())
                .is_some();
        self.epub_done = epub_ok;
        if !epub_ok {
            self.verified.remove("book.epub");
            self.formats_done.clear();
        }
        self.formats_done
            .retain(|f| dir.join(crate::publication::filename(*f)).is_file());
    }
}

impl Outcome {
    /// NG-090/091/092/093/095：恢复时按**目录归属 + 当前书稿内容**验证磁盘产物，
    /// 统一所有恢复状态（Pending/Running/Failed/Cancelled/Done）。返回是否可沿用
    /// 该目录：`true`=全新或归属确认（继续发布），`false`=归属不符/来源不明
    /// （调用方须另配新目录，本函数不修改其中任何文件）。
    ///
    /// 归属判定：
    /// - 目录不存在 → 全新，重置进度，`true`；
    /// - 无本工具输出标记 → 可能属用户/其他程序，不接管，`false`（NG-093）；
    /// - 身份标记存在但 book_id/输入版本不符 → 他书/他版本目录，绝不修改，`false`；
    /// - 身份标记缺失（历史产物）→ 仅当全部已有产物都与当前书稿一致才接管，
    ///   否则不修改、`false`。
    ///
    /// 归属确认后逐产物核对：TXT 逐字一致、EPUB 经 `verify::epub` 内容回读才接管；
    /// EPUB 失效则依赖它的 Kindle 全部失效并隔离（NG-092）；Kindle 仅在 EPUB 已
    /// 验证为当前书稿后接管，且身份标记记录了摘要时磁盘内容须一致。隔离（改名
    /// 备份）而非删除，既不覆盖不确定来源文件，也避免 File exists。
    #[allow(clippy::too_many_arguments)]
    pub fn reconcile_progress(
        &self,
        progress: &mut PublishProgress,
        dir: &Path,
        formats: &[KindleFormat],
        export_epub: bool,
        options: &ExportOptions,
        book_id: &str,
        input_hash: u64,
    ) -> bool {
        if !dir.is_dir() {
            *progress = PublishProgress::default();
            return true;
        }
        // NG-091/统一恢复门禁：与 Done 共用 identity_gate（输出标记 + 完整身份 +
        // 书籍/输入版本 + 制作任务身份）。无完整身份的历史目录无法证明归属 →
        // 不接管/不隔离/不改写，另配新目录；任务身份不符（同书稿另一次制作，含
        // 仅完成 TXT 的部分任务）同样拒绝。
        // NG-155/156（五轮/P0）：LegacyVerified（旧版兼容+内容一致）**拒绝可写
        // 恢复**——内容一致只证明两个任务制作过相同成品，不证明归属；任何需要
        // 写目录的流程（隔离/改写/重做/补格式）都另配新目录，旧版目录只允许
        // Done 完整验证后的只读复用（done_artifacts_bound）。
        let identity = match crate::batch::identity_gate(
            dir,
            book_id,
            input_hash,
            progress.publication_id,
            progress.verified_hashes.get("book.epub").copied(),
        ) {
            Some(crate::batch::ResumeGate::Owned(id)) => Some(id),
            Some(crate::batch::ResumeGate::LegacyVerified(_)) => {
                *progress = PublishProgress::default();
                return false;
            }
            None => {
                *progress = PublishProgress::default();
                return false;
            }
        };
        // 接管成功时沿用目录的任务身份（旧会话无身份时继承，避免身份重写丢失）。
        if progress.publication_id.is_none() {
            progress.publication_id = identity.as_ref().and_then(|id| id.publication_id);
        }
        // R13/P1-02：恢复会话记录的 EPUB 摘要与目录身份不一致→目录不属于本会话
        // （如同输入另一次制作换了封面），不接管，另配新目录，避免认可他次成品。
        if let Some(session_epub) = progress.verified_hashes.get("book.epub").copied() {
            if let Some(id) = &identity {
                if let Some(&dir_epub) = id.files.get("book.epub") {
                    if session_epub != dir_epub {
                        *progress = PublishProgress::default();
                        return false;
                    }
                }
            }
        }
        // 归属确认（身份相符或历史内容一致）。按当前书稿逐产物核对并接管。
        progress.dir_created = true;
        if !export_epub && formats.is_empty() {
            return true;
        }
        // TXT：内容与当前书稿一致才接管，否则隔离重做。接管时绑定验证内容摘要。
        let expected_txt = self.book.to_text();
        let txt_path = dir.join("book.txt");
        let txt_ok = fs::read_to_string(&txt_path)
            .map(|s| s == expected_txt)
            .unwrap_or(false);
        progress.txt_checked = txt_ok;
        if txt_ok {
            progress.verified_hashes.insert(
                "book.txt".to_owned(),
                crate::batch::hash_bytes(expected_txt.as_bytes()),
            );
        } else {
            quarantine(&txt_path);
            progress.verified.remove("book.txt");
            progress.verified_hashes.remove("book.txt");
        }
        // EPUB：先比历史摘要再结构回读（R12 P1-01）。有历史 EPUB 摘要时，磁盘内容
        // 摘要须与之一致——结构回读通过但封面/插图/CSS 已变（正文相同）须拒绝，不得
        // 仅凭结构验证就覆盖可信摘要。无历史摘要时以结构回读为准。损坏/不符/缺失则
        // 失效，依赖它的 Kindle 一并失效并隔离（NG-092）。
        let epub_path = dir.join("book.epub");
        let historical_epub_hash = identity
            .as_ref()
            .and_then(|id| id.files.get("book.epub"))
            .copied();
        let epub_hash_matches =
            historical_epub_hash.is_none_or(|h| crate::batch::content_hash(&epub_path) == Some(h));
        let verified_epub = if epub_path.is_file() && epub_hash_matches {
            verify::epub(&epub_path, &self.book, options).ok()
        } else {
            None
        };
        if let Some(h) = verified_epub {
            progress.epub_done = true;
            progress
                .verified_hashes
                .insert("book.epub".to_owned(), historical_epub_hash.unwrap_or(h));
        } else {
            if epub_path.is_file() {
                quarantine(&epub_path);
            }
            progress.epub_done = false;
            progress.formats_done.clear();
            progress.verified.remove("book.epub");
            progress.verified_hashes.remove("book.epub");
            for &f in formats {
                let p = dir.join(crate::publication::filename(f));
                if p.is_file() {
                    quarantine(&p);
                }
                progress.invalidate_kindle(f);
            }
        }
        // R14/NG-074：资源内容版本变化（同名图片换内容/字体重装/封面更换，含空→
        // 非空）→ EPUB 及依赖它的 Kindle 失效重做。None=旧版无清单跳过；Some=比较。
        if progress.epub_done {
            if let Some(id) = &identity {
                if let Some(recorded) = &id.resources {
                    if crate::epub::resource_manifest(&self.book, options) != *recorded {
                        quarantine(&epub_path);
                        progress.epub_done = false;
                        progress.formats_done.clear();
                        progress.verified.remove("book.epub");
                        progress.verified_hashes.remove("book.epub");
                        progress.resource_snapshot.clear();
                        for &f in formats {
                            let p = dir.join(crate::publication::filename(f));
                            if p.is_file() {
                                quarantine(&p);
                            }
                            progress.invalidate_kindle(f);
                        }
                    } else {
                        // 资源一致：沿用身份记录的资源快照（供身份重写）。
                        progress.resource_snapshot = recorded.clone();
                    }
                }
            }
        }
        // Kindle：仅在 EPUB 已验证为当前书稿后接管（NG-092 依赖）。逐格式容器
        // 有效且版本相符；身份标记记录了该产物摘要时，磁盘内容须一致（防他书
        // 同格式容器混入）。
        if progress.epub_done {
            for &f in formats {
                let name = crate::publication::filename(f);
                let p = dir.join(name);
                let container_ok = p.is_file()
                    && fs::read(&p)
                        .ok()
                        .and_then(|b| crate::kindle::inspect(&b).ok())
                        .map(|i| i.format == f)
                        .unwrap_or(false);
                let recorded = identity.as_ref().and_then(|id| id.files.get(name)).copied();
                let hash_ok = match recorded {
                    Some(h) => crate::batch::content_hash(&p) == Some(h),
                    // NG-092：身份标记未记录该 Kindle 摘要 → 无法证明属于当前书稿，
                    // 保守拒绝（容器正确只证明是 AZW3，不证明是本书的 AZW3）。
                    None => false,
                };
                // R13/NG-095：Kindle 来源 EPUB 须等于当前已验证 EPUB；上游 EPUB
                // 变化则依赖它的 Kindle 失效。旧标记无来源记录时以内容摘要为准。
                let current_epub = progress.verified_hashes.get("book.epub").copied();
                let recorded_source = identity
                    .as_ref()
                    .and_then(|id| id.sources.get(name))
                    .copied();
                let source_ok = match recorded_source {
                    Some(src) => current_epub == Some(src),
                    None => true,
                };
                if container_ok && hash_ok && source_ok {
                    if !progress.formats_done.contains(&f) {
                        progress.formats_done.push(f);
                    }
                    if let Some(h) = recorded {
                        progress.verified_hashes.insert(name.to_owned(), h);
                    }
                    if let Some(src) = recorded_source {
                        progress.kindle_sources.insert(name.to_owned(), src);
                    }
                } else {
                    progress.invalidate_kindle(f);
                    if p.is_file() {
                        quarantine(&p);
                    }
                }
            }
        }
        true
    }

    /// 独占新目录。转换失败也保留已发布文件并记录失败，不能将部分结果报告为成功。
    pub fn publish(
        &self,
        dir: &Path,
        formats: &[KindleFormat],
        converter: Option<&Path>,
        options: &ExportOptions,
    ) -> Result<()> {
        self.publish_staged(
            dir,
            formats,
            converter,
            options,
            &mut PublishProgress::default(),
            None,
            None,
            None,
        )
    }

    /// 与 [`Outcome::publish`] 相同，但按 `progress` 跳过已完成阶段：
    /// 首次调用独占创建目录；重试沿用同一目录，TXT/EPUB 已发布则不重写，
    /// 已转换成功的格式不再转换。每次尝试结束都覆盖更新 report.json。
    /// `cancel` 置位后终止当前外部转换并保留已发布产物。
    /// `identity` 为 `Some((book_id, input_hash))` 时，按已验证阶段把各产物内容
    /// 摘要写入成书身份标记（NG-090/091），供恢复时绑定内容与核对归属。
    #[allow(clippy::too_many_arguments)]
    pub fn publish_staged(
        &self,
        dir: &Path,
        formats: &[KindleFormat],
        converter: Option<&Path>,
        options: &ExportOptions,
        progress: &mut PublishProgress,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        on_stage: Option<&dyn Fn(&PublishSnapshot)>,
        identity: Option<(&str, u64)>,
    ) -> Result<()> {
        // NG-110（二轮）：结构完整性校验失败即**拒绝成书**——替换破坏了图片/链接
        // 结构的结果不得写成正式成品（桌面预览面板早已提示；CLI/批处理以
        // 非零退出拒绝）。用户确需结构性替换时修正规则后重跑。
        if self.report.structure_violations > 0 {
            return Err(Error::Book(format!(
                "结构校验未通过：图片/链接结构变化 {} 处，已拒绝成书；请修正规则后重试（详见报告）",
                self.report.structure_violations
            )));
        }
        // 续跑时输出目录可能已被用户删除：整体重置进度，重新发布。
        if progress.dir_created && !dir.is_dir() {
            *progress = PublishProgress::default();
        }
        if !progress.dir_created {
            if let Some(parent) = dir.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::create_dir(dir)?;
            progress.dir_created = true;
            // 输出标记：批处理递归扫描据此跳过历史产物目录（P1-06）。
            let _ = crate::batch::mark_output_dir(dir);
            // R14/NG-091：首次创建输出目录即分配独立制作任务身份（独立于书籍
            // 输入路径/内容版本），随会话持久化；恢复时与目录身份比对，不符则
            // 不接管另配新目录，避免同一书稿不同制作任务相互改写成品。
            if progress.publication_id.is_none() {
                use std::hash::{BuildHasher, Hasher};
                progress.publication_id = Some(
                    std::collections::hash_map::RandomState::new()
                        .build_hasher()
                        .finish(),
                );
            }
        }
        // 字体内嵌信息（源/子集字节数）：仅本次实际执行 EPUB 阶段时可得，
        // 供 report.json 的 fonts 字段；续跑沿用既有成品时无值（同 txt_roundtrip）。
        let mut font_embed: Option<crate::publication::FontEmbedInfo> = None;
        let mut result = (|| -> Result<()> {
            if !progress.txt_checked {
                let txt = self.book.to_text();
                let path = dir.join("book.txt");
                write_new(&path, txt.as_bytes())?;
                let read = fs::read_to_string(&path)?;
                if read != txt {
                    return Err(Error::Book("TXT 回读内容不符".into()));
                }
                drop(txt);
                progress.verified.insert("book.txt", "UTF-8 逐字节回读");
                // NG-095：绑定本次回读验证的内容摘要（非发布结束后重读磁盘）。
                progress.verified_hashes.insert(
                    "book.txt".to_owned(),
                    crate::batch::hash_bytes(read.as_bytes()),
                );
                let check = check_txt(&self.book, &read);
                if !check.boundaries_match {
                    progress.warnings.push(format!(
                        "TXT 默认分章（{} 章）未还原已确认的标题与正文边界（{} 章），电子书仍沿用已确认结构。",
                        check.default_chapters, self.book.chapters.len()
                    ));
                }
                progress.txt_roundtrip = Some(check);
                if !formats.is_empty() {
                    if self.report.author_missing {
                        progress.warnings.push(
                            "未填写作者，Kindle 可能显示 Unknown。可用 --author 指定署名。".into(),
                        );
                    }
                    let zero_width = read.matches('\u{200b}').count();
                    if zero_width > 0 {
                        progress.warnings.push(format!(
                            "原文含 {zero_width} 个 U+200B 零宽空格，Kindle 转换或回读时可能丢失。"
                        ));
                    }
                }
                drop(read);
                for warning in &progress.warnings {
                    eprintln!("注意：{warning}");
                }
                progress.txt_checked = true;
                if let Some(cb) = on_stage {
                    cb(&progress.snapshot());
                }
            }

            // 只有 EPUB 回读通过才交给 Calibre；每种格式生成后立即独立复查。
            if !progress.epub_done {
                // NG-126（二轮）：资源快照与打包字节同源——write_outputs 返回
                // 由实际写入 EPUB 的插图集合构建的清单，不再发布后重读磁盘。
                let written =
                    publication::write_outputs(&self.book.as_book(), dir, &[], None, options)?;
                font_embed = written.font;
                let resources = written.resources;
                let epub = dir.join("book.epub");
                // NG-095/P1-02：一次读取，验证与摘要同份数据。
                let bytes = fs::read(&epub)?;
                let h = verify::epub_bytes(&bytes, &self.book, options)?;
                progress
                    .verified
                    .insert("book.epub", "元数据、目录、章节与段落回读");
                progress.verified_hashes.insert("book.epub".to_owned(), h);
                // R14/NG-074：在 EPUB 阶段（资源实际读取时）绑定资源内容版本快照，
                // 身份记录用此快照，而非发布结束后重读磁盘——制作期间资源变化不会
                // 被误记为成品实际使用的资源。
                progress.resource_snapshot = resources;
                progress.epub_done = true;
                if let Some(cb) = on_stage {
                    cb(&progress.snapshot());
                }
            }
            let epub = dir.join("book.epub");
            let exe = kindle::calibre::executable(converter);
            let mut failures = Vec::new();
            if !formats.is_empty() {
                // 不可变转换输入（R13 P0-01 / R14 P0-02）：一次性读取已验证 EPUB
                // 字节到内存，校验等于已验证摘要；每个格式各自从这份内存字节建立
                // **独立私有**临时快照转换（快照不在公开输出目录、转换后即销毁），
                // 避免多格式共用工作快照在格式之间被替换/混用。
                let epub_hash = progress
                    .verified_hashes
                    .get("book.epub")
                    .copied()
                    .unwrap_or(0);
                let epub_bytes = fs::read(&epub)?;
                if crate::batch::hash_bytes(&epub_bytes) != epub_hash {
                    return Err(Error::Book("EPUB 与已验证内容不符，拒绝转换".into()));
                }
                for &format in formats {
                    if progress.formats_done.contains(&format) {
                        continue;
                    }
                    // 每格式转换前复查内存字节仍等于已验证摘要（输入不可变保证）。
                    if crate::batch::hash_bytes(&epub_bytes) != epub_hash {
                        return Err(Error::Book("EPUB 转换输入与已验证内容不符".into()));
                    }
                    let name = publication::filename(format);
                    match convert_and_check(
                        &exe,
                        &epub_bytes,
                        &dir.join(name),
                        format,
                        cancel,
                        epub_hash,
                    ) {
                        Ok(artifact) => {
                            progress.verified.insert(name, "仅检查容器结构与版本");
                            progress
                                .verified_hashes
                                .insert(name.to_owned(), artifact.content_hash);
                            // 绑定来源 EPUB 版本（R13/NG-095）。
                            progress
                                .kindle_sources
                                .insert(name.to_owned(), artifact.source_epub_hash);
                            progress.formats_done.push(format);
                            if let Some(cb) = on_stage {
                                cb(&progress.snapshot());
                            }
                        }
                        Err(e) => failures.push(format!("{name}：{e}")),
                    }
                }
            }
            if !failures.is_empty() {
                return Err(Error::Book(failures.join("；")));
            }
            Ok(())
        })();
        // NG-095：发布前复查磁盘产物仍与**验证时绑定**的摘要一致。制作期间（如
        // 耗时 Kindle 转换时）被用户/同步程序替换的文件判该阶段失效并报错，绝不
        // 重算一个摘要后直接认可被替换的内容。
        let mut tampered = Vec::new();
        for (name, &h) in &progress.verified_hashes {
            if crate::batch::content_hash(&dir.join(name)) != Some(h) {
                tampered.push(name.clone());
            }
        }
        if !tampered.is_empty() {
            // R12 P0-02：上游产物被替换→所有依赖它的下游产物一并失效、隔离、清除
            // 可信记录。Kindle 由 EPUB 转换而来：EPUB 被替换则本次 Kindle 基于错误
            // EPUB，绝不能保留其完成记录/摘要（否则续跑会复用错误 Kindle）。TXT 被
            // 替换则 EPUB+Kindle 一并失效。身份标记只记录仍有效的阶段。
            let txt_bad = tampered.iter().any(|n| n == "book.txt");
            let epub_bad = txt_bad || tampered.iter().any(|n| n == "book.epub");
            if epub_bad {
                progress.epub_done = false;
                progress.verified.remove("book.epub");
                progress.verified_hashes.remove("book.epub");
                quarantine(&dir.join("book.epub"));
                for &f in formats {
                    progress.invalidate_kindle(f);
                    quarantine(&dir.join(crate::publication::filename(f)));
                }
            }
            if txt_bad {
                progress.txt_checked = false;
                progress.verified.remove("book.txt");
                progress.verified_hashes.remove("book.txt");
                quarantine(&dir.join("book.txt"));
            }
            // 单独被替换的 Kindle（上游未变）：仅该格式失效隔离。
            for name in &tampered {
                if name == "book.txt" || name == "book.epub" {
                    continue;
                }
                if let Some(&f) = formats
                    .iter()
                    .find(|f| crate::publication::filename(**f) == name)
                {
                    progress.invalidate_kindle(f);
                }
                quarantine(&dir.join(name));
            }
            result = Err(Error::Book(format!(
                "产物在制作期间被修改，已判失效并隔离依赖产物：{}",
                tampered.join("、")
            )));
        }
        // NG-090/091/095：身份标记只记录验证那一刻绑定的摘要（verified_hashes，
        // 非事后重读磁盘），原子落盘；写入失败不再忽略——避免恢复退回弱校验。
        if let Some((book_id, input_hash)) = identity {
            let mut files = BTreeMap::new();
            if progress.txt_checked {
                if let Some(&h) = progress.verified_hashes.get("book.txt") {
                    files.insert("book.txt".to_owned(), h);
                }
            }
            if progress.epub_done {
                if let Some(&h) = progress.verified_hashes.get("book.epub") {
                    files.insert("book.epub".to_owned(), h);
                }
            }
            let mut sources = BTreeMap::new();
            for &f in formats {
                if progress.formats_done.contains(&f) {
                    let name = crate::publication::filename(f);
                    if let Some(&h) = progress.verified_hashes.get(name) {
                        files.insert(name.to_owned(), h);
                    }
                    if let Some(&src) = progress.kindle_sources.get(name) {
                        sources.insert(name.to_owned(), src);
                    }
                }
            }
            // R14/NG-074：记录 EPUB 阶段绑定的资源内容版本快照（非结束后重读磁盘），
            // 恢复/续跑据此判断资源变化须重做。
            let resources = progress.resource_snapshot.clone();
            if let Err(e) = crate::batch::write_publication_identity_full(
                dir,
                book_id,
                input_hash,
                &files,
                &sources,
                &resources,
                progress.publication_id,
                progress.batch_id.as_deref(),
                progress.profile_version.as_deref(),
            ) {
                let msg = format!("成书身份标记写入失败：{e}");
                result = match result {
                    Err(prev) => Err(Error::Book(format!("{prev}；{msg}"))),
                    Ok(()) => Err(Error::Book(msg)),
                };
            }
        }
        let images =
            crate::epub::collect_images(&self.book.as_book(), options.image_base.as_deref());
        // NG-010：embedded 只统计真正写进 EPUB 的图片；EPUB 未生成/未通过
        // 回读时为 0。readable 单独表示「资源当前可读」，不与嵌入结果混淆。
        // NG-114：embedded 口径改为「验证那一刻绑定的资源快照」（非事后重读
        // 磁盘）——制作期间/结束后资源被替换或删除不污染报告，与 verified_hashes
        // 同一哲学；快照为空（旧会话或未执行 EPUB 阶段）退回 0。
        let snap_images = progress
            .resource_snapshot
            .iter()
            .filter(|(k, _)| k.starts_with("image:"))
            .count();
        let readable = images.items.len();
        let image_report = serde_json::json!({
            "expected": readable + images.missing.len(),
            "readable": readable,
            "embedded": if progress.epub_done && !progress.resource_snapshot.is_empty() {
                snap_images
            } else {
                0
            },
            "missing": images.missing,
        });
        // NG-114：资源内容版本清单（引用路径 → FNV-1a 摘要；缺失图片以 0 标记）
        // 与成书身份标记同一份验证时快照，供成品核对与审计。
        let mut resources = progress.resource_snapshot.clone();
        for m in &images.missing {
            resources.entry(format!("image:{m}")).or_insert(0u64);
        }
        // 字体内嵌对齐 images 的口径：embedded 只在请求内嵌且 EPUB 实际生成时计 1；
        // subset_bytes 为本次实际写入 EPUB 的子集大小——续跑沿用既有成品、未重新执行
        // EPUB 阶段时为 null（同 txt_roundtrip 的恢复语义）；未请求内嵌时全 0。
        let font_report = match options.embed_font.as_ref() {
            None => serde_json::json!({
                "embedded": 0,
                "source_bytes": 0,
                "subset_bytes": 0,
            }),
            Some(src) => serde_json::json!({
                "embedded": usize::from(progress.epub_done),
                "source_bytes": src.len(),
                "subset_bytes": font_embed
                    .map_or(serde_json::Value::Null, |f| serde_json::json!(f.subset_bytes)),
            }),
        };
        let json = serde_json::json!({
            "summary": self.report.summary(), "processing": self.report,
            "verified": progress.verified, "ok": result.is_ok(),
            "txt_roundtrip": progress.txt_roundtrip, "warnings": progress.warnings,
            "images": image_report,
            "resources": resources,
            "fonts": font_report,
            "error": result.as_ref().err().map(ToString::to_string),
        });
        // 重试会多次写报告：同目录临时文件原子覆盖，不留半份 JSON。
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&serde_json::to_vec_pretty(&json).map_err(|e| Error::Book(e.to_string()))?)?;
        tmp.persist(dir.join("report.json")).map_err(|e| e.error)?;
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

    /// report.json 的 fonts 字段：未请求内嵌时 embedded=0、字节数为 0，
    /// 与 images 字段同源同构（NG-010 口径）。
    #[test]
    fn report_contains_fonts_section_without_embed() {
        let book = OwnedBook::from_text("第1章 起\n甲", "书", None, None).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        outcome
            .publish(&dir, &[], None, &ExportOptions::default())
            .unwrap();
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["ok"], true);
        assert_eq!(report["fonts"]["embedded"].as_u64(), Some(0));
        assert_eq!(report["fonts"]["source_bytes"].as_u64(), Some(0));
        assert_eq!(report["fonts"]["subset_bytes"].as_u64(), Some(0));
    }

    #[test]
    fn publish_rejects_missing_images_and_reports_embedded_counts() {
        use std::io::Read;
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("books");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("image.png"), b"png-bytes").unwrap();
        let book = OwnedBook::from_text("第1章\n![插图](image.png)\n", "书", None, None).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        // 错误基准目录（如项目另存后误用项目目录）：明确失败并列出缺失引用。
        let wrong = tmp.path().join("projects");
        fs::create_dir_all(&wrong).unwrap();
        let opts = ExportOptions {
            image_base: Some(wrong),
            ..ExportOptions::default()
        };
        let dir = tmp.path().join("out1");
        let err = outcome.publish(&dir, &[], None, &opts).unwrap_err();
        assert!(err.to_string().contains("image.png"), "{err}");
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["ok"], false);
        assert_eq!(report["images"]["expected"], 1);
        assert_eq!(report["images"]["embedded"], 0);
        assert_eq!(report["images"]["missing"][0], "image.png");
        assert!(!dir.join("book.epub").exists());
        // 正确基准目录：插图嵌入，预期/实际数量一致。
        let opts = ExportOptions {
            image_base: Some(src),
            ..ExportOptions::default()
        };
        let dir = tmp.path().join("out2");
        outcome.publish(&dir, &[], None, &opts).unwrap();
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["images"]["expected"], 1);
        assert_eq!(report["images"]["embedded"], 1);
        assert!(report["images"]["missing"].as_array().unwrap().is_empty());
        let file = fs::File::open(dir.join("book.epub")).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        let mut html = String::new();
        zip.by_name("OEBPS/chapter0.html")
            .unwrap()
            .read_to_string(&mut html)
            .unwrap();
        assert!(
            html.contains(r#"<img src="images/img0.png" alt="插图"/>"#),
            "{html}"
        );
    }

    /// NG-066：磁盘已有有效 EPUB 但进度未保存时，prune 接管为已完成，避免重写
    /// 触发 File exists；EPUB 缺失/损坏则失效。
    #[test]
    fn prune_adopts_existing_valid_epub() {
        let book = OwnedBook::from_text("第1章 起\n甲\n第2章 承\n乙\n", "书", None, None).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        outcome
            .publish(&dir, &[], None, &ExportOptions::default())
            .unwrap();
        // 进度未保存（epub_done=false），但磁盘已有有效 EPUB。
        let mut prog = PublishProgress::default();
        prog.prune_missing_artifacts(&dir, &[], true);
        assert!(prog.epub_done, "有效 EPUB 须接管为已完成");
        // 删除 EPUB → 失效。
        fs::remove_file(dir.join("book.epub")).unwrap();
        prog.prune_missing_artifacts(&dir, &[], true);
        assert!(!prog.epub_done, "EPUB 缺失须失效");
    }

    /// NG-010 回归：资源可读但 EPUB 未生成时，embedded 必须为 0。
    #[test]
    fn report_embedded_is_zero_when_epub_not_generated() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("books");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("image.png"), b"png-bytes").unwrap();
        let book = OwnedBook::from_text("第1章\n![插图](image.png)\n", "书", None, None).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let opts = ExportOptions {
            image_base: Some(src),
            ..ExportOptions::default()
        };
        // 预先占用 book.epub 路径（目录），使 EPUB 写入必然失败。
        let dir = tmp.path().join("out");
        fs::create_dir_all(dir.join("book.epub")).unwrap();
        let mut progress = PublishProgress {
            dir_created: true,
            ..PublishProgress::default()
        };
        let err = outcome
            .publish_staged(&dir, &[], None, &opts, &mut progress, None, None, None)
            .unwrap_err();
        assert!(!err.to_string().is_empty());
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["ok"], false);
        assert_eq!(report["images"]["readable"], 1);
        assert_eq!(report["images"]["embedded"], 0);
    }

    #[test]
    fn publish_staged_resumes_without_repeating_finished_stages() {
        let tmp = tempfile::tempdir().unwrap();
        let book = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let dir = tmp.path().join("out");
        let options = ExportOptions::default();
        let mut progress = PublishProgress::default();
        outcome
            .publish_staged(&dir, &[], None, &options, &mut progress, None, None, None)
            .unwrap();
        assert!(progress.epub_done);
        let epub_bytes = fs::read(dir.join("book.epub")).unwrap();
        let txt_mtime = fs::metadata(dir.join("book.txt"))
            .unwrap()
            .modified()
            .unwrap();
        // 转换阶段失败（转换器不存在）：沿用同一目录，TXT/EPUB 不重写。
        let missing = tmp.path().join("不存在-ebook-convert");
        let err = outcome
            .publish_staged(
                &dir,
                &[KindleFormat::Kf8],
                Some(&missing),
                &options,
                &mut progress,
                None,
                None,
                None,
            )
            .unwrap_err();
        assert!(err.to_string().contains("book.azw3"), "{err}");
        assert_eq!(fs::read(dir.join("book.epub")).unwrap(), epub_bytes);
        assert_eq!(
            fs::metadata(dir.join("book.txt"))
                .unwrap()
                .modified()
                .unwrap(),
            txt_mtime
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 4); // txt/epub/report/输出标记，转换临时文件已清理
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["ok"], false);
        // 失败阶段补齐后（此处去掉 Kindle 格式）同一进度可直接完成。
        outcome
            .publish_staged(&dir, &[], None, &options, &mut progress, None, None, None)
            .unwrap();
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["ok"], true);
    }

    /// NG-114：报告的 embedded/resources 口径为「验证那一刻绑定的资源快照」，
    /// 非事后重读磁盘——EPUB 验证完成后源图片被删除，报告仍如实记录已嵌入。
    #[test]
    fn report_reflects_verified_resource_snapshot_not_disk_end_state() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("res");
        fs::create_dir_all(&src).unwrap();
        let png: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x64, 0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92,
            0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        fs::write(src.join("p.png"), png).unwrap();
        let book = OwnedBook::from_text("第1章\n![插图](p.png)\n", "书", None, None).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let dir = tmp.path().join("out");
        let options = ExportOptions {
            image_base: Some(src.clone()),
            ..ExportOptions::default()
        };
        let mut progress = PublishProgress::default();
        // EPUB 验证完成后立刻删除源图片（模拟制作期间资源被删/被换）。
        let hook = |snap: &PublishSnapshot| {
            if snap.epub_done {
                fs::remove_file(src.join("p.png")).unwrap();
            }
        };
        outcome
            .publish_staged(
                &dir,
                &[],
                None,
                &options,
                &mut progress,
                None,
                Some(&hook),
                None,
            )
            .unwrap();
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
        // readable 反映当前磁盘（已删）；embedded 反映验证时刻（已嵌入 1 张）。
        assert_eq!(report["images"]["readable"], 0, "事后磁盘已删");
        assert_eq!(
            report["images"]["embedded"], 1,
            "embedded 须为验证时刻快照，不受事后磁盘变化影响"
        );
        let res = &report["resources"];
        assert!(
            res.get("image:p.png").and_then(|v| v.as_u64()).unwrap_or(0) != 0,
            "资源清单须记录验证时摘要：{res}"
        );
    }

    /// NG-126（二轮）：资源快照与 EPUB 实际嵌入字节一致——快照由打包时的
    /// 同一份插图集合构建（无写后重读窗口）；记录摘要 == EPUB 内图片字节摘要。
    #[test]
    fn resource_snapshot_matches_embedded_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("res");
        fs::create_dir_all(&src).unwrap();
        let png: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x64, 0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92,
            0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        fs::write(src.join("p.png"), png).unwrap();
        let book = OwnedBook::from_text("第1章\n![插图](p.png)\n", "书", None, None).unwrap();
        let outcome = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let dir = tmp.path().join("out");
        let options = ExportOptions {
            image_base: Some(src),
            ..ExportOptions::default()
        };
        let mut progress = PublishProgress::default();
        outcome
            .publish_staged(&dir, &[], None, &options, &mut progress, None, None, None)
            .unwrap();
        // 快照记录的摘要与 EPUB 内实际图片字节一致。
        let recorded = progress
            .resource_snapshot
            .get("image:p.png")
            .copied()
            .expect("快照须记录插图");
        let mut zip = zip::ZipArchive::new(fs::File::open(dir.join("book.epub")).unwrap()).unwrap();
        let mut bytes = Vec::new();
        use std::io::Read;
        zip.by_name("OEBPS/images/img0.png")
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(
            recorded,
            crate::batch::hash_bytes(&bytes),
            "资源快照须等于 EPUB 实际嵌入字节摘要"
        );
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

    /// 最小合法 KF8 容器（与 kindle 单元测试同布局），供恢复依赖/绑定测试混入。
    fn kf8_container() -> Vec<u8> {
        let mut h = vec![0u8; 16 + 264];
        h[16..20].copy_from_slice(b"MOBI");
        h[20..24].copy_from_slice(&264u32.to_be_bytes());
        h[36..40].copy_from_slice(&8u32.to_be_bytes());
        h[128..132].copy_from_slice(&0x40u32.to_be_bytes());
        h.extend_from_slice(b"EXTH");
        h.extend_from_slice(&24u32.to_be_bytes());
        h.extend_from_slice(&1u32.to_be_bytes());
        for field in [121u32, 12, u32::MAX] {
            h.extend_from_slice(&field.to_be_bytes());
        }
        let mut db = vec![0u8; 78 + 8 + 2];
        db[60..68].copy_from_slice(b"BOOKMOBI");
        db[76..78].copy_from_slice(&1u16.to_be_bytes());
        let start = db.len() as u32;
        db[78..82].copy_from_slice(&start.to_be_bytes());
        db.extend_from_slice(&h);
        db
    }

    fn outcome_of(text: &str, title: &str) -> Outcome {
        let book = OwnedBook::from_text(text, title, None, None).unwrap();
        Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap()
    }

    /// NG-091：身份标记属他书 → 返回 false 且目录原样（不接管、不修改）。
    #[test]
    fn reconcile_rejects_foreign_identity_without_modifying() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let opts = ExportOptions::default();
        let outcome_a = outcome_of("第1章\n甲书。\n", "甲");
        outcome_a
            .publish_staged(
                &dir,
                &[],
                None,
                &opts,
                &mut PublishProgress::default(),
                None,
                None,
                Some(("甲", 111)),
            )
            .unwrap();
        let txt_before = fs::read(dir.join("book.txt")).unwrap();
        let outcome_b = outcome_of("第1章\n乙书。\n", "乙");
        let mut prog = PublishProgress::default();
        let owned = outcome_b.reconcile_progress(&mut prog, &dir, &[], true, &opts, "乙", 222);
        assert!(!owned, "他书身份目录不得接管");
        assert_eq!(fs::read(dir.join("book.txt")).unwrap(), txt_before);
        assert!(!prog.epub_done);
    }

    /// NG-093：无输出标记的目录 → 返回 false（不接管，避免 File exists）。
    #[test]
    fn reconcile_rejects_unmarked_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let opts = ExportOptions::default();
        let outcome = outcome_of("第1章\n正文。\n", "书");
        outcome.publish(&dir, &[], None, &opts).unwrap();
        fs::remove_file(dir.join(crate::batch::OUTPUT_MARKER)).unwrap();
        let mut prog = PublishProgress::default();
        let owned = outcome.reconcile_progress(&mut prog, &dir, &[], true, &opts, "书", 0);
        assert!(!owned, "无标记目录不得接管");
    }

    /// NG-092（P0-03）：EPUB 被换成他书 → 失效，依赖它的 Kindle 即便容器有效
    /// 也一并失效隔离，绝不沿用他书 Kindle。
    #[test]
    fn reconcile_kindle_requires_verified_epub() {
        assert_eq!(
            crate::kindle::inspect(&kf8_container()).unwrap().format,
            KindleFormat::Kf8
        );
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let opts = ExportOptions::default();
        let outcome_b = outcome_of("第1章\n乙书。\n", "乙");
        outcome_b
            .publish_staged(
                &dir,
                &[],
                None,
                &opts,
                &mut PublishProgress::default(),
                None,
                None,
                Some(("乙", 222)),
            )
            .unwrap();
        // 混入他书 EPUB + 一个有效 KF8 容器。
        let outcome_a = outcome_of("第1章\n甲书。\n", "甲");
        let a_dir = tmp.path().join("a");
        outcome_a.publish(&a_dir, &[], None, &opts).unwrap();
        fs::copy(a_dir.join("book.epub"), dir.join("book.epub")).unwrap();
        fs::write(dir.join("book.azw3"), kf8_container()).unwrap();
        // NG-106（二轮）：续跑会话携带自己记录的制作身份（真实会话在发布时
        // 已写入 pid；无 pid 的会话面对有归属目录会被门禁拒绝）。
        let pid = crate::batch::publication_identity(&dir)
            .unwrap()
            .publication_id;
        let mut prog = PublishProgress {
            dir_created: true,
            txt_checked: true,
            epub_done: true,
            formats_done: vec![KindleFormat::Kf8],
            publication_id: pid,
            ..PublishProgress::default()
        };
        let owned = outcome_b.reconcile_progress(
            &mut prog,
            &dir,
            &[KindleFormat::Kf8],
            true,
            &opts,
            "乙",
            222,
        );
        assert!(owned, "目录归属乙书，可沿用");
        assert!(!prog.epub_done, "他书 EPUB 须失效");
        assert!(
            prog.formats_done.is_empty(),
            "EPUB 失效则依赖它的 Kindle 一并失效（NG-092）"
        );
        assert!(!dir.join("book.epub").exists(), "他书 EPUB 须隔离");
        assert!(!dir.join("book.azw3").exists(), "他书 Kindle 须隔离");
    }

    /// NG-090：Kindle 接管须内容摘要与身份标记一致——容器有效但摘要不符
    /// （他书同格式容器）不得接管。
    #[test]
    fn reconcile_kindle_binds_content_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let opts = ExportOptions::default();
        let outcome = outcome_of("第1章\n正文。\n", "书");
        outcome
            .publish_staged(
                &dir,
                &[],
                None,
                &opts,
                &mut PublishProgress::default(),
                None,
                None,
                Some(("书", 333)),
            )
            .unwrap();
        let kf8 = kf8_container();
        fs::write(dir.join("book.azw3"), &kf8).unwrap();
        let mut files = BTreeMap::new();
        for name in ["book.txt", "book.epub", "book.azw3"] {
            files.insert(
                name.to_owned(),
                crate::batch::content_hash(&dir.join(name)).unwrap(),
            );
        }
        crate::batch::write_publication_identity_full(
            &dir,
            "书",
            333,
            &files,
            &BTreeMap::new(),
            &BTreeMap::new(),
            Some(77),
            None,
            None,
        )
        .unwrap();
        // 摘要一致 → 接管。NG-155/156（五轮）：可写恢复须制作身份一致——
        // 旧版兼容（无制作身份）目录即使内容一致也只允许只读复用；
        // 本测试验证可写路径的 Kindle 摘要绑定，故用新版身份。
        let session_epub = files.get("book.epub").copied();
        let mut prog = PublishProgress {
            dir_created: true,
            publication_id: Some(77),
            verified_hashes: BTreeMap::from([("book.epub".to_owned(), session_epub.unwrap_or(0))]),
            ..PublishProgress::default()
        };
        let owned = outcome.reconcile_progress(
            &mut prog,
            &dir,
            &[KindleFormat::Kf8],
            true,
            &opts,
            "书",
            333,
        );
        assert!(owned && prog.epub_done);
        assert!(
            prog.formats_done.contains(&KindleFormat::Kf8),
            "摘要一致的 Kindle 须接管"
        );
        // 换成内容不同但仍合法的 KF8（摘要不符）→ 隔离不接管。
        let mut kf8_other = kf8_container();
        kf8_other.push(0);
        assert_eq!(
            crate::kindle::inspect(&kf8_other).unwrap().format,
            KindleFormat::Kf8
        );
        fs::write(dir.join("book.azw3"), &kf8_other).unwrap();
        // NG-129：第二轮续跑同样携带制作身份与已验证摘要（同会话语义）。
        let mut prog2 = PublishProgress {
            dir_created: true,
            publication_id: Some(77),
            verified_hashes: BTreeMap::from([("book.epub".to_owned(), session_epub.unwrap_or(0))]),
            ..PublishProgress::default()
        };
        outcome.reconcile_progress(
            &mut prog2,
            &dir,
            &[KindleFormat::Kf8],
            true,
            &opts,
            "书",
            333,
        );
        assert!(
            !prog2.formats_done.contains(&KindleFormat::Kf8),
            "摘要不符的 Kindle 不得接管"
        );
        assert!(!dir.join("book.azw3").exists(), "摘要不符的 Kindle 须隔离");
    }

    /// NG-092（P0-01）：身份未记录 Kindle 摘要（取消于转换前）时，容器有效的
    /// 他书 AZW3 不得被默认接管——无正向证据即保守拒绝并隔离。
    #[test]
    fn reconcile_kindle_without_recorded_hash_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let opts = ExportOptions::default();
        let outcome = outcome_of("第1章\n乙书。\n", "乙");
        // 仅制作 TXT/EPUB（Kindle 之前取消），身份只记录 txt/epub。
        outcome
            .publish_staged(
                &dir,
                &[],
                None,
                &opts,
                &mut PublishProgress::default(),
                None,
                None,
                Some(("乙", 222)),
            )
            .unwrap();
        let id = crate::batch::publication_identity(&dir).unwrap();
        assert!(
            !id.files.contains_key("book.azw3"),
            "前置：身份未记录 Kindle"
        );
        // 混入一个容器有效但来源不明的 KF8。
        fs::write(dir.join("book.azw3"), kf8_container()).unwrap();
        // NG-106（二轮）：续跑会话携带发布时记录的制作身份。
        let pid = crate::batch::publication_identity(&dir)
            .unwrap()
            .publication_id;
        let mut prog = PublishProgress {
            dir_created: true,
            publication_id: pid,
            ..PublishProgress::default()
        };
        let owned = outcome.reconcile_progress(
            &mut prog,
            &dir,
            &[KindleFormat::Kf8],
            true,
            &opts,
            "乙",
            222,
        );
        assert!(owned && prog.epub_done, "本书 TXT/EPUB 仍可沿用");
        assert!(
            !prog.formats_done.contains(&KindleFormat::Kf8),
            "无摘要记录的 Kindle 不得接管（NG-092）"
        );
        assert!(!dir.join("book.azw3").exists(), "来源不明的 Kindle 须隔离");
    }

    /// NG-091（P0-02）：仅有输出标记、无身份的历史目录不得接管/隔离/改写，
    /// 其中他书正常成品原样保留，另配新目录由调用方处理。
    #[test]
    fn reconcile_rejects_legacy_dir_without_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("legacy");
        fs::create_dir_all(&dir).unwrap();
        crate::batch::mark_output_dir(&dir).unwrap();
        let kf8 = kf8_container();
        fs::write(dir.join("book.azw3"), &kf8).unwrap(); // 他书正常成品
        let opts = ExportOptions::default();
        let outcome = outcome_of("第1章\n另一书。\n", "另");
        let mut prog = PublishProgress::default();
        let owned = outcome.reconcile_progress(
            &mut prog,
            &dir,
            &[KindleFormat::Kf8],
            true,
            &opts,
            "另",
            999,
        );
        assert!(!owned, "无身份历史目录不得接管");
        assert_eq!(
            fs::read(dir.join("book.azw3")).unwrap(),
            kf8,
            "他书正常成品不得被隔离/改写"
        );
        assert!(!dir.join("book.txt").exists(), "不得在来源不明目录生成产物");
        assert!(
            crate::batch::publication_identity(&dir).is_none(),
            "不得向来源不明目录写入身份标记"
        );
    }

    /// NG-095（P0-03）：EPUB 验证后 TXT 在制作期间被替换 → 发布判失效，
    /// 身份标记绑定的是验证时的原始内容摘要，绝不事后认证被替换的内容。
    #[test]
    fn publish_rejects_txt_tampered_after_verification() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let opts = ExportOptions::default();
        let outcome = outcome_of("第1章\n本书正文。\n", "书");
        let mut prog = PublishProgress::default();
        let tamper_dir = dir.clone();
        let cb = |snap: &PublishSnapshot| {
            // EPUB 验证完成后（相当于耗时 Kindle 转换期间）模拟 TXT 被替换。
            if snap.epub_done {
                let _ = fs::write(tamper_dir.join("book.txt"), "另一册书稿。");
            }
        };
        let res = outcome.publish_staged(
            &dir,
            &[],
            None,
            &opts,
            &mut prog,
            None,
            Some(&cb),
            Some(("书", 777)),
        );
        assert!(res.is_err(), "制作期间被替换的 TXT 须判失效");
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["ok"], false);
        let id = crate::batch::publication_identity(&dir).unwrap();
        assert_eq!(
            id.files.get("book.txt").copied(),
            prog.verified_hash("book.txt"),
            "身份摘要须等于验证时绑定的内容"
        );
        assert_ne!(
            id.files.get("book.txt").copied(),
            Some(crate::batch::hash_bytes("另一册书稿。".as_bytes())),
            "不得把被替换内容认证为正确"
        );
    }

    /// NG-095（P0-03）：EPUB 验证后在制作期间被替换 → 同样判失效，不事后认证。
    #[test]
    fn publish_rejects_epub_tampered_after_verification() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let opts = ExportOptions::default();
        let outcome = outcome_of("第1章\n本书正文。\n", "书");
        let mut prog = PublishProgress::default();
        let tamper_dir = dir.clone();
        let cb = |snap: &PublishSnapshot| {
            if snap.epub_done {
                let _ = fs::write(tamper_dir.join("book.epub"), b"not-the-verified-epub");
            }
        };
        let res = outcome.publish_staged(
            &dir,
            &[],
            None,
            &opts,
            &mut prog,
            None,
            Some(&cb),
            Some(("书", 888)),
        );
        assert!(res.is_err(), "制作期间被替换的 EPUB 须判失效");
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["ok"], false);
        // R12 P0-02：EPUB 阶段失效、被隔离，身份不得记录被替换的 EPUB 为可信。
        assert!(!prog.epub_done, "EPUB 阶段须失效");
        assert!(!dir.join("book.epub").exists(), "被替换 EPUB 须隔离");
        assert!(
            fs::read_dir(&dir).unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("book.epub.corrupt-")),
            "须有 EPUB 隔离备份"
        );
        let id = crate::batch::publication_identity(&dir).unwrap();
        assert!(
            !id.files.contains_key("book.epub"),
            "身份不得记录被替换 EPUB"
        );
    }

    /// NG-091（P0-02）：身份标记损坏视同无身份 → 不接管/不隔离/不改写来源不明目录。
    #[test]
    fn reconcile_rejects_corrupt_identity_without_modifying() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("legacy");
        fs::create_dir_all(&dir).unwrap();
        crate::batch::mark_output_dir(&dir).unwrap();
        let kf8 = kf8_container();
        fs::write(dir.join("book.azw3"), &kf8).unwrap();
        fs::write(dir.join(crate::batch::PUBLICATION_MARKER), "{损坏的身份").unwrap();
        let opts = ExportOptions::default();
        let outcome = outcome_of("第1章\n另一书。\n", "另");
        let mut prog = PublishProgress::default();
        let owned = outcome.reconcile_progress(
            &mut prog,
            &dir,
            &[KindleFormat::Kf8],
            true,
            &opts,
            "另",
            999,
        );
        assert!(!owned, "损坏身份视同无身份，不得接管");
        assert_eq!(
            fs::read(dir.join("book.azw3")).unwrap(),
            kf8,
            "他书正常成品不得被隔离/改写"
        );
        assert!(!dir.join("book.txt").exists(), "不得在来源不明目录生成产物");
    }

    /// R11：删除空白行卡片按执行语义计空白行（含不间断空格），而非正则原始匹配。
    #[test]
    fn rule_execution_hits_counts_nbsp_blank_line() {
        let preset = builtin_presets().iter().find(|p| p.id == 29).unwrap();
        let entry = RuleEntry::from(preset.to_rule());
        // 含不间断空格（U+00A0）的行：执行 trim().is_empty() 视为空白。
        let book = OwnedBook::from_text("第1章\n正文\n\u{00A0}\n甲\n", "书", None, None).unwrap();
        let exec = rule_execution_hits(&book, &entry).unwrap();
        assert!(exec >= 1, "不间断空格空白行须计入执行命中：{exec}");
        let regex = entry
            .to_rule()
            .compile()
            .unwrap()
            .find_ranges(&book.to_text())
            .unwrap()
            .len();
        assert!(
            exec >= regex,
            "执行命中须不少于正则原始匹配（exec={exec}, regex={regex}）"
        );
    }

    /// R13/NG-074：同名图片内容变化后恢复须使 EPUB 失效重做，不默认沿用旧图。
    #[test]
    fn reconcile_invalidates_epub_when_image_content_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("res");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("p.png"), b"image-A").unwrap();
        let book = OwnedBook::from_text("第1章\n![图](p.png)\n", "书", None, None).unwrap();
        let out = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let opts = ExportOptions {
            image_base: Some(src.clone()),
            ..ExportOptions::default()
        };
        let dir = tmp.path().join("out");
        let mut prog = PublishProgress::default();
        out.publish_staged(
            &dir,
            &[],
            None,
            &opts,
            &mut prog,
            None,
            None,
            Some(("书", 1)),
        )
        .unwrap();
        // 同名图片换内容。
        fs::write(src.join("p.png"), b"image-B-different").unwrap();
        let mut prog2 = PublishProgress::default();
        out.reconcile_progress(&mut prog2, &dir, &[], true, &opts, "书", 1);
        assert!(!prog2.epub_done, "图片内容变化须使 EPUB 失效重做");
    }

    /// R14/P0-03：资源版本绑定 EPUB 阶段实际读取的字节，而非结束后重读磁盘。
    #[test]
    fn resource_snapshot_binds_epub_stage_not_final_reread() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("res");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("p.png"), b"image-A").unwrap();
        let book = OwnedBook::from_text("第1章\n![图](p.png)\n", "书", None, None).unwrap();
        let out = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let opts = ExportOptions {
            image_base: Some(src.clone()),
            ..ExportOptions::default()
        };
        let dir = tmp.path().join("out");
        let src_clone = src.clone();
        let cb = |snap: &PublishSnapshot| {
            if snap.epub_done {
                // EPUB 阶段后把源图片换成 B（模拟制作期间资源变化）。
                fs::write(src_clone.join("p.png"), b"image-B").unwrap();
            }
        };
        let mut prog = PublishProgress::default();
        out.publish_staged(
            &dir,
            &[],
            None,
            &opts,
            &mut prog,
            None,
            Some(&cb),
            Some(("书", 1)),
        )
        .unwrap();
        let id = crate::batch::publication_identity(&dir).unwrap();
        let recorded = id.resources.expect("新版须有资源清单");
        assert_eq!(
            recorded.get("image:p.png"),
            Some(&crate::batch::hash_bytes(b"image-A")),
            "身份须记录 EPUB 阶段实际使用的图片 A，而非结束后磁盘的 B"
        );
    }

    /// R14/P1-02：空资源清单（确认无资源）新增封面须失效重做，区别于旧版无清单。
    #[test]
    fn reconcile_invalidates_when_resources_added_to_empty_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let book = OwnedBook::from_text("第1章\n正文。\n", "书", None, None).unwrap();
        let out = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(book)
            .unwrap();
        let dir = tmp.path().join("out");
        let mut prog = PublishProgress::default();
        out.publish_staged(
            &dir,
            &[],
            None,
            &ExportOptions::default(),
            &mut prog,
            None,
            None,
            Some(("书", 1)),
        )
        .unwrap();
        let id = crate::batch::publication_identity(&dir).unwrap();
        assert_eq!(
            id.resources,
            Some(BTreeMap::new()),
            "确认无资源应为 Some(空)"
        );
        // 新增图片封面续跑→须失效重做（空→非空）。
        let opts_cover = ExportOptions {
            cover: crate::epub::Cover::Image {
                bytes: vec![1, 2, 3],
                mime: "image/png".into(),
            },
            ..ExportOptions::default()
        };
        let mut prog2 = PublishProgress::default();
        out.reconcile_progress(&mut prog2, &dir, &[], true, &opts_cover, "书", 1);
        assert!(!prog2.epub_done, "空清单新增封面须失效重做");
    }

    /// R13/P1-02：恢复会话 EPUB 摘要与目录身份不一致→不接管（另配新目录）。
    #[test]
    fn reconcile_rejects_dir_when_session_epub_hash_differs() {
        let tmp = tempfile::tempdir().unwrap();
        let out = outcome_of("第1章\n正文。\n", "书");
        let opts = ExportOptions::default();
        let dir = tmp.path().join("out");
        let mut prog = PublishProgress::default();
        out.publish_staged(
            &dir,
            &[],
            None,
            &opts,
            &mut prog,
            None,
            None,
            Some(("书", 1)),
        )
        .unwrap();
        // 会话记录的 EPUB 摘要与目录身份不同（模拟另一次制作）。
        let mut session = PublishProgress::default();
        session
            .verified_hashes
            .insert("book.epub".to_owned(), 999_999);
        let owned = out.reconcile_progress(&mut session, &dir, &[], true, &opts, "书", 1);
        assert!(!owned, "会话与目录身份不一致须不接管");
    }

    /// R14/NG-091：同一书稿（book_id+input_hash 相同）的不同制作任务不得相互接管。
    /// 任务 A 完成制作取得独立任务身份；任务 B 会话持不同任务身份（即便仅完成
    /// TXT、无 EPUB 摘要可比），恢复时须拒绝接管 A 的目录且原样不改写。
    #[test]
    fn reconcile_rejects_other_publication_task_same_input() {
        let tmp = tempfile::tempdir().unwrap();
        let out = outcome_of("第1章\n正文。\n", "书");
        let opts = ExportOptions::default();
        let dir = tmp.path().join("out");
        let mut task_a = PublishProgress::default();
        out.publish_staged(
            &dir,
            &[],
            None,
            &opts,
            &mut task_a,
            None,
            None,
            Some(("书", 1)),
        )
        .unwrap();
        let pid_a = task_a.publication_id.expect("首次制作须分配独立任务身份");
        let id = crate::batch::publication_identity(&dir).unwrap();
        assert_eq!(id.publication_id, Some(pid_a), "目录身份须记录任务身份");
        let txt_before = fs::read(dir.join("book.txt")).unwrap();
        // 任务 B：同书稿同输入版本，但独立任务身份（另一次制作），仅完成 TXT。
        let mut task_b = PublishProgress {
            publication_id: Some(pid_a.wrapping_add(1)),
            txt_checked: true,
            ..Default::default()
        };
        let owned = out.reconcile_progress(&mut task_b, &dir, &[], true, &opts, "书", 1);
        assert!(!owned, "不同制作任务不得接管同书稿目录");
        assert_eq!(
            fs::read(dir.join("book.txt")).unwrap(),
            txt_before,
            "不得改写其他制作任务的成品"
        );
        // 同一任务身份恢复则可接管。
        let mut task_a_resume = PublishProgress {
            publication_id: Some(pid_a),
            ..Default::default()
        };
        let owned = out.reconcile_progress(&mut task_a_resume, &dir, &[], true, &opts, "书", 1);
        assert!(owned, "同一制作任务恢复须可接管");
    }
}
