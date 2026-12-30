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
    /// 正文数字和英文字母分别设置宽度：Chinese 全角，Ascii 半角，Keep 保留。
    pub digits: Punctuation,
    pub letters: Punctuation,
    /// 仅删除汉字间的空格，保留标题、拉丁词边界和行首缩进。
    pub compact_han: bool,
    /// 上一物理行去除首尾空白后严格超过阈值、两端都是汉字时才建议接行。
    pub join_after: Option<usize>,
    /// 只展开以分号结束的十进制汉字实体，不还原控制符或 HTML 标签。
    pub decode_han: bool,
    /// 高风险，需确认：删汉字间的单个星号/竖线/尖号（防和谐间隔符）与方块/波浪装饰干扰符；
    /// 不删人名间隔符 `·/•`、连接号与 ★→ 等可能合法符号。
    pub restore_mask: bool,
    /// 中文语境中的连续点号或省略号统一为“……”。
    pub normalize_ellipsis: bool,
    /// 中文语境中的连续横线统一为“——”，保留单个连接号。
    pub normalize_dash: bool,
    /// 同一行内成对的直引号转弯曲引号（“”‘’）。落单、跨行、URL 内和英文单词内部不动；
    /// 单引号还需外侧至少一侧邻接汉字。已是弯引号不重复处理，幂等。
    pub normalize_quotes: bool,
    /// 保守归一连续重复的全角终止标点（。。。→。、！！！→！），仅汉字邻接处；
    /// 默认关闭、预览确认。语义须老工具差分裁定（docs/history/completeness-gap-analysis.md），可能改变强调语气。
    pub normalize_punct_runs: bool,
    /// None 保持原样，Some("") 顶格，其他值仅允许半角、全角空格或 Tab。
    pub indent: Option<&'s str>,
}

/// 统计实际替换处数（引号按单个字符计），而非合并后的编辑条数。
/// delta 是操作后减操作前的非空白字符数；每个干扰符固定减少一个字符。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatCounts {
    pub decoded: usize,
    pub ellipsis: usize,
    pub dash: usize,
    pub quotes: usize,
    pub masks: usize,
    pub indents: usize,
    pub joined: usize,
    pub punct_runs: usize,
    pub entity_delta: i64,
    pub ellipsis_delta: i64,
    pub dash_delta: i64,
    pub punct_runs_delta: i64,
}

#[derive(Debug)]
pub struct FormatPreview<'a> {
    pub counts: FormatCounts,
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
/// 装饰性干扰符（方块/波浪类）：汉字间出现绝非合法文字，restore_mask 可安全移除。
/// 与 review::JAM_CHARS 对齐；不含 `·/•`（人名间隔号）与 ★→ 等可能合法符号。
const JAM: [char; 16] = [
    '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█', '░', '▒', '▓', '〓', '﹏', '﹋', '﹌', '〰',
];
const DOTS: [char; 3] = ['.', '．', '…'];
const DASHES: [char; 3] = ['-', '－', '—'];
/// 全角终止标点：连续重复时保守归一为单个（normalize_punct_runs，默认关）。
const FULL_TERMINAL: [char; 6] = ['，', '。', '；', '：', '！', '？'];
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)^(?:第[一二两三四五六七八九十百千万零〇○0-9０-９]+[章节節回集卷部篇]|卷[一二三四五六七八九十0-9０-９]+|chapter[ \t]+[0-9]+|序章?|序言|前言|楔子|后记|尾声|附录)"
).unwrap()
});
/// 标题候选也保护：原有的卷、序、附录等宽松前缀不能因正式切分更严格而失效。
pub(crate) fn protected(line: &str) -> bool {
    TITLE.is_match(line) || crate::heading::is_heading(line)
}

/// NG-096/101：统一结构保护——若字节位置 `i` 落在受保护结构区间（图片引用语法
/// 与路径、HTML 标签、URL，见 [`crate::epub::protected_path_ranges`]）内，返回该
/// 区间结束位置以便整段跳过。排版格式化与审核/词典修复共用同一保护口径。
fn protected_skip(protected: &[std::ops::Range<usize>], i: usize) -> Option<usize> {
    protected
        .iter()
        .find(|r| r.start <= i && i < r.end)
        .map(|r| r.end)
}

