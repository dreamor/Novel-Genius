//! 先做字面删除，再并行扫描删除后的文本；两个阶段使用各自输入的 UTF-8 字节坐标。
//! 正则按加入顺序决定冲突胜者，最后按位置应用。另有逐规则重扫的 [`apply_sequential`]，
//! 两种模式语义不同，均不假定与外部软件等价。

use std::collections::{BTreeMap, HashMap};

use rayon::prelude::*;

use super::engine::{CompiledRule, Mode, RuleInput};
use super::literal::LiteralRemover;
use crate::diff::{edit::apply_edit_refs, Edit, UndoStack};
use crate::{Error, Result};

/// 除 `literal_hits` 外，统计均只计正则阶段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PipelineStats {
    pub literal_hits: usize,
    pub candidates: usize,
    pub applied: usize,
    pub conflicts: usize,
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

    /// 显式确认：只回放预览选定的编辑，不重新扫描规则。过期或失败时栈不变。
    pub fn confirm_apply(&self, current: &str, stack: &mut UndoStack) -> Result<String> {
        if current != self.original {
            return Err(Error::Edit("预览已过期，请基于当前文本重新预览".into()));
        }
        let literals = self.candidates[..self.stats().literal_hits]
            .iter()
            .map(|c| c.edit.clone());
        let regex = self
            .regex_order
            .iter()
            .map(|&i| self.candidates[i].edit.clone());
        stack.apply_stages(current, [literals.collect(), regex.collect()])
    }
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
}

impl Pipeline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_literal(mut self, remover: LiteralRemover) -> Self {
        self.literal = Some(remover);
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
        if let Some(remover) = &self.literal {
            let mut counts = HashMap::new();
            let deletions: Vec<_> = remover.deletions(text).collect();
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
        let per_rule: Vec<Vec<Edit>> = {
            // 共享按需构建的 CRLF 视图；扫描完成即释放。
            let input = RuleInput::new(subject);
            self.rules
                .par_iter()
                .map(|rule| {
                    let deadline = per_rule
                        .and_then(|duration| std::time::Instant::now().checked_add(duration));
                    rule.collect_until(&input, cancelled, deadline)
                })
                .collect::<Result<_>>()?
        };
        check()?;
        candidates.reserve(per_rule.iter().map(Vec::len).sum());

        // 按优先级决定去留，而非按起点；被拒的候选不阻挡后续规则。
        let mut accepted = BTreeMap::new();
        for (index, edits) in per_rule.into_iter().enumerate() {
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
                candidate.conflict_with = conflict(&accepted, &candidates, &candidate.edit);
                if candidate.conflict_with.is_none() {
                    accepted.insert(candidate.edit.start, candidates.len());
                }
                candidates.push(candidate);
            }
        }
        let regex_order: Vec<_> = accepted.into_values().collect();
        let total = candidates.len() - literal_hits;
        let stats = PipelineStats {
            literal_hits,
            candidates: total,
            applied: regex_order.len(),
            conflicts: total - regex_order.len(),
        };
        let output = if regex_order.is_empty() {
            phase1.unwrap_or_else(|| text.to_owned())
        } else {
            apply_edit_refs(subject, regex_order.iter().map(|&i| &candidates[i].edit))?
        };
        check()?;
        Ok(PipelinePreview {
            original: text,
            result: PipelineResult {
                text: output,
                stats,
            },
            candidates,
            regex_order,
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
