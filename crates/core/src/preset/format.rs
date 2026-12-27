//! 原生格式整理：所有修改均显式开启，坐标相对同一份源文本。并非 txtFormat 已验证的执行顺序。
use crate::diff::{apply_edits, Edit, UndoStack};
use crate::{Error, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, sync::LazyLock};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Punctuation {
    #[default]
    Keep,
    Chinese,
    Ascii,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions<'s> {
    pub trim_trailing: bool,
    pub split_sentences: bool,
    pub punctuation: Punctuation,
    /// 仅删除汉字间的空格，保留标题、拉丁词边界和行首缩进。
    pub compact_han: bool,
    /// 上一物理行去除首尾空白后严格超过阈值、两端都是汉字时才建议接行。
    pub join_after: Option<usize>,
    /// 只展开以分号结束的十进制汉字实体，不还原控制符或 HTML 标签。
    pub decode_han: bool,
    /// 高风险，需确认：只删汉字间的单个星号、竖线或尖号，不删人名间隔符和连接号。
    pub restore_mask: bool,
    /// 中文语境中的连续点号或省略号统一为“……”。
    pub normalize_ellipsis: bool,
    /// 中文语境中的连续横线统一为“——”，保留单个连接号。
    pub normalize_dash: bool,
    /// None 保持原样，Some("") 顶格，其他值仅允许半角、全角空格或 Tab。
    pub indent: Option<&'s str>,
}

#[derive(Debug)]
pub struct FormatPreview<'a> {
    original: &'a str,
    edits: Vec<Edit>,
    output: String,
}

impl FormatPreview<'_> {
    pub fn text(&self) -> &str {
        &self.output
    }
    pub(crate) fn into_text(self) -> String {
        self.output
    }
    pub fn edits(&self) -> &[Edit] {
        &self.edits
    }
    pub fn confirm_apply(self, current: &str, stack: &mut UndoStack) -> Result<String> {
        if current != self.original {
            return Err(Error::Edit("格式整理预览已过期".into()));
        }
        stack.apply_stages(current, [self.edits])
    }
}

const SPACE: [char; 3] = [' ', '　', '\t'];
/// 防和谐间隔符/简单屏蔽码中夹在两个汉字之间的单个干扰字符。
const MASK: [char; 6] = ['*', '＊', '|', '｜', '^', '＾'];
const DOTS: [char; 3] = ['.', '．', '…'];
const DASHES: [char; 3] = ['-', '－', '—'];
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)^(?:第[一二两三四五六七八九十百千万零〇○0-9０-９]+[章节節回集卷部篇]|卷[一二三四五六七八九十0-9０-９]+|chapter[ \t]+[0-9]+|序章?|序言|前言|楔子|后记|尾声|附录)"
).unwrap()
});
/// 标题候选也保护：原有的卷、序、附录等宽松前缀不能因正式切分更严格而失效。
pub(crate) fn protected(line: &str) -> bool {
    TITLE.is_match(line) || crate::heading::is_heading(line)
}

// URL 优先，避免把锚点里的 #28783; 解成汉字。
static ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i:https?:)[!-~]*|[&＆]?[#＃]([0-9]{1,7})[;；]").unwrap());

fn decode(body: &str) -> Cow<'_, str> {
    if !body.contains(['#', '＃']) {
        return Cow::Borrowed(body);
    }
    let mut out = String::new();
    let mut start = 0;
    for cap in ENTITY.captures_iter(body) {
        if let Some(ch) = cap
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .and_then(char::from_u32)
            .filter(|&c| han(c))
        {
            let m = cap.get(0).unwrap();
            out.push_str(&body[start..m.start()]);
            out.push(ch);
            start = m.end();
        }
    }
    if start == 0 {
        return Cow::Borrowed(body);
    }
    out.push_str(&body[start..]);
    Cow::Owned(out)
}

fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{20000}'..='\u{2a6df}' | '\u{30000}'..='\u{3134f}')
}

