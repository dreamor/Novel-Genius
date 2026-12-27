//! 原生规则使用编辑器文本。txtFormat 规则独立编译，在共享 CRLF 视图上匹配。

use pcre2::bytes::{CaptureLocations, Regex, RegexBuilder};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    OnceLock,
};
use std::time::Instant;

use super::compat::{adapt_hex, CrLfView};
use super::template::Template;
use crate::diff::{apply_edits, Edit};
use crate::text::{detect_newline, Newline};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Replace,
    Delete,
    Highlight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Native,
    TxtFormat,
}

/// 保留源模式和替换文本，不在导入时破坏反斜杠或空白。
#[derive(Debug, Clone)]
pub struct Rule {
    pub name: String,
    pub pattern: String,
    pub replacement: Option<String>,
    pub mode: Mode,
    pub dialect: Dialect,
}

impl Rule {
    pub fn replace(
        name: impl Into<String>,
        pattern: impl Into<String>,
        repl: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            pattern: pattern.into(),
            replacement: Some(repl.into()),
            mode: Mode::Replace,
            dialect: Dialect::Native,
        }
    }
    pub fn delete(name: impl Into<String>, pattern: impl Into<String>) -> Self {
        Self {
            mode: Mode::Delete,
            ..Self::replace(name, pattern, "")
        }
    }
    pub fn highlight(name: impl Into<String>, pattern: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            pattern: pattern.into(),
            replacement: None,
            mode: Mode::Highlight,
            dialect: Dialect::Native,
        }
    }
    pub fn txtformat(name: &str, pattern: &str, replacement: &str) -> Self {
        let mut rule = Self::replace(name, pattern, replacement);
        rule.dialect = Dialect::TxtFormat;
        if replacement.is_empty() {
            rule.mode = Mode::Delete;
        }
        rule
    }

    pub fn compile(&self) -> Result<CompiledRule> {
        self.compile_with_jit(true)
    }

    /// JIT 是可选优化。限制匹配工作量；单次 PCRE2 调用中不能保证精确的墙钟超时。
    pub fn compile_with_jit(&self, allow_jit: bool) -> Result<CompiledRule> {
        let invalid = |message| Error::RegexCompile {
            rule: self.name.clone(),
            message,
        };
        let legacy = self.dialect == Dialect::TxtFormat;
        let mut pattern = String::from("(*LIMIT_MATCH=1000000)(*LIMIT_DEPTH=1000)");
        if legacy {
            pattern.push_str(&adapt_hex(&self.pattern));
        } else {
            pattern.push_str(&self.pattern);
        }
        // 实物同时使用 `.*\n`（点号须能吃到 CR）和 `.*?\r\n`。视图含 CR，
        // 但 PCRE2 的行终止符仍按 LF 识别，不能设为 ANYCRLF。
        let re = RegexBuilder::new()
            .utf(true)
            .ucp(true)
            .multi_line(true)
            .jit_if_available(allow_jit)
            .build(&pattern)
            .map_err(|e| invalid(e.to_string()))?;
        let template = match self.mode {
            Mode::Highlight => None,
            Mode::Delete => Some(Template(Vec::new())),
            Mode::Replace => {
                let repl = self
                    .replacement
                    .as_deref()
                    .ok_or_else(|| invalid("缺少替换内容".into()))?;
                let mut t = Template::parse_inner(repl, legacy);
                t.bind(re.capture_names()).map_err(invalid)?;
                Some(t)
            }
        };
        Ok(CompiledRule {
            name: self.name.clone(),
            mode: self.mode,
            re,
            legacy,
            template,
        })
    }
}

#[derive(Debug)]
pub struct CompiledRule {
    pub name: String,
    pub mode: Mode,
    re: Regex,
    legacy: bool,
    template: Option<Template>,
}

/// 字节区间始终相对传入的原文，而不是临时 CRLF 视图。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: usize,
    pub end: usize,
}

/// 可选的单规则运行约束。取消和截止时间在匹配之间检查，出错不返回部分编辑。
#[derive(Default, Clone, Copy)]
pub struct ScanOptions<'a> {
    pub cancelled: Option<&'a AtomicBool>,
    pub deadline: Option<Instant>,
    /// 限定独立选区；锚点以选区边界为准，结果仍相对全文。
    pub scope: Option<ByteRange>,
}

pub(crate) struct RuleInput<'a> {
    text: &'a str,
    legacy: OnceLock<(CrLfView<'a>, Newline)>,
}

impl<'a> RuleInput<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text,
            legacy: OnceLock::new(),
        }
    }
}

impl CompiledRule {
    pub fn apply(&self, text: &str) -> Result<String> {
        apply_edits(text, &self.collect_edits(text)?)
    }

    pub fn find_ranges(&self, text: &str) -> Result<Vec<ByteRange>> {
        let mut ranges = Vec::new();
        self.scan_ranges_until(&RuleInput::new(text), None, None, |range| {
            ranges.push(range)
        })?;
        Ok(ranges)
    }

    /// 逐个交付原文区间，供流水线共享 CRLF 视图并在取样上限后只计数。
    pub(crate) fn scan_ranges_until(
        &self,
        input: &RuleInput<'_>,
        cancelled: Option<&AtomicBool>,
        deadline: Option<Instant>,
        mut emit: impl FnMut(ByteRange),
    ) -> Result<()> {
        self.scan(
            input,
            ScanOptions {
                cancelled,
                deadline,
                scope: None,
            },
            |range, _, _, _| {
                emit(range);
                Ok(())
            },
        )
    }

