//! 先做字面删除，再并行扫描删除后的文本；两个阶段使用各自输入的 UTF-8 字节坐标。
//! 正则按加入顺序决定冲突胜者，最后按位置应用。另有逐规则重扫的 [`apply_sequential`]，
//! 两种模式语义不同，均不假定与外部软件等价。

use std::collections::{BTreeMap, HashMap};

use rayon::prelude::*;

use super::engine::{ByteRange, CompiledRule, Mode, RuleInput};
use super::literal::LiteralRemover;
use crate::diff::{edit::apply_edit_refs, Edit, UndoStack};
use crate::{Error, Result};

/// 除 `literal_hits` 外，统计均只计正则阶段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PipelineStats {
    pub literal_hits: usize,
    /// 仅计编辑候选，不含高亮。
    pub candidates: usize,
    pub applied: usize,
    pub conflicts: usize,
    /// 包括超过预览取样上限的全部只读命中。
    pub highlights: usize,
    /// 已接受的正则编辑中，实际替换结果为空的数量。
    pub deletions: usize,
    /// NG-040：因落在受保护结构（图片路径/URL/HTML）内而被跳过的编辑候选数
    /// （含字面删除与正则）。仅在启用结构保护时非零。
    pub protected_excluded: usize,
    /// NG-110：替换前后受保护结构指纹差异数（fail-safe 提示，不阻断）——
    /// 替换文本拼出残缺语法、删除吞掉标记等情况据此暴露。仅在启用结构
    /// 保护时非零。
    pub structure_violations: usize,
}

const MAX_HIGHLIGHTS: usize = 256;
const MAX_EXAMPLES: usize = 32;

/// 只读命中。坐标相对字面删除后的正则阶段输入，而非最终结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Highlight<'a> {
    pub index: usize,
    pub name: &'a str,
    pub range: ByteRange,
}

#[derive(Debug, Clone)]
pub struct PipelineResult {
    pub text: String,
    pub stats: PipelineStats,
}

/// 下标从 0 开始，分别对应字面串输入列表和正则加入顺序。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateSource<'a> {
    Literal {
        index: usize,
        pattern: &'a str,
    },
    Regex {
        index: usize,
        name: &'a str,
        mode: Mode,
    },
}

/// 依据实际匹配和渲染结果提示风险，不自动禁用规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CandidateRisks {
    pub single_char: bool,
    /// 同一来源在该阶段命中至少 100 次（正则含冲突候选）。
    pub high_frequency: bool,
    pub empty_replacement: bool,
    pub zero_width: bool,
}

#[derive(Debug)]
pub struct Candidate<'a> {
    pub source: CandidateSource<'a>,
    /// 字面编辑相对原文，正则编辑相对字面删除后的文本。
    pub edit: Edit,
    pub hits: usize,
    pub risks: CandidateRisks,
    /// 被拒时指向 `PipelinePreview::candidates()` 中与之冲突的胜者。
    pub conflict_with: Option<usize>,
    /// NG-040：因落在受保护结构（图片路径/URL/HTML）内而被跳过（不接受）。
    pub protected: bool,
}

impl<'a> Candidate<'a> {
    fn new(source: CandidateSource<'a>, edit: Edit, matched: &str, hits: usize) -> Self {
        let risks = CandidateRisks {
            single_char: matched.chars().take(2).count() == 1,
            high_frequency: hits >= 100,
            empty_replacement: edit.new.is_empty(),
            zero_width: matched.is_empty(),
        };
        Self {
            source,
            edit,
            hits,
            risks,
            conflict_with: None,
            protected: false,
        }
    }
}

/// 只读预览。借用原文以精确校验版本，不在撤销栈中保存全文。
#[derive(Debug)]
pub struct PipelinePreview<'a> {
    original: &'a str,
    result: PipelineResult,
    candidates: Vec<Candidate<'a>>,
    regex_order: Vec<usize>,
    highlights: Vec<Highlight<'a>>,
    examples: Vec<String>,
}

impl<'a> PipelinePreview<'a> {
    pub fn text(&self) -> &str {
        &self.result.text
    }