fn convert(c: char, before: Option<char>, after: Option<char>, style: Punctuation) -> char {
    if style == Punctuation::Keep {
        return c;
    }
    let Some((ascii, chinese)) = [
        ('.', '。'),
        ('!', '！'),
        ('?', '？'),
        (':', '：'),
        (';', '；'),
        ('(', '（'),
        (')', '）'),
    ]
    .into_iter()
    .find(|&(a, b)| c == a || c == b) else {
        return c;
    };
    let left = before.is_some_and(|v| v.is_ascii_alphanumeric());
    let right = after.is_some_and(|v| v.is_ascii_alphanumeric());
    if (left && right)
        || (style == Punctuation::Chinese
            && c == ascii
            && (left || right)
            && !before.is_some_and(han)
            && !after.is_some_and(han))
        || (left && matches!(ascii, ';' | ':'))
        || ((left || right) && matches!(ascii, '.' | '?'))
        || (ascii == '.' && (before == Some(c) || after == Some(c)))
    {
        return c;
    }
    if style == Punctuation::Chinese {
        chinese
    } else {
        ascii
    }
}

impl FormatOptions<'_> {
    pub(crate) fn validate(&self) -> Result<()> {
        if self
            .indent
            .is_some_and(|s| s.chars().count() > 32 || !s.chars().all(|c| SPACE.contains(&c)))
        {
            return Err(Error::Edit(
                "缩进只能使用半角、全角空格或 Tab，最多 32 个字符".into(),
            ));
        }
        if self.join_after == Some(0) {
            return Err(Error::Edit("续行阈值必须大于 0".into()));
        }
        Ok(())
    }

    /// 支持 LF 和 CRLF，原有行尾不改写；孤立 CR 请先在导入时规范化。
    pub fn preview<'a>(&self, source: &'a str) -> Result<FormatPreview<'a>> {
        self.validate()?;
        if source
            .match_indices('\r')
            .any(|(i, _)| source.as_bytes().get(i + 1) != Some(&b'\n'))
        {
            return Err(Error::Edit("请先规范化孤立 CR 换行".into()));
        }
        let mut edits = Vec::new();
        let mut start = 0;
        let mut join_from = None;
        let mut nl = "\n";
        for raw in source.split_inclusive('\n') {
            if raw.ends_with('\n') {
                nl = if raw.ends_with("\r\n") { "\r\n" } else { "\n" };
            }
            let line = raw.trim_end_matches(['\r', '\n']);
            let trimmed = line.trim_end_matches(SPACE);
            let body = trimmed.trim_start_matches(SPACE);
            let offset = start + trimmed.len() - body.len();
            let previous = join_from.take();
            if !body.is_empty() && !protected(body) {
                let decoded = if self.decode_han {
                    decode(body)
                } else {
                    Cow::Borrowed(body)
                };
                let joined = previous.filter(|_| decoded.starts_with(han));
                if let Some(prev) = joined {
                    edits.push(Edit::new(prev, offset, ""));
                } else if let Some(indent) = self.indent {
                    if &source[start..offset] != indent {
                        edits.push(Edit::new(start, offset, indent));
                    }
                }
                // 实体展开后行内坐标已改变；仅这些行合并成原文坐标的一次替换。
                let mut rendered = decoded;
                if matches!(rendered, Cow::Owned(_)) || self.join_after.is_some() {
                    let mut local = Vec::new();
                    self.inline(&rendered, 0, nl, &mut local);
                    if !local.is_empty() {
                        rendered = Cow::Owned(apply_edits(&rendered, &local)?);
                    }
                    if rendered != body {
                        edits.push(Edit::new(offset, offset + body.len(), rendered.as_ref()));
                    }
                } else {
                    self.inline(body, offset, nl, &mut edits);
                }
                if let Some(limit) = self.join_after {
                    // 只看分句后的末段。已接入长行的短片段可继续接，避免第二次再吞一行。
                    let last = rendered
                        .rsplit('\n')
                        .next()
                        .unwrap()
                        .trim_start_matches(SPACE);
                    let continued = joined.is_some() && !rendered.contains('\n');
                    if last.ends_with(han)
                        && !last.contains(['“', '「', '『', '"'])
                        && (continued || last.chars().count() > limit)
                    {
                        join_from = Some(
                            start
                                + if self.trim_trailing {
                                    line.len()
                                } else {
                                    trimmed.len()
                                },
                        );
                    }
                }
            }
            if self.trim_trailing && trimmed.len() < line.len() {
                edits.push(Edit::new(start + trimmed.len(), start + line.len(), ""));
            }
            start += raw.len();
        }
        let output = apply_edits(source, &edits)?;
        Ok(FormatPreview {
            original: source,
            edits,
            output,
        })
    }

    fn inline(&self, body: &str, base: usize, nl: &str, edits: &mut Vec<Edit>) {
        if !self.compact_han
            && !self.normalize_ellipsis
            && !self.normalize_dash
            && !self.split_sentences
            && !self.restore_mask
            && self.punctuation == Punctuation::Keep
        {
            return;
        }
        let mut i = 0;
        while i < body.len() {
            let rest = &body[i..];
            let c = rest.chars().next().unwrap();
            let mut end = i + c.len_utf8();
            let before = body[..i].chars().next_back();
            let after = body[end..].chars().next();
            // 网页地址内的分隔符、查询参数和锚点均当作原文。
            if matches!(c, 'h' | 'H')
                && ["http:", "https:"].iter().any(|s| {
                    rest.get(..s.len())
                        .is_some_and(|p| p.eq_ignore_ascii_case(s))
                })
            {
                i += rest
                    .find(|v: char| !v.is_ascii_graphic())
                    .unwrap_or(rest.len());
                continue;
            }
            let dots = self.normalize_ellipsis && DOTS.contains(&c);
            if dots || (self.normalize_dash && DASHES.contains(&c)) {
                let symbols = if dots { DOTS } else { DASHES };
                let stop = body.len() - rest.trim_start_matches(symbols).len();
                let run = &body[i..stop];
                let enough = if dots {
                    run.contains('…') || run.chars().count() >= 3
                } else {
                    stop > end
                };
                if enough {
                    let next = body[stop..].chars().next();
                    let target = if dots { "……" } else { "——" };
                    if run != target
                        && (before.is_some_and(han) || next.is_some_and(han))
                        && ![before, next]
                            .into_iter()
                            .flatten()
                            .any(|ch| ch.is_ascii_alphanumeric())
                    {
                        edits.push(Edit::new(base + i, base + stop, target));
                    }
                    i = stop;
                    continue;
                }
            }
            if self.restore_mask
                && MASK.contains(&c)
                && before.is_some_and(han)
                && after.is_some_and(han)
            {
                edits.push(Edit::new(base + i, base + end, ""));
                i = end;
                continue;
            }
            if self.compact_han && SPACE.contains(&c) {
                end = body.len() - rest.trim_start_matches(SPACE).len();
                if before.is_some_and(han) && body[end..].starts_with(han) {
                    edits.push(Edit::new(base + i, base + end, ""));
                }
            } else {
                // “甲。ABC”分句后右侧不再是字母；按分句后的上下文转换，避免下次才变成半角。
                let right = if self.split_sentences && c == '。' && after != Some('。') {
                    None
                } else {
                    after
                };
                let new = convert(c, before, right, self.punctuation);
                if new != c {
                    edits.push(Edit::new(base + i, base + end, new.to_string()));
                }
                if self.split_sentences && (new == '。' || c == '。') {
                    end = body.len() - body[end..].trim_start_matches(['’', '”', '」', '』']).len();
                    if end < body.len() && !body[end..].starts_with('。') {
                        let next = if self.indent.is_some() {
                            body.len() - body[end..].trim_start_matches(SPACE).len()
                        } else {
                            end
                        };
                        edits.push(Edit::new(
                            base + end,
                            base + next,
                            format!("{nl}{}", self.indent.unwrap_or_default()),
                        ));
                        end = next;
                    }
                }
            }
            i = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_op_and_whitespace_only() {
        let src = "第1章 两  盏灯  \r\n　 \t\r\n甲 乙 ABC 心　声\t";
        let plain = FormatOptions::default().preview(src).unwrap();
        assert_eq!(plain.text(), src);
        assert!(plain.edits().is_empty());
        let opts = FormatOptions {
            trim_trailing: true,
            compact_han: true,
            indent: Some("　　"),
            ..Default::default()
        };
        assert_eq!(
            opts.preview(src).unwrap().text(),
            "第1章 两  盏灯\r\n\r\n　　甲乙 ABC 心声"
        );
        assert!(opts.preview("甲\r乙").is_err());
    }

    #[test]
    fn punctuation_and_numeric_entities() {
        let opts = FormatOptions {
            punctuation: Punctuation::Chinese,
            decode_han: true,
            ..Default::default()
        };
        let src="开灯!停.甲:乙;船? 3.14 A.B A?B 5% A; 7; http://a.b/c?q=1! ... #28783; &#28783; ＆＃28783； &#9; &#55296; &#28X83;";
        assert_eq!(opts.preview(src).unwrap().text(),"开灯！停。甲：乙；船？ 3.14 A.B A?B 5% A; 7; http://a.b/c?q=1! ... 灯 灯 灯 &#9; &#55296; &#28X83;");
        let ascii = FormatOptions {
            punctuation: Punctuation::Ascii,
            ..Default::default()
        };
        assert_eq!(
            ascii.preview("船！风？停。\n").unwrap().text(),
            "船!风?停.\n"
        );
    }

    #[test]
    fn join_is_opt_in_and_does_not_cross_headings_or_blanks() {
        let opts = FormatOptions {
            join_after: Some(3),
            ..Default::default()
        };
        let src = "甲乙丙\n丁。\n甲乙丙丁\r\n　戊。\n甲乙丙丁\n第二章 出发\n甲乙丙丁\n\n戊。";
        assert_eq!(
            opts.preview(src).unwrap().text(),
            src.replace("丁\r\n　戊", "丁戊")
        );
    }

    #[test]
    fn preview_is_reversible_and_preserves_quotes() {
        let opts = FormatOptions {
            split_sentences: true,
            trim_trailing: true,
            indent: Some("　"),
            ..Default::default()
        };
        let src = "甲说：“好。”再见。 \r\n乙。";
        let mut stack = UndoStack::new();
        assert!(opts
            .preview(src)
            .unwrap()
            .confirm_apply("过期", &mut stack)
            .is_err());
        let new = opts
            .preview(src)
            .unwrap()
            .confirm_apply(src, &mut stack)
            .unwrap();
        assert_eq!(new, "　甲说：“好。”\r\n　再见。\r\n　乙。");
        assert!(opts.preview(&new).unwrap().edits().is_empty());
        assert_eq!(stack.undo(&new).unwrap().unwrap(), src);
        assert_eq!(stack.redo(src).unwrap().unwrap(), new);
    }

    #[test]
    fn restore_mask_removes_interference_between_han() {
        let opts = FormatOptions {
            restore_mask: true,
            ..Default::default()
        };
        let src = "少*妇成|人甲^乙\nA*B";
        let p = opts.preview(src).unwrap();
        assert_eq!(p.text(), "少妇成人甲乙\nA*B");
    }

    #[test]
    fn join_after_continues_long_lines() {
        let opts = FormatOptions {
            join_after: Some(3),
            ..Default::default()
        };
        let src = "甲乙丙丁\n戊己\n短\n";
        let p = opts.preview(src).unwrap();
        // 第一行 4 字 >3 且两端汉字 → 与下一行接行
        assert!(p.text().contains("甲乙丙丁戊己"));
    }
}