    pub fn is_match(&self, text: &str) -> Result<bool> {
        let input = RuleInput::new(text);
        let subject = if self.legacy {
            &*input
                .legacy
                .get_or_init(|| (CrLfView::new(text), detect_newline(text)))
                .0
                .text
        } else {
            text
        };
        self.re
            .is_match(subject.as_bytes())
            .map_err(|e| self.error(e))
    }

    pub fn collect_edits(&self, text: &str) -> Result<Vec<Edit>> {
        self.edits(&RuleInput::new(text), ScanOptions::default())
    }

    pub(crate) fn collect_until(
        &self,
        input: &RuleInput<'_>,
        cancelled: Option<&AtomicBool>,
        deadline: Option<Instant>,
    ) -> Result<Vec<Edit>> {
        self.edits(
            input,
            ScanOptions {
                cancelled,
                deadline,
                scope: None,
            },
        )
    }

    pub fn collect_edits_with(&self, text: &str, options: ScanOptions<'_>) -> Result<Vec<Edit>> {
        let ByteRange { start, end } = options.scope.unwrap_or(ByteRange {
            start: 0,
            end: text.len(),
        });
        let section = text
            .get(start..end)
            .ok_or_else(|| self.error("选区越界或不在字符边界"))?;
        let mut edits = self.edits(&RuleInput::new(section), options)?;
        for edit in &mut edits {
            edit.start += start;
            edit.end += start;
        }
        Ok(edits)
    }

    fn error(&self, message: impl ToString) -> Error {
        Error::RegexRun {
            rule: self.name.clone(),
            message: message.to_string(),
        }
    }

    fn edits(&self, input: &RuleInput<'_>, options: ScanOptions<'_>) -> Result<Vec<Edit>> {
        let Some(template) = &self.template else {
            return Ok(Vec::new());
        };
        let mut edits = Vec::new();
        let mut groups = Vec::with_capacity(self.re.captures_len());
        self.scan(input, options, |range, locs, view, newline| {
            // 捕获也必须映射回原文；例如 (.*)$ 可能捕获视图新增的 CR。
            groups.clear();
            let original = |at| view.map_or(at, |v| v.original(at));
            for n in 0..locs.len() {
                groups.push(match locs.get(n) {
                    Some((a, b)) => Some(
                        input
                            .text
                            .get(original(a)..original(b))
                            .ok_or_else(|| self.error("捕获组切断 UTF-8 字符"))?
                            .as_bytes(),
                    ),
                    None => None,
                });
            }
            let new = template.render_with_newline(&groups, newline);
            if input.text[range.start..range.end] != new {
                edits.push(Edit::new(range.start, range.end, new));
            }
            Ok(())
        })?;
        Ok(edits)
    }

    /// PCRE2 返回字节坐标；遇到零宽匹配必须跳过一个完整字符，而非一个字节。
    fn scan(
        &self,
        input: &RuleInput<'_>,
        options: ScanOptions<'_>,
        mut emit: impl FnMut(ByteRange, &CaptureLocations, Option<&CrLfView<'_>>, Newline) -> Result<()>,
    ) -> Result<()> {
        let check = || {
            if options.cancelled.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(self.error("扫描已取消"));
            }
            if options.deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(self.error("扫描已超时"));
            }
            Ok(())
        };
        check()?;
        let view = self.legacy.then(|| {
            input
                .legacy
                .get_or_init(|| (CrLfView::new(input.text), detect_newline(input.text)))
        });
        let subject = view.map_or(input.text, |(v, _)| v.text.as_ref());
        let newline = view.map_or(Newline::Lf, |(_, nl)| *nl);
        let original = |at| view.map_or(at, |(v, _)| v.original(at));
        let mut locs = self.re.capture_locations();
        let mut at = 0;
        let mut last_end = None;
        loop {
            let found = self
                .re
                .captures_read_at(&mut locs, subject.as_bytes(), at)
                .map_err(|e| self.error(e))?;
            check()?;
            let Some(m) = found else { break };
            if subject.get(m.start()..m.end()).is_none() {
                return Err(self.error("匹配切断 UTF-8 字符"));
            }
            let range = ByteRange {
                start: original(m.start()),
                end: original(m.end()),
            };
            let empty = m.start() == m.end();
            if !empty && range.start == range.end {
                return Err(self.error("匹配只覆盖 CRLF 中的 CR，无法安全映射"));
            }
            if !empty || Some(range.end) != last_end {
                emit(range, &locs, view.map(|(v, _)| v), newline)?;
                last_end = Some(range.end);
            }
            at = m.end();
            if empty {
                let Some(c) = subject[at..].chars().next() else {
                    break;
                };
                at += c.len_utf8();
            }
        }
        Ok(())
    }
}

/// 仅供已知的 LF 原生模式使用。不能作为旧规则兼容层，不折叠独立 CR。
pub fn adapt_crlf_pattern(pattern: &str) -> String {
    let mut s = pattern.chars().peekable();
    let mut out = String::new();
    while let Some(c) = s.next() {
        if c == '\\' {
            let mut rest = s.clone();
            if rest.next() == Some('r') && rest.next() == Some('\\') && rest.next() == Some('n') {
                s = rest;
                out.push_str(r"\n");
            } else {
                out.push(c);
                if let Some(escaped) = s.next() {
                    out.push(escaped);
                }
            }
        } else if c != '\r' || s.peek() != Some(&'\n') {
            out.push(c);
        }
    }
    out
}