    pub fn stats(&self) -> PipelineStats {
        self.result.stats
    }

    /// 先列字面删除，再按规则优先级列全部正则候选（含冲突）。
    pub fn candidates(&self) -> &[Candidate<'a>] {
        &self.candidates
    }

    /// 按规则及匹配顺序保留前 256 个区间，总数见 `stats().highlights`。
    pub fn highlights(&self) -> &[Highlight<'a>] {
        &self.highlights
    }

    pub fn summary(&self) -> String {
        let s = self.stats();
        let mut summary = format!(
            "字面删除 {} 处，正则替换 {} 处，正则删除 {} 处，高亮 {} 处，冲突 {} 处",
            s.literal_hits,
            s.applied - s.deletions,
            s.deletions,
            s.highlights,
            s.conflicts
        );
        if s.protected_excluded > 0 {
            summary.push_str(&format!("，结构保护跳过 {} 处", s.protected_excluded));
        }
        if s.structure_violations > 0 {
            summary.push_str(&format!(
                "，结构校验：图片/链接结构变化 {} 处",
                s.structure_violations
            ));
        }
        if self.candidates.is_empty() || self.original == self.text() {
            summary.push_str("（正文无修改）");
        }
        summary
    }

    /// 交错展示字面编辑、正则候选及只读命中，最多 32 条。位置为各阶段 UTF-8 字节区间。
    pub fn examples(&self, limit: usize) -> Vec<String> {
        self.examples[..limit.min(self.examples.len())].to_vec()
    }

    /// 两组编辑依次回放，各自按该阶段输入坐标升序排列，空阶段也保留。
    pub fn stages(&self) -> Vec<Vec<Edit>> {
        let literals = self.candidates[..self.stats().literal_hits]
            .iter()
            .map(|c| c.edit.clone());
        let regex = self
            .regex_order
            .iter()
            .map(|&i| self.candidates[i].edit.clone());
        vec![literals.collect(), regex.collect()]
    }

    /// 显式确认：只回放预览选定的编辑，不重新扫描规则。过期或失败时栈不变。
    pub fn confirm_apply(&self, current: &str, stack: &mut UndoStack) -> Result<String> {
        if current != self.original {
            return Err(Error::Edit("预览已过期，请基于当前文本重新预览".into()));
        }
        if self.candidates.is_empty() {
            return Ok(current.to_owned());
        }
        stack.apply_stages(current, self.stages())
    }
}