// URL 优先，避免把锚点里的 #28783; 解成汉字。
static ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i:https?:)[!-~]*|[&＆]?[#＃]([0-9]{1,7})[;；]").unwrap());

fn decode<'a>(body: &'a str, counts: &mut FormatCounts) -> Cow<'a, str> {
    if !body.contains(['#', '＃']) {
        return Cow::Borrowed(body);
    }
    let mut out = String::new();
    let mut start = 0;
    // NG-096：实体解码也保护图片路径/HTML/URL，结构内的实体不展开。
    let protected = crate::epub::protected_path_ranges(body);
    for cap in ENTITY.captures_iter(body) {
        let m = cap.get(0).unwrap();
        if protected_skip(&protected, m.start()).is_some() {
            continue;
        }
        if let Some(ch) = cap
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .and_then(char::from_u32)
            .filter(|&c| han(c))
        {
            counts.decoded += 1;
            counts.entity_delta += 1 - m.as_str().chars().count() as i64;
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

// 宽度变化不应让第二次整理把小数点、单词中的引号等误判为中文标点。
fn alphanumeric(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ')
}

fn convert(c: char, before: Option<char>, after: Option<char>, opts: &FormatOptions<'_>) -> char {
    const WIDTH_OFFSET: u32 = '０' as u32 - '0' as u32;
    let width = match c {
        '0'..='9' | '０'..='９' => opts.digits,
        'A'..='Z' | 'a'..='z' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => opts.letters,
        _ => Punctuation::Keep,
    };
    match width {
        Punctuation::Chinese if c.is_ascii() => {
            return char::from_u32(c as u32 + WIDTH_OFFSET).unwrap();
        }
        Punctuation::Ascii if !c.is_ascii() => {
            return char::from_u32(c as u32 - WIDTH_OFFSET).unwrap();
        }
        _ => {}
    }
    let style = opts.punctuation;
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
    let left = before.is_some_and(alphanumeric);
    let right = after.is_some_and(alphanumeric);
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

/// 网页地址内的分隔符、查询参数和锚点均当作原文。返回 URL 区段相对 rest 的结束字节数。
fn url_span(rest: &str) -> Option<usize> {
    ["http:", "https:"]
        .iter()
        .any(|s| {
            rest.get(..s.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(s))
        })
        .then(|| {
            rest.find(|v: char| !v.is_ascii_graphic())
                .unwrap_or(rest.len())
        })
}

/// 直引号→弯引号的行内配对计划（字节位置 → 替换字符，按位置升序）。
/// 保守规则：URL 区段与英文单词内部（两侧均为全/半角字母数字，如 don't、A"B）不参与配对；
/// 双引号按出现顺序交替配对，候选数为奇数时整行不动（无法判定哪一处落单）；
/// 单引号逐对检查外侧（开引号之前、闭引号之后）至少一侧邻接汉字，纯英文语境不动。
/// 弯引号不在候选内，重复执行为幂等。
fn quote_plan(body: &str, protected: &[std::ops::Range<usize>]) -> Vec<(usize, char)> {
    let mut doubles = Vec::new();
    let mut singles: Vec<(usize, Option<char>, Option<char>)> = Vec::new();
    let mut i = 0;
    while i < body.len() {
        // NG-096：图片引用/HTML/URL 内的直引号不参与配对（与主扫描同一保护）。
        if let Some(skip) = protected_skip(protected, i) {
            i = skip;
            continue;
        }
        let rest = &body[i..];
        if let Some(skip) = url_span(rest) {
            i += skip;
            continue;
        }
        let c = rest.chars().next().unwrap();
        let end = i + c.len_utf8();
        if matches!(c, '"' | '\'') {
            let before = body[..i].chars().next_back();
            let after = body[end..].chars().next();
            let word_internal = before.is_some_and(alphanumeric) && after.is_some_and(alphanumeric);
            if !word_internal {
                if c == '"' {
                    doubles.push(i);
                } else {
                    singles.push((i, before, after));
                }
            }
        }
        i = end;
    }
    let mut plan = Vec::new();
    if doubles.len().is_multiple_of(2) {
        for (k, &pos) in doubles.iter().enumerate() {
            plan.push((pos, if k % 2 == 0 { '“' } else { '”' }));
        }
    }
    if singles.len().is_multiple_of(2) {
        for pair in singles.as_chunks::<2>().0 {
            if pair[0].1.is_some_and(han) || pair[1].2.is_some_and(han) {
                plan.push((pair[0].0, '‘'));
                plan.push((pair[1].0, '’'));
            }
        }
    }
    plan.sort_unstable_by_key(|&(pos, _)| pos);
    plan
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
        let mut counts = FormatCounts::default();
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
                    decode(body, &mut counts)
                } else {
                    Cow::Borrowed(body)
                };
                let joined = previous.filter(|_| decoded.starts_with(han));
                if let Some(prev) = joined {
                    counts.joined += 1;
                    edits.push(Edit::new(prev, offset, ""));
                } else if let Some(indent) = self.indent {
                    if &source[start..offset] != indent {
                        counts.indents += 1;
                        edits.push(Edit::new(start, offset, indent));
                    }
                }
                // 实体展开后行内坐标已改变；仅这些行合并成原文坐标的一次替换。
                let mut rendered = decoded;
                if matches!(rendered, Cow::Owned(_)) || self.join_after.is_some() {
                    let mut local = Vec::new();
                    self.inline(&rendered, 0, nl, &mut local, &mut counts);
                    if !local.is_empty() {
                        rendered = Cow::Owned(apply_edits(&rendered, &local)?);
                    }
                    if rendered != body {
                        edits.push(Edit::new(offset, offset + body.len(), rendered.as_ref()));
                    }
                } else {
                    self.inline(body, offset, nl, &mut edits, &mut counts);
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
            counts,
            original: source,
            edits,
            output,
        })
    }

    fn inline(
        &self,
        body: &str,
        base: usize,
        nl: &str,
        edits: &mut Vec<Edit>,
        counts: &mut FormatCounts,
    ) {
        if !self.compact_han
            && !self.normalize_ellipsis
            && !self.normalize_dash
            && !self.normalize_quotes
            && !self.normalize_punct_runs
            && !self.split_sentences
            && !self.restore_mask
            && self.punctuation == Punctuation::Keep
            && self.digits == Punctuation::Keep
            && self.letters == Punctuation::Keep
        {
            return;
        }
        // NG-096/101：与审核/词典修复同一结构保护口径（图片路径/HTML/URL）。
        let protected = crate::epub::protected_path_ranges(body);
        // §8.2：图片引用与成对强调标签整段禁止结构性变换（分句插换行/拆段）。
        // alt/标签内文本可字符转换，但在其内部插换行会切断 `![…](…)` 语法致图片
        // 失效，或把开/闭标签拆到两行致强调消失（NG-096/097）。
        let mut structure_locked = crate::epub::image_ref_ranges(body);
        structure_locked.extend(crate::epub::paired_tag_ranges(body));
        let in_structure = |pos: usize| {
            structure_locked
                .iter()
                .any(|r| r.start <= pos && pos < r.end)
        };
        let quotes = if self.normalize_quotes {
            quote_plan(body, &protected)
        } else {
            Vec::new()
        };
        counts.quotes += quotes.len();
        let mut i = 0;
        while i < body.len() {
            // 受保护结构整段跳过：图片引用语法与路径、HTML 标签、URL 不改写。
            if let Some(skip) = protected_skip(&protected, i) {
                i = skip;
                continue;
            }
            let rest = &body[i..];
            let c = rest.chars().next().unwrap();
            let mut end = i + c.len_utf8();
            let before = body[..i].chars().next_back();
            let after = body[end..].chars().next();
            // 网页地址内的分隔符、查询参数和锚点均当作原文。
            if let Some(skip) = url_span(rest) {
                i += skip;
                continue;
            }
            // 不改写未授权解码或非汉字的十进制实体，避免下一次整理才触发解码。
            if self.digits != Punctuation::Keep && matches!(c, '#' | '＃') {
                let tail = body[end..].trim_start_matches(|v| matches!(v, '0'..='9' | '０'..='９'));
                if tail.len() < body.len() - end {
                    if let Some(after) = tail.strip_prefix([';', '；']) {
                        i = body.len() - after.len();
                        continue;
                    }
                }
            }
            // 第 11 项标点规范化：直引号按行内配对计划转弯引号，与省略号/破折号同阶段
            // （normalize_ellipsis/dash 之后、同一 inline 扫描内）。第 3 项 convert 不含
            // 引号，二者互不冲突；标题行已在 preview 中经 protected() 跳过。
            if let Ok(k) = quotes.binary_search_by_key(&i, |&(pos, _)| pos) {
                edits.push(Edit::new(base + i, base + end, quotes[k].1.to_string()));
                i = end;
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
                        && ![before, next].into_iter().flatten().any(alphanumeric)
                    {
                        let delta = target.chars().count() as i64 - run.chars().count() as i64;
                        if dots {
                            counts.ellipsis += 1;
                            counts.ellipsis_delta += delta;
                        } else {
                            counts.dash += 1;
                            counts.dash_delta += delta;
                        }
                        edits.push(Edit::new(base + i, base + stop, target));
                    }
                    i = stop;
                    continue;
                }
            }
            if self.restore_mask
                && (MASK.contains(&c) || JAM.contains(&c))
                && before.is_some_and(han)
                && after.is_some_and(han)
            {
                counts.masks += 1;
                edits.push(Edit::new(base + i, base + end, ""));
                i = end;
                continue;
            }
            // 连续重复的全角终止标点保守归一为单个（默认关，仅汉字邻接处）。
            if self.normalize_punct_runs && FULL_TERMINAL.contains(&c) {
                let stop = body.len() - rest.trim_start_matches(c).len();
                let run = &body[i..stop];
                if run.chars().count() >= 2 {
                    let next = body[stop..].chars().next();
                    if before.is_some_and(han) || next.is_some_and(han) {
                        counts.punct_runs += 1;
                        counts.punct_runs_delta += 1 - run.chars().count() as i64;
                        edits.push(Edit::new(base + i, base + stop, c.to_string()));
                        i = stop;
                        continue;
                    }
                }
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
                let new = convert(c, before, right, self);
                if new != c {
                    edits.push(Edit::new(base + i, base + end, new.to_string()));
                }
                if self.split_sentences && (new == '。' || c == '。') && !in_structure(i) {
                    // 句末闭引号留在上一段。计划转为闭引号的直引号同样处理，
                    // 并在此发出其转换编辑（主循环随后跳过这些位置，不会重复）。
                    let mut stop = end;
                    for (off, ch) in body[end..].char_indices() {
                        let pos = end + off;
                        if matches!(ch, '’' | '”' | '」' | '』') {
                            stop = pos + ch.len_utf8();
                            continue;
                        }
                        if matches!(ch, '"' | '\'') {
                            if let Ok(k) = quotes.binary_search_by_key(&pos, |&(p, _)| p) {
                                if matches!(quotes[k].1, '’' | '”') {
                                    edits.push(Edit::new(
                                        base + pos,
                                        base + pos + ch.len_utf8(),
                                        quotes[k].1.to_string(),
                                    ));
                                    stop = pos + ch.len_utf8();
                                    continue;
                                }
                            }
                        }
                        break;
                    }
                    end = stop;
                    if end < body.len() && !body[end..].starts_with('。') {
                        let next = if self.indent.is_some() {
                            body.len() - body[end..].trim_start_matches(SPACE).len()
                        } else {
                            end
                        };
                        if self.indent.is_some_and(|s| s != &body[end..next]) {
                            counts.indents += 1;
                        }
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
    fn restore_mask_removes_decorative_jam_but_keeps_interpunct() {
        let opts = FormatOptions {
            restore_mask: true,
            ..Default::default()
        };
        // 方块/波浪装饰干扰符（汉字间）移除。
        let src = "甲▁乙█丙﹏丁〓戊\n买·吐温马克•波罗";
        let p = opts.preview(src).unwrap();
        assert_eq!(p.text(), "甲乙丙丁戊\n买·吐温马克•波罗");
        // 默认关闭不动。
        let off = FormatOptions::default();
        assert_eq!(off.preview(src).unwrap().text(), src);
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