// 在释放正则阶段输入前截取短样例，不为 UI 保留另一份全书或复制整个长匹配。
fn collect_examples(
    original: &str,
    subject: &str,
    literals: &[Candidate<'_>],
    regex: &[Candidate<'_>],
    highlights: &[Highlight<'_>],
) -> Vec<String> {
    fn clip(text: &str) -> String {
        let mut chars = text.chars();
        let mut short: String = chars.by_ref().take(24).collect();
        if chars.next().is_some() {
            short.push('…');
        }
        short.replace('\r', "\\r").replace('\n', "\\n")
    }

    let describe = |c: &Candidate<'_>| {
        let (start, end) = (c.edit.start, c.edit.end);
        let (input, label) = match c.source {
            CandidateSource::Literal { .. } => (original, "字面删除".to_owned()),
            CandidateSource::Regex { name, .. } => {
                let action = if c.edit.new.is_empty() {
                    "正则删除"
                } else {
                    "正则替换"
                };
                (subject, format!("{action}「{}」", clip(name)))
            }
        };
        let status = if c.conflict_with.is_some() {
            "（冲突未应用）"
        } else {
            ""
        };
        format!(
            "{label} {start}..{end}{status}：「{}」→「{}」",
            clip(&input[start..end]),
            clip(&c.edit.new)
        )
    };
    let mut literal = literals.iter().map(describe);
    let mut edits = regex.iter().map(describe);
    let mut hits = highlights.iter().map(|h| {
        let ByteRange { start, end } = h.range;
        format!(
            "高亮「{}」 {start}..{end}：「{}」",
            clip(h.name),
            clip(&subject[start..end])
        )
    });
    let mut examples = Vec::new();
    while examples.len() < MAX_EXAMPLES {
        let batch = [literal.next(), edits.next(), hits.next()];
        if batch.iter().all(Option::is_none) {
            break;
        }
        let remaining = MAX_EXAMPLES - examples.len();
        examples.extend(batch.into_iter().flatten().take(remaining));
    }
    examples
}

/// 已接受区间互不重叠，只需检查邻居。零宽占据所在点：同起点、区间内部冲突，
/// 右端点不冲突。不能把此约束施加到通用 Edit 上（相邻删除的逆编辑会同点插入）。
fn conflict(
    accepted: &BTreeMap<usize, usize>,
    candidates: &[Candidate<'_>],
    edit: &Edit,
) -> Option<usize> {
    if let Some((&start, &i)) = accepted.range(..=edit.start).next_back() {
        if start == edit.start || candidates[i].edit.end > edit.start {
            return Some(i);
        }
    }
    accepted
        .range(edit.start..)
        .next()
        .and_then(|(&start, &i)| (start < edit.end).then_some(i))
}

#[derive(Default)]
pub struct Pipeline {
    literal: Option<LiteralRemover>,
    rules: Vec<CompiledRule>,
    /// NG-040：启用后，字面删除与正则编辑凡落在受保护结构（图片路径/URL/HTML，
    /// 见 [`crate::epub::protected_path_ranges`]）内一律跳过，避免用户规则破坏
    /// 图片引用/链接/标签。图片 alt 仍可改。默认关闭以保持通用引擎语义。
    protect_structure: bool,
}

impl Pipeline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_literal(mut self, remover: LiteralRemover) -> Self {
        self.literal = Some(remover);
        self
    }

    /// NG-040：启用逐规则结构保护（用户规则库构建管线时开启）。
    pub fn with_structure_protection(mut self) -> Self {
        self.protect_structure = true;
        self
    }

    /// 加入越早，正则优先级越高。
    pub fn push(mut self, rule: CompiledRule) -> Self {
        self.rules.push(rule);
        self
    }

    pub fn rules_len(&self) -> usize {
        self.rules.len()
    }

    /// 兼容接口：只计算结果，不提交事务。
    pub fn run(&self, text: &str) -> Result<PipelineResult> {
        Ok(self.preview(text)?.result)
    }

    pub fn preview<'a>(&'a self, text: &'a str) -> Result<PipelinePreview<'a>> {
        self.preview_with_limits(text, None, None)
    }

    /// 每条正则独立计时，不包含线程池排队时间；只在匹配之间检查，不强行中断原生库。
    pub fn preview_with_limits<'a>(
        &'a self,
        text: &'a str,
        cancelled: Option<&std::sync::atomic::AtomicBool>,
        per_rule: Option<std::time::Duration>,
    ) -> Result<PipelinePreview<'a>> {
        let check = || {
            if cancelled.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
                Err(Error::Edit("预览已取消".into()))
            } else {
                Ok(())
            }
        };
        check()?;
        let mut candidates = Vec::new();
        // NG-040：结构保护——字面删除落在图片路径/URL/HTML 内一律跳过（基于原文坐标）。
        let protected_orig = if self.protect_structure {
            crate::epub::protected_path_ranges(text)
        } else {
            Vec::new()
        };
        let mut protected_literal = 0usize;
        if let Some(remover) = &self.literal {
            let mut counts = HashMap::new();
            let deletions: Vec<_> = remover
                .deletions(text)
                .filter(|(_, edit)| {
                    let overlaps = self.protect_structure
                        && crate::epub::overlaps_protected(
                            &protected_orig,
                            &(edit.start..edit.end),
                        );
                    if overlaps {
                        protected_literal += 1;
                    }
                    !overlaps
                })
                .collect();
            for (index, _) in &deletions {
                *counts.entry(*index).or_insert(0) += 1;
            }
            candidates.extend(deletions.into_iter().map(|(index, edit)| {
                let pattern = &text[edit.start..edit.end];
                let source = CandidateSource::Literal { index, pattern };
                Candidate::new(source, edit, pattern, counts[&index])
            }));
        }
        let literal_hits = candidates.len();
        let phase1 = if literal_hits == 0 {
            None
        } else {
            Some(apply_edit_refs(text, candidates.iter().map(|c| &c.edit))?)
        };
        let subject = phase1.as_deref().unwrap_or(text);
        check()?;
        // NG-040：正则阶段保护基于字面删除后的文本坐标（受保护结构未被字面删除
        // 破坏，仅可能整体平移），落在其中的编辑候选一律跳过。
        let protected_subject = if self.protect_structure {
            crate::epub::protected_path_ranges(subject)
        } else {
            Vec::new()
        };
        let mut highlights = Vec::new();
        let mut highlight_count = 0;
        let edits_by_rule: Vec<(usize, Vec<Edit>)> = {
            // 共享按需构建的 CRLF 视图；扫描完成即释放。
            let input = RuleInput::new(subject);
            let deadline = || per_rule.and_then(|d| std::time::Instant::now().checked_add(d));
            // 高亮串行流式取样，整个预览共用一个上限，不为每条规则启动全书并行扫描。
            let mut editing = Vec::new();
            for (index, rule) in self.rules.iter().enumerate() {
                if rule.mode != Mode::Highlight {
                    editing.push((index, rule));
                    continue;
                }
                rule.scan_ranges_until(&input, cancelled, deadline(), |range| {
                    highlight_count += 1;
                    if highlights.len() < MAX_HIGHLIGHTS {
                        highlights.push(Highlight {
                            index,
                            name: &rule.name,
                            range,
                        });
                    }
                })?;
            }
            editing
                .into_par_iter()
                .map(|(index, rule)| {
                    let edits = rule.collect_until(&input, cancelled, deadline())?;
                    Ok((index, edits))
                })
                .collect::<Result<_>>()?
        };
        check()?;
        candidates.reserve(edits_by_rule.iter().map(|(_, edits)| edits.len()).sum());

        // 按优先级决定去留，而非按起点；被拒的候选不阻挡后续规则。
        let mut accepted = BTreeMap::new();
        let mut deletions = 0;
        let mut protected_regex = 0usize;
        for (index, edits) in edits_by_rule {
            let rule = &self.rules[index];
            let source = CandidateSource::Regex {
                index,
                name: &rule.name,
                mode: rule.mode,
            };
            let hits = edits.len();
            for edit in edits {
                let matched = subject
                    .get(edit.start..edit.end)
                    .ok_or_else(|| Error::Edit(format!("规则 {} 匹配区间无效", rule.name)))?;
                let mut candidate = Candidate::new(source, edit, matched, hits);
                // NG-040：落在受保护结构内的候选不接受（仍列入审计供界面展示排除）。
                if self.protect_structure
                    && crate::epub::overlaps_protected(
                        &protected_subject,
                        &(candidate.edit.start..candidate.edit.end),
                    )
                {
                    candidate.protected = true;
                    protected_regex += 1;
                    candidates.push(candidate);
                    continue;
                }
                candidate.conflict_with = conflict(&accepted, &candidates, &candidate.edit);
                if candidate.conflict_with.is_none() {
                    if candidate.edit.new.is_empty() {
                        deletions += 1;
                    }
                    accepted.insert(candidate.edit.start, candidates.len());
                }
                candidates.push(candidate);
            }
        }
        let regex_order: Vec<_> = accepted.into_values().collect();
        let total = candidates.len() - literal_hits;
        let mut stats = PipelineStats {
            literal_hits,
            candidates: total,
            applied: regex_order.len(),
            conflicts: total - regex_order.len() - protected_regex,
            highlights: highlight_count,
            deletions,
            protected_excluded: protected_literal + protected_regex,
            structure_violations: 0,
        };
        let (literals, regex) = candidates.split_at(literal_hits);
        let examples = collect_examples(text, subject, literals, regex, &highlights);
        let output = if regex_order.is_empty() {
            phase1.unwrap_or_else(|| text.to_owned())
        } else {
            apply_edit_refs(subject, regex_order.iter().map(|&i| &candidates[i].edit))?
        };
        // NG-110：结构完整性事后校验——替换前后受保护结构指纹须一致；不一致
        // （替换文本拼出残缺语法、删除吞掉标记）计入统计提示，不阻断。
        if self.protect_structure {
            stats.structure_violations = crate::epub::structure_fingerprint(text)
                .diff_count(&crate::epub::structure_fingerprint(&output));
        }
        check()?;
        Ok(PipelinePreview {
            original: text,
            result: PipelineResult {
                text: output,
                stats,
            },
            candidates,
            regex_order,
            highlights,
            examples,
        })
    }
}

/// 逐规则顺序应用：跳过 Highlight，每条规则重扫前一条的输出。
pub fn apply_sequential(text: &str, rules: &[CompiledRule]) -> Result<String> {
    let mut cur = text.to_owned();
    for rule in rules {
        if rule.mode != Mode::Highlight {
            cur = rule.apply(&cur)?;
        }
    }
    Ok(cur)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Rule;

    fn cr(name: &str, pat: &str, repl: Option<&str>) -> CompiledRule {
        match repl {
            Some(r) => Rule::replace(name, pat, r),
            None => Rule::highlight(name, pat),
        }
        .compile()
        .unwrap()
    }

    #[test]
    fn literal_then_regex_is_one_transaction() {
        let pipe = Pipeline::new()
            .with_literal(LiteralRemover::new(&["".into(), "广".into(), "告".into()]))
            .push(cr("拼接", "甲乙", Some("新")))
            .push(cr("删除前才匹配", "甲广告乙", Some("错")));
        let src = "前甲广告乙后";
        let preview = pipe.preview(src).unwrap();
        assert_eq!(preview.text(), "前新后");
        assert_eq!(preview.stats().literal_hits, 2);
        assert_eq!(preview.stats().candidates, 1);
        let audit = preview.candidates();
        assert_eq!(
            audit[0].source,
            CandidateSource::Literal {
                index: 1,
                pattern: "广"
            }
        );
        assert!(audit[0].risks.single_char && audit[0].risks.empty_replacement);
        assert_eq!(audit[2].edit, Edit::new(3, 9, "新"));
        let mut stack = UndoStack::new();
        assert!(preview.confirm_apply("另甲广告乙后", &mut stack).is_err());
        assert!(!stack.can_undo());
        let applied = preview.confirm_apply(src, &mut stack).unwrap();
        assert_eq!(applied, preview.text());
        assert_eq!(stack.undo_len(), 1);
        assert_eq!(stack.undo(&applied).unwrap().unwrap(), src);
        assert_eq!(stack.redo(src).unwrap().unwrap(), applied);
    }

    #[test]
    fn highlights_use_regex_input_and_never_compete_with_edits() {
        let pipe = Pipeline::new()
            .with_literal(LiteralRemover::new(&["广".into()]))
            .push(cr("跨区", "甲乙", None))
            .push(Rule::delete("删除", "乙").compile().unwrap())
            .push(cr("重叠", "乙", None))
            .push(cr("替换", "甲", Some("新字")))
            .push(Rule::delete("被拒", "甲").compile().unwrap())
            .push(cr("空替换", "丙", Some("")));
        let src = "广甲乙丙";
        let preview = pipe.preview(src).unwrap();
        assert_eq!(preview.text(), "新字");
        assert_eq!(
            preview.highlights(),
            &[
                Highlight {
                    index: 0,
                    name: "跨区",
                    range: ByteRange { start: 0, end: 6 }
                },
                Highlight {
                    index: 2,
                    name: "重叠",
                    range: ByteRange { start: 3, end: 6 }
                },
            ]
        );
        assert_eq!(
            preview.stats(),
            PipelineStats {
                literal_hits: 1,
                candidates: 4,
                applied: 3,
                conflicts: 1,
                highlights: 2,
                deletions: 2,
                protected_excluded: 0,
                structure_violations: 0,
            }
        );
        assert_eq!(
            preview.summary(),
            "字面删除 1 处，正则替换 1 处，正则删除 2 处，高亮 2 处，冲突 1 处"
        );
        assert_eq!(
            preview.stages(),
            vec![
                vec![Edit::new(0, 3, "")],
                vec![
                    Edit::new(0, 3, "新字"),
                    Edit::new(3, 6, ""),
                    Edit::new(6, 9, "")
                ],
            ]
        );
        assert!(preview.examples(0).is_empty());
        let samples = preview.examples(3);
        assert_eq!(samples.len(), 3);
        assert!(samples[0].contains('广'));
        assert!(
            samples[2].contains("跨区")
                && samples[2].contains("0..6")
                && samples[2].contains("甲乙")
        );
        let all = preview.examples(usize::MAX).join("\n");
        assert!(all.contains("「甲」→「新字」") && all.contains("冲突未应用"));
        let mut stack = UndoStack::new();
        let applied = preview.confirm_apply(src, &mut stack).unwrap();
        assert_eq!(applied, preview.text());
        assert_eq!(stack.undo(&applied).unwrap().unwrap(), src);
    }

    #[test]
    fn highlight_only_maps_legacy_and_zero_width_without_undo() {
        let mut legacy = Rule::highlight("旧式", r"乙\r\n");
        legacy.dialect = crate::rules::Dialect::TxtFormat;
        let pipe = Pipeline::new()
            .push(legacy.compile().unwrap())
            .push(cr("定位", "(?=乙)", None));
        let src = "甲\n乙\n";
        let preview = pipe.preview(src).unwrap();
        assert_eq!(preview.text(), src);
        assert_eq!(
            preview.highlights()[0].range,
            ByteRange { start: 4, end: 8 }
        );
        assert_eq!(
            preview.highlights()[1].range,
            ByteRange { start: 4, end: 4 }
        );
        assert_eq!(
            preview.stats(),
            PipelineStats {
                highlights: 2,
                ..Default::default()
            }
        );
        assert!(preview.summary().contains("无修改"));
        assert!(preview.candidates().is_empty());
        assert_eq!(preview.stages(), vec![Vec::<Edit>::new(), vec![]]);
        let mut stack = UndoStack::new();
        assert!(preview.confirm_apply("过期", &mut stack).is_err());
        assert_eq!(preview.confirm_apply(src, &mut stack).unwrap(), src);
        assert!(!stack.can_undo());
    }

    #[test]
    fn highlight_sampling_is_global_but_counts_are_complete() {
        let pipe = Pipeline::new()
            .push(cr("整段", "甲+", None))
            .push(cr("逐字", "甲", None))
            .push(cr("再次", "甲", None));
        let src = "甲".repeat(10_000);
        let preview = pipe.preview(&src).unwrap();
        assert_eq!(preview.stats().highlights, 20_001);
        assert_eq!(preview.highlights().len(), MAX_HIGHLIGHTS);
        let examples = preview.examples(usize::MAX);
        assert_eq!(examples.len(), MAX_EXAMPLES);
        assert!(examples[0].contains('…') && examples[0].len() < 256);
    }

    #[test]
    fn highlights_obey_scan_limits() {
        let pipe = Pipeline::new().push(cr("检查", ".", None));
        let cancelled = std::sync::atomic::AtomicBool::new(true);
        assert!(pipe
            .preview_with_limits("甲", Some(&cancelled), None)
            .is_err());
        let err = pipe
            .preview_with_limits("甲", None, Some(std::time::Duration::ZERO))
            .unwrap_err();
        assert!(
            matches!(err, Error::RegexRun { rule, message } if rule == "检查" && message.contains("超时"))
        );
    }

    #[test]
    fn priority_beats_start_and_rejected_edits_do_not_block() {
        let pipe = Pipeline::new()
            .push(cr("高", "cd", Some("X")))
            .push(cr("低", "abc", Some("Y")))
            .push(cr("余", "ab", Some("Z")));
        let preview = pipe.preview("abcd").unwrap();
        assert_eq!(preview.text(), "ZX");
        assert_eq!(preview.stats().conflicts, 1);
        assert_eq!(preview.candidates()[1].conflict_with, Some(0));
        assert_eq!(
            preview.candidates()[1].source,
            CandidateSource::Regex {
                index: 1,
                name: "低",
                mode: Mode::Replace,
            }
        );
    }

    #[test]
    fn zero_width_occupies_one_point_not_the_right_endpoint() {
        for (first, second, expected) in [
            ("(?=b)", "(?=b)", "aXbc"),
            ("(?=b)", "bc", "aXbc"),
            ("(?=b)", "ab", "aXbc"),
            ("ab", "(?=b)", "Xc"),
            ("bc", "(?=b)", "aX"),
        ] {
            let pipe =
                Pipeline::new()
                    .push(cr("r1", first, Some("X")))
                    .push(cr("r2", second, Some("Y")));
            let res = pipe.run("abc").unwrap();
            assert_eq!(res.text, expected);
            assert_eq!(res.stats.conflicts, 1);
        }
        let pipe = Pipeline::new()
            .push(cr("插入", "(?=c)", Some("X")))
            .push(cr("左", "ab", Some("Y")));
        let preview = pipe.preview("abc").unwrap();
        assert_eq!(preview.text(), "YXc");
        assert!(preview.candidates()[0].risks.zero_width);
    }

    #[test]
    fn risks_include_conflicting_deletions_and_frequent_literals() {
        let pipe = Pipeline::new()
            .with_literal(LiteralRemover::new(&["广".into()]))
            .push(cr("保留", "甲", Some("乙")))
            .push(Rule::delete("删除", "甲").compile().unwrap());
        let src = "广甲".repeat(100);
        let preview = pipe.preview(&src).unwrap();
        assert!(preview
            .candidates()
            .iter()
            .all(|c| c.hits == 100 && c.risks.high_frequency));
        assert!(preview.candidates().last().unwrap().risks.empty_replacement);
        assert_eq!(preview.stats().conflicts, 100);
    }

    #[test]
    fn conflict_merge_drops_overlap() {
        let pipe =
            Pipeline::new()
                .push(cr("r1", "abc", Some("X")))
                .push(cr("r2", "abc", Some("Y")));
        let res = pipe.run("abc").unwrap();
        assert_eq!(res.text, "X");
        assert_eq!(res.stats.candidates, 2);
        assert_eq!(res.stats.applied, 1);
        assert_eq!(res.stats.conflicts, 1);
    }

    #[test]
    fn non_overlapping_both_apply() {
        let pipe =
            Pipeline::new()
                .push(cr("r1", "abc", Some("X")))
                .push(cr("r2", "def", Some("Y")));
        let res = pipe.run("abc def").unwrap();
        assert_eq!(res.text, "X Y");
        assert_eq!(res.stats.applied, 2);
        assert_eq!(res.stats.conflicts, 0);
    }

    #[test]
    fn sequential_rescans_previous_output() {
        let rules = vec![cr("s1", "a", Some("b")), cr("s2", "b", Some("c"))];
        assert_eq!(apply_sequential("a", &rules).unwrap(), "c");
        let pipe = rules.into_iter().fold(Pipeline::new(), Pipeline::push);
        assert_eq!(pipe.run("a").unwrap().text, "b");
    }

    #[test]
    fn highlight_skipped_in_sequential() {
        let rules = vec![cr("h", "a", None), cr("r", "b", Some("X"))];
        assert_eq!(apply_sequential("ab", &rules).unwrap(), "aX");
    }

    #[test]
    fn parallel_matches_sequential_when_disjoint() {
        let src = "甲丙甲丙";
        let seq = vec![cr("r1", "甲", Some("乙")), cr("r2", "丙", Some("丁"))];
        let pipe =
            Pipeline::new()
                .push(cr("r1", "甲", Some("乙")))
                .push(cr("r2", "丙", Some("丁")));
        assert_eq!(
            pipe.run(src).unwrap().text,
            apply_sequential(src, &seq).unwrap()
        );
    }
}
