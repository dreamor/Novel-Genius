//! 分章、正文保护、标题整理和校验共享的行解析器。候选不等于切点，切点也不等于修改许可。
use crate::{
    model::{OwnedBook, OwnedChapter},
    Error, Result,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::LazyLock,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumberStyle {
    #[default]
    Keep,
    Arabic,
    Chinese,
    FullWidth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Volume,
    Chapter,
    Section,
    Preface,
    Extra,
    Epilogue,
    Other,
}

/// 各片段借用原始物理行；名称不含分隔符，但保留括注、标点和内部空白。
#[derive(Debug, Clone)]
pub struct Heading<'a> {
    pub raw: &'a str,
    pub kind: Kind,
    pub prefix: &'a str,
    pub ordinal: &'a str,
    pub number: Option<u64>,
    pub suffix: &'a str,
    pub name: &'a str,
    pub clear: bool,
    pub split: bool,
}

impl Heading<'_> {
    pub fn level(&self) -> u8 {
        match self.kind {
            Kind::Volume => 0,
            Kind::Section => 2,
            _ => 1,
        }
    }

    // 物理标题、展示名、已确认层级三者必须相符；不能根据解析结果覆盖手工结构。
    fn agrees_with(&self, c: &OwnedChapter) -> bool {
        self.clear && c.level == self.level() && c.title.trim() == self.raw.trim()
    }

    // 明确标题后第一条非空行若以同号同类型的章/回起头且紧接文字，
    // 更可能是在叙述本章。保留作正文并提示复核，不合并带分隔符的重号标题。
    pub(crate) fn echoes_chapter(&self, previous: Option<&str>) -> bool {
        self.kind == Kind::Chapter
            && !self.clear
            && self.number.is_some()
            && !self.suffix.is_empty()
            && !self.name.is_empty()
            && !self.name.starts_with(['（', '('])
            && self
                .raw
                .trim()
                .strip_suffix(self.name)
                .is_some_and(|prefix| prefix.ends_with(self.suffix))
            && previous.and_then(parse).is_some_and(|h| {
                h.clear
                    && h.kind == Kind::Chapter
                    && h.suffix == self.suffix
                    && h.number == self.number
            })
    }

    fn with_name(&self, mut title: String) -> String {
        if !self.name.is_empty() {
            // 句式副标题必须保留显式分隔，否则再导入时会被当成正文。
            title.push(if self.name.ends_with('。') {
                '：'
            } else {
                ' '
            });
            title.push_str(self.name);
        }
        title
    }

    fn normalized(&self, style: NumberStyle) -> String {
        let ordinal = match (style, self.number) {
            (NumberStyle::Keep, _) | (_, None) => self.ordinal.to_owned(),
            (NumberStyle::Arabic, Some(n)) => n.to_string(),
            (NumberStyle::FullWidth, Some(n)) => n
                .to_string()
                .bytes()
                .map(|b| char::from_u32('０' as u32 + u32::from(b - b'0')).unwrap())
                .collect(),
            (NumberStyle::Chinese, Some(n)) => chinese(n),
        };
        self.with_name(format!("{}{ordinal}{}", self.prefix, self.suffix))
    }
}

const DIGITS: [char; 10] = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
const LARGE: [(char, u64); 4] = [
    ('京', 10_000_000_000_000_000),
    ('兆', 1_000_000_000_000),
    ('亿', 100_000_000),
    ('万', 10_000),
];

fn chinese(n: u64) -> String {
    if n == 0 {
        return "零".into();
    }
    let mut out = String::new();
    let mut zero = false;
    for (unit, base) in LARGE.into_iter().chain([(' ', 1)]) {
        let group = n / base % 10_000;
        for (place, suffix) in [(1000, "千"), (100, "百"), (10, "十"), (1, "")] {
            let d = (group / place % 10) as usize;
            if d == 0 {
                zero = !out.is_empty();
                continue;
            }
            if zero {
                out.push('零');
                zero = false;
            }
            if !(d == 1 && place == 10 && out.is_empty()) {
                out.push(DIGITS[d]);
            }
            out.push_str(suffix);
        }
        if group != 0 && base > 1 {
            out.push(unit);
        }
    }
    out
}

fn digit(c: char) -> Option<u64> {
    match c {
        '0'..='9' => Some(c as u64 - '0' as u64),
        '０'..='９' => Some(c as u64 - '０' as u64),
        '〇' | '○' => Some(0),
        '两' | '兩' => Some(2),
        _ => DIGITS.iter().position(|&d| c == d).map(|d| d as u64),
    }
}

fn number(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    if s.chars().all(|c| digit(c).is_some()) {
        return s
            .chars()
            .try_fold(0u64, |n, c| n.checked_mul(10)?.checked_add(digit(c)?));
    }
    // 带单位的数须可往返；“一百二”、重复单位、溢出等歧义留给人工。
    let s = s
        .replace(['两', '兩'], "二")
        .replace(['〇', '○'], "零")
        .replace('萬', "万")
        .replace('億', "亿");
    let s = if s.starts_with("一十") {
        &s['一'.len_utf8()..]
    } else {
        &s
    };
    let (mut total, mut group, mut pending) = (0u64, 0u64, 0u64);
    for c in s.chars() {
        if let Some(d) = digit(c) {
            pending = d;
            continue;
        }
        if let Some((_, base)) = LARGE.iter().find(|(u, _)| *u == c) {
            total = total.checked_add((group + pending).checked_mul(*base)?)?;
            group = 0;
        } else {
            let factor = match c {
                '十' => 10,
                '百' => 100,
                '千' => 1000,
                _ => return None,
            };
            group += pending.max(1) * factor;
        }
        pending = 0;
    }
    let value = total.checked_add(group + pending)?;
    (chinese(value) == s).then_some(value)
}

const NUM: &str = "[0-9０-９零〇○一二三四五六七八九十百千万萬亿億兆京两兩]+";
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
    r"^(?:(第)\s*({NUM})\s*([章节節卷回篇部集])|(卷)\s*({NUM})|((?i:chapter|volume|part))\s*([0-9０-９]+)\b|(序章|序言|序|前言|楔子|番外|尾声|尾聲|后记|後記|终章|終章|附录|附錄)(?:\s+|[：:]|$))"
)).unwrap()
});
static CANDIDATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(【|第[.．]?\s*)?({NUM})([.．]?[章节節回]|[、.．]|\s+|$)"
    ))
    .unwrap()
});

/// 分析一条物理行。可疑格式也受排版保护，但不擅自补“第/章”或拆开正文。
pub fn parse(raw: &str) -> Option<Heading<'_>> {
    let line = raw.trim();
    // 大部分正文行无需进入正则；候选首字与下方两种语法保持一致。
    let first = line.chars().next()?;
    if !"第卷序前楔番尾后後终終附【CcVvPp十百千万萬亿億兆京".contains(first)
        && digit(first).is_none()
    {
        return None;
    }
    if line.contains(['\r', '\n']) {
        return None;
    }
    let Some(m) = TITLE.captures(line) else {
        return candidate(raw, line);
    };
    let part = |i| m.get(i).map_or("", |m| m.as_str());
    let (prefix, ordinal, suffix, kind) = if m.get(1).is_some() {
        let kind = match part(3) {
            "卷" | "部" | "篇" | "集" => Kind::Volume,
            "节" | "節" => Kind::Section,
            _ => Kind::Chapter,
        };
        (part(1), part(2), part(3), kind)
    } else if m.get(4).is_some() {
        (part(4), part(5), "", Kind::Volume)
    } else if m.get(6).is_some() {
        let kind = if part(6).eq_ignore_ascii_case("chapter") {
            Kind::Chapter
        } else {
            Kind::Volume
        };
        (part(6), part(7), "", kind)
    } else {
        let kind = match part(8) {
            "番外" => Kind::Extra,
            "后记" | "後記" | "尾声" | "尾聲" | "终章" | "終章" => Kind::Epilogue,
            "附录" | "附錄" => Kind::Other,
            _ => Kind::Preface,
        };
        (part(8), "", "", kind)
    };
    let end = if ordinal.is_empty() {
        prefix.len()
    } else {
        m.get(0)?.end()
    };
    let rest = &line[end..];
    let tail = rest.trim_start();
    if line.ends_with('。') && !tail.starts_with(['：', ':']) {
        return None;
    }
    let name = tail
        .strip_prefix(['：', ':', '、'])
        .unwrap_or(tail)
        .trim_start();
    let number = number(ordinal);
    // 缩进的“番外：…”等也可能只是正文标签；保护但不切分。英文保留既有切点。
    let split = !ordinal.is_empty() || name.is_empty() || raw.starts_with(line);
    let separated = rest.is_empty()
        || rest.len() != tail.len()
        || tail.starts_with(['：', ':', '、', '（', '(']);
    let clear = split
        && separated
        && (ordinal.is_empty() || number.is_some())
        && m.get(6).is_none()
        && !name.starts_with(['：', ':', '、'])
        && name.chars().take(81).count() <= 80;
    Some(Heading {
        raw,
        kind,
        prefix,
        ordinal,
        number,
        suffix,
        name,
        clear,
        split,
    })
}

fn candidate<'a>(raw: &'a str, line: &'a str) -> Option<Heading<'a>> {
    let m = CANDIDATE.captures(line)?;
    let prefix = m.get(1).map_or("", |m| m.as_str());
    let ordinal = m.get(2)?.as_str();
    let suffix = m.get(3)?.as_str();
    let number = number(ordinal)?;
    let rest = &line[m.get(0)?.end()..];
    let name = if prefix == "【" {
        rest.strip_suffix('】')?
    } else {
        rest
    }
    .trim();
    if name.ends_with('。') || name.chars().take(81).count() > 80 {
        return None;
    }
    if prefix.is_empty() {
        if suffix.ends_with(['章', '节', '節', '回']) {
            // 避免把“一回头”“一节课”等正文作为候选。
            if !rest.is_empty()
                && !rest.starts_with(char::is_whitespace)
                && !rest.starts_with(['：', ':', '、'])
            {
                return None;
            }
        } else if !ordinal.starts_with(['0', '０'])
            || ordinal.chars().count() < 3
            || name.is_empty()
        {
            return None;
        }
    }
    Some(Heading {
        raw,
        kind: Kind::Other,
        prefix,
        ordinal,
        number: Some(number),
        suffix,
        name,
        clear: false,
        split: false,
    })
}

/// 正文格式器的保护集合，是默认分章集合的超集。
pub fn is_heading(line: &str) -> bool {
    parse(line).is_some()
}

/// 检测同一物理行内拼接的多个明确标题，返回各标题前缀的字节区间（相对入参 `line`）。
///
/// 保守策略（绝不自动拆行）：
/// - 仅在行首或空白边界处尝试 [`parse`]，且只计 `clear` 的明确标题；
///   低置信度候选（裸数字等）不参与，避免把正文误判为标题。
/// - 散文如「见第1章或第2章」中，标题前无空白边界，故返回空。
/// - 返回 ≥2 个区间才表示「行内多标题」；普通单标题行返回 1 个，调用方据此判断。
///
/// 区间为标题前缀（如「第1章」「楔子」），不含其后的标题名或正文。
pub fn detect_inline_titles(line: &str) -> Vec<Range<usize>> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let base = line.len() - line.trim_start().len();
    // 候选起点：行首与每个空白字符之后的位置。
    let mut boundaries = vec![0usize];
    for (i, c) in trimmed.char_indices() {
        if c.is_whitespace() {
            let next = i + c.len_utf8();
            if next < trimmed.len() {
                boundaries.push(next);
            }
        }
    }
    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut last_end = 0usize;
    for p in boundaries {
        if p < last_end {
            continue;
        }
        let sub = &trimmed[p..];
        let Some(h) = parse(sub) else { continue };
        if !h.clear {
            continue;
        }
        // clear ⇒ TITLE 必匹配（候选恒为 clear=false）。
        let Some(m) = TITLE.captures(sub) else {
            continue;
        };
        let Some(whole) = m.get(0) else { continue };
        // 特殊前缀分支（序章/楔子…）会吞掉尾随空白，去除以仅保留前缀词。
        let end = sub[..whole.end()].trim_end().len();
        if end == 0 {
            continue;
        }
        spans.push(base + p..base + p + end);
        last_end = p + end;
    }
    spans
}

/// 行内是否拼接了 2 个及以上明确标题。
pub fn has_inline_titles(line: &str) -> bool {
    detect_inline_titles(line).len() >= 2
}

/// 辅助拆分：把拼接了 2 个及以上明确标题的物理行，在各标题前插入换行，
/// 使每个标题成为独立行首，便于后续按标题分章。
///
/// 保守保证：
/// - 仅处理 [`detect_inline_titles`] 返回 ≥2 个区间的行；普通行原样保留。
/// - 只**插入**换行符，绝不删除或替换任何原有字符（去掉换行后与原文逐字一致）。
/// - 已在行首（偏移 0）或前一字符已是换行的标题前不再重复插换行。
///
/// 这是纯文本变换，是否分章由调用方预览确认；本函数不改变章节结构。
pub fn break_inline_titles(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let spans = detect_inline_titles(line);
        if spans.len() < 2 {
            out.push_str(line);
            continue;
        }
        let mut last = 0;
        for sp in &spans {
            out.push_str(&line[last..sp.start]);
            if sp.start > 0 && !line[..sp.start].ends_with('\n') {
                out.push('\n');
            }
            last = sp.start;
        }
        out.push_str(&line[last..]);
    }
    out
}

pub(crate) fn ending(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

fn confirmed(c: &OwnedChapter) -> Option<Heading<'_>> {
    parse(c.heading.as_deref()?).filter(|h| h.agrees_with(c))
}

/// 仅规范明确的物理标题，不从正文或自动生成的展示名推测标题。
pub fn normalize(book: &mut OwnedBook, style: NumberStyle) -> Result<()> {
    for c in &mut book.chapters {
        if let Some(h) = confirmed(c) {
            let title = h.normalized(style);
            c.heading = Some(format!("{title}{}", ending(h.raw)));
            c.title = title;
        }
    }
    Ok(())
}

/// 显式重编号只消费章/回，保留原类型；节是下一级，卷、序、番外、手工边界不消费章号。
pub fn renumber(book: &mut OwnedBook, start: u64, reset_per_volume: bool) -> Result<()> {
    renumber_with(book, start, reset_per_volume, "第", "章")
}

pub(crate) fn renumber_with(
    book: &mut OwnedBook,
    start: u64,
    reset: bool,
    prefix: &str,
    suffix: &str,
) -> Result<()> {
    if prefix.contains(['\r', '\n']) || suffix.contains(['\r', '\n']) {
        return Err(Error::Book("编号不能包含换行".into()));
    }
    let mut next = Some(start);
    let mut edits = Vec::new();
    for (i, c) in book.chapters.iter().enumerate() {
        if c.level == 0 && reset {
            next = Some(start);
        }
        let Some(h) = confirmed(c).filter(|h| h.kind == Kind::Chapter) else {
            continue;
        };
        let n = next.ok_or_else(|| Error::Book("章节序号溢出".into()))?;
        let suffix = if suffix == "章" { h.suffix } else { suffix };
        let title = h.with_name(format!("{prefix}{n}{suffix}"));
        edits.push((i, title, ending(h.raw)));
        next = n.checked_add(1);
    }
    for (i, title, eol) in edits {
        let c = &mut book.chapters[i];
        c.heading = Some(format!("{title}{eol}"));
        c.title = title;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum IssueKind {
    DuplicateNumber,
    OutOfOrder,
    MissingNumber,
    DuplicateTitle,
    Empty,
    TooShort,
    TooLong,
    LowConfidence,
    NonStandard,
    PossibleAd,
    Pinyin,
    /// 同一物理行内出现 2 个及以上明确标题（如「第1章 起 第2章 承」）。
    /// 仅检测提示，绝不自动拆行；拆分须用户预览确认。
    InlineTitles,
}

impl IssueKind {
    /// 中文类别名（报告/清单展示用）。
    pub fn label(self) -> &'static str {
        match self {
            IssueKind::DuplicateNumber => "重号",
            IssueKind::OutOfOrder => "倒序",
            IssueKind::MissingNumber => "缺号区间",
            IssueKind::DuplicateTitle => "重复标题",
            IssueKind::Empty => "空章",
            IssueKind::TooShort => "过短",
            IssueKind::TooLong => "过长",
            IssueKind::LowConfidence => "低置信度",
            IssueKind::NonStandard => "标题不规范",
            IssueKind::PossibleAd => "疑似广告",
            IssueKind::Pinyin => "疑似拼音",
            IssueKind::InlineTitles => "行内多标题",
        }
    }
}

/// 带声调的拼音字母（含 ü 与四声）。仅用于审阅提示，绝不自动替换。
const TONED: [char; 25] = [
    'ā', 'á', 'ǎ', 'à', 'ē', 'é', 'ě', 'è', 'ī', 'í', 'ǐ', 'ì', 'ō', 'ó', 'ǒ', 'ò', 'ū', 'ú', 'ǔ',
    'ù', 'ǖ', 'ǘ', 'ǚ', 'ǜ', 'ü',
];

fn pinyin_letter(c: char) -> bool {
    c.is_ascii_lowercase() || TONED.contains(&c)
}

/// 找出含声调符号的拼音音节字节区间（如 dēng、sè、xìng）。
/// 要求至少一个声调字母，避免把普通英文单词误判为拼音。
pub fn pinyin_spans(s: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = None;
    let mut toned = false;
    for (i, c) in s.char_indices() {
        if pinyin_letter(c) {
            if start.is_none() {
                start = Some(i);
                toned = false;
            }
            toned |= TONED.contains(&c);
        } else if let Some(a) = start.take() {
            if toned && i - a <= 12 {
                out.push(a..i);
            }
        }
    }
    if let Some(a) = start {
        if toned && s.len() - a <= 12 {
            out.push(a..s.len());
        }
    }
    out
}

/// 坐标仅在分析时的书籍版本内有效；range 为 to_text 中的 UTF-8 字节区间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub index: usize,
    pub range: Range<usize>,
    pub kind: IssueKind,
    pub message: String,
}

/// 以原书位置标识每一项（重号、同名、相同正文也保持独立），不改变存档结构。
#[derive(Debug)]
pub struct Entry<'a> {
    pub index: usize,
    pub volume: Option<usize>,
    pub range: Range<usize>,
    pub heading: Option<Heading<'a>>,
    pub chars: usize,
}

pub fn entries(book: &OwnedBook) -> Vec<Entry<'_>> {
    let mut offset = 0;
    let mut volume = None;
    book.chapters
        .iter()
        .enumerate()
        .map(|(index, c)| {
            if c.level == 0 {
                volume = Some(index);
            }
            let range = offset..offset + c.heading.as_ref().map_or(0, String::len);
            offset = range.end + c.body.len();
            Entry {
                index,
                volume,
                range,
                heading: c.heading.as_deref().and_then(parse),
                chars: c.body.chars().filter(|ch| !ch.is_whitespace()).count(),
            }
        })
        .collect()
}

impl Entry<'_> {
    fn issue(&self, kind: IssueKind, message: String) -> Issue {
        Issue {
            index: self.index,
            kind,
            message,
            range: self.range.clone(),
        }
    }
}

#[derive(Default)]
struct Sequence {
    last: Option<u64>,
    positions: BTreeMap<u64, Vec<usize>>,
}

impl Sequence {
    fn record(&mut self, n: u64, entry: &Entry<'_>, issues: &mut Vec<Issue>) {
        if let Some(prev) = self.last.filter(|&p| p > n) {
            issues.push(entry.issue(
                IssueKind::OutOfOrder,
                format!("倒序：{prev}→{n}，请核对原文顺序"),
            ));
        }
        self.last = Some(n);
        self.positions.entry(n).or_default().push(entry.index);
    }

    fn finish(&mut self, entries: &[Entry<'_>], issues: &mut Vec<Issue>) {
        // 只比较去重后的相邻键，不枚举缺失序号，也不假定摘录从 1 开始。
        let mut previous = None;
        for (n, positions) in std::mem::take(&mut self.positions) {
            let entry = &entries[positions[0]];
            if let Some(prev) = previous {
                if n - prev > 1 {
                    let gap = if n - prev == 2 {
                        format!("{}", prev + 1)
                    } else {
                        format!("{}–{}", prev + 1, n - 1)
                    };
                    issues.push(
                        entry.issue(IssueKind::MissingNumber, format!("缺号：{gap}，请核对目录")),
                    );
                }
            }
            if positions.len() > 1 {
                let list = positions
                    .iter()
                    .map(|i| (i + 1).to_string())
                    .collect::<Vec<_>>()
                    .join("、");
                issues.push(entry.issue(
                    IssueKind::DuplicateNumber,
                    format!("重号：{n}（第 {list} 项），请比较正文"),
                ));
            }
            previous = Some(n);
        }
        self.last = None;
    }
}

/// 只读检查。卷内章/回共用序列，节按章重置；不根据告警自动删除或补齐任何章节。
pub fn analyze(book: &OwnedBook) -> Vec<Issue> {
    use IssueKind::*;
    let entries = entries(book);
    let mut issues = Vec::new();
    let mut chapters = Sequence::default();
    let mut sections = Sequence::default();
    let mut titles = HashMap::new();
    let mut section_titles = HashMap::new();
    for entry in &entries {
        let c = &book.chapters[entry.index];
        if c.level == 0
            || entry
                .heading
                .as_ref()
                .is_some_and(|h| h.kind == Kind::Chapter)
        {
            sections.finish(&entries, &mut issues);
            section_titles.clear();
        }
        if c.level == 0 {
            chapters.finish(&entries, &mut issues);
            titles.clear();
        } else if c.heading.is_some() {
            let title = c.title.trim();
            let scope = if c.level == 2 {
                &mut section_titles
            } else {
                &mut titles
            };
            let count = scope.entry(title).or_insert(0usize);
            *count += 1;
            if *count == 2 {
                issues.push(entry.issue(
                    DuplicateTitle,
                    format!("同标题：「{title}」重复，请比较正文"),
                ));
            }
            let n = entry.chars;
            let size = match n {
                0 => Some((Empty, "空章")),
                1..100 => Some((TooShort, "过短")),
                20_001.. => Some((TooLong, "过长")),
                _ => None,
            };
            if let Some((kind, label)) = size {
                issues.push(entry.issue(kind, format!("「{title}」{label}（{n} 字）")));
            }
        }
        if let Some(h) = &entry.heading {
            if let Some(n) = h.number {
                match h.kind {
                    Kind::Chapter => chapters.record(n, entry, &mut issues),
                    Kind::Section => sections.record(n, entry, &mut issues),
                    _ => (),
                }
            }
            if !h.agrees_with(c) {
                issues.push(entry.issue(LowConfidence, "低置信度标题，请核对切点与标题行".into()));
            } else if h.raw.trim_end_matches(['\r', '\n']) != h.normalized(NumberStyle::Keep) {
                issues.push(entry.issue(NonStandard, "标题间距或分隔不规范".into()));
            }
            if ["求票", "求月票", "求推荐", "字数", "更新时间", "求订阅"]
                .iter()
                .any(|s| h.name.contains(s))
            {
                issues
                    .push(entry.issue(PossibleAd, "标题可能混有广告或更新信息，仅建议复核".into()));
            }
        } else if c.heading.is_some() {
            issues.push(entry.issue(LowConfidence, "低置信度：自定义或手工标题".into()));
        }
        // 低置信度候选不参与分章；给出所在章和精确行范围，便于用户逐一确认。
        let mut offset = entry.range.end;
        for line in c.body.split_inclusive('\n') {
            if parse(line).is_some_and(|h| {
                !h.split
                    || (h.echoes_chapter(c.heading.as_deref())
                        && c.body[..offset - entry.range.end].trim().is_empty())
            }) {
                issues.push(Issue {
                    index: entry.index,
                    range: offset..offset + line.len(),
                    kind: LowConfidence,
                    message: "低置信度：正文中可能有未分章标题".into(),
                });
            }
            let inline = detect_inline_titles(line);
            if inline.len() >= 2 {
                issues.push(Issue {
                    index: entry.index,
                    range: offset + inline[0].start..offset + line.trim_end().len(),
                    kind: InlineTitles,
                    message: format!(
                        "行内疑似 {} 个标题拼接，仅提示，请预览确认拆分",
                        inline.len()
                    ),
                });
            }
            offset += line.len();
        }
        let py = pinyin_spans(&c.body);
        if !py.is_empty() {
            issues.push(Issue {
                index: entry.index,
                range: py[0].clone(),
                kind: Pinyin,
                message: format!("疑似拼音 {} 处，仅审阅，不自动替换", py.len()),
            });
        }
    }
    chapters.finish(&entries, &mut issues);
    sections.finish(&entries, &mut issues);
    issues.sort_by_key(|i| (i.index, i.range.start));
    issues
}

/// 显式设置物理标题两侧的空行数。仅动边缘空白行，不把空行放入标题或目录。
/// 不为首尾凭空加空行；相邻空章的共享间隙取两侧要求的最大值。
pub fn set_spacing(book: &mut OwnedBook, before: usize, after: usize) -> Result<()> {
    if before.max(after) > 1000 {
        return Err(Error::Book("章前后空行数不能超过 1000".into()));
    }
    for i in 0..book.chapters.len() {
        let right = book.chapters.get(i + 1).and_then(|c| c.heading.as_deref());
        let c = &book.chapters[i];
        let left = c.heading.as_deref();
        if left.is_none() && right.is_none() {
            continue;
        }
        let eol = [left, right]
            .into_iter()
            .flatten()
            .map(ending)
            .find(|s| !s.is_empty())
            .unwrap_or("\n");
        let mut body = c.body.as_str();
        if left.is_some() {
            while let Some((line, rest)) = body.split_once('\n') {
                if !line.trim().is_empty() {
                    break;
                }
                body = rest;
            }
        }
        if right.is_some() {
            let mut end = body.len();
            while end > 0 {
                let line = body[..end].strip_suffix('\n').unwrap_or(&body[..end]);
                let start = line.rfind('\n').map_or(0, |p| p + 1);
                if !line[start..].trim().is_empty() {
                    break;
                }
                end = start;
            }
            body = &body[..end];
        }
        let mut out = String::new();
        if body.trim().is_empty() {
            if left.is_some() && right.is_some() {
                out.push_str(&eol.repeat(before.max(after)));
            }
        } else {
            if left.is_some() {
                out.push_str(&eol.repeat(after));
            }
            out.push_str(body);
            if right.is_some() {
                if !out.ends_with('\n') {
                    out.push_str(eol);
                }
                out.push_str(&eol.repeat(before));
            }
        }
        book.chapters[i].body = out;
    }
    Ok(())
}

struct Unit {
    number: u64,
    position: usize,
    nodes: Vec<OwnedChapter>,
}

fn emit_sorted(units: &mut Vec<Unit>, out: &mut Vec<OwnedChapter>) -> usize {
    units.sort_by_key(|unit| unit.number);
    let mut moved = 0;
    for (pos, mut unit) in units.drain(..).enumerate() {
        moved += usize::from(pos != unit.position);
        // 原末章/末节移入书中：正文结束或仅标题两种情况都要独立成行。
        if let Some(last) = out.last_mut().filter(|_| pos > 0) {
            let heading = last.heading.as_mut().unwrap(); // 排序段内均为已确认的物理标题
            let eol = [heading.as_str(), unit.nodes[0].heading.as_deref().unwrap()]
                .into_iter()
                .map(ending)
                .find(|s| !s.is_empty())
                .unwrap_or("\n");
            let tail = if last.body.is_empty() {
                heading
            } else {
                &mut last.body
            };
            if !tail.ends_with('\n') {
                tail.push_str(eol);
            }
        }
        out.append(&mut unit.nodes);
    }
    moved
}

/// 只在连续的明确章/回之间稳定重排；带不确定子节的整棵子树也作为锚点。
/// 返回发生位移的单元数。除补齐新边界的行尾外，不改写正文。
pub fn reorder(book: &mut OwnedBook) -> Result<usize> {
    let mut out = Vec::with_capacity(book.chapters.len());
    let mut chapters = std::mem::take(&mut book.chapters).into_iter().peekable();
    let mut units = Vec::new();
    let mut moved = 0;
    while let Some(c) = chapters.next() {
        let mut number = confirmed(&c)
            .filter(|h| h.kind == Kind::Chapter)
            .and_then(|h| h.number);
        let mut nodes = vec![c];
        while let Some(child) = chapters.next_if(|c| c.level >= 2) {
            if confirmed(&child).is_none_or(|h| h.kind != Kind::Section) {
                number = None;
            }
            nodes.push(child);
        }
        if let Some(number) = number {
            units.push(Unit {
                number,
                position: units.len(),
                nodes,
            });
        } else {
            moved += emit_sorted(&mut units, &mut out);
            out.append(&mut nodes);
        }
    }
    moved += emit_sorted(&mut units, &mut out);
    book.chapters = out;
    Ok(moved)
}

/// 仅将同父节点、非空、明确的叶子章/节列为可删除候选，物理标题与正文均须完全相同。
pub fn duplicate_exact(book: &OwnedBook) -> Vec<Vec<usize>> {
    let mut groups = HashMap::new();
    let mut volume = None;
    let mut chapter = None;
    for (i, c) in book.chapters.iter().enumerate() {
        let parent = match c.level {
            0 => {
                volume = Some(i);
                chapter = None;
                continue;
            }
            1 => {
                chapter = Some(i);
                volume
            }
            2 if chapter.is_some() => chapter,
            _ => continue,
        };
        if book.chapters.get(i + 1).is_some_and(|n| n.level > c.level) || c.body.trim().is_empty() {
            continue;
        }
        let Some(h) = confirmed(c).filter(|h| matches!(h.kind, Kind::Chapter | Kind::Section))
        else {
            continue;
        };
        groups
            .entry((parent, c.level, &c.title, h.raw, &c.body))
            .or_insert_with(Vec::new)
            .push(i);
    }
    let mut out: Vec<_> = groups.into_values().filter(|v| v.len() > 1).collect();
    out.sort_unstable();
    out
}

/// 导出章节标题列表（对应 txtFormat「导出章节标题列表」与顺序列 `???` 告警）。
/// 每行：`顺序<TAB>标题<TAB>字数<TAB>检查`，有重复/缺号/倒序/空章/过短过长/不规范时标记 `???`。
pub fn export_list(book: &OwnedBook) -> String {
    let issues = analyze(book);
    let mut flagged: HashMap<usize, Vec<String>> = HashMap::new();
    for issue in &issues {
        use IssueKind::*;
        let risky = matches!(
            issue.kind,
            DuplicateNumber
                | DuplicateTitle
                | OutOfOrder
                | MissingNumber
                | Empty
                | TooShort
                | TooLong
                | NonStandard
        );
        if risky {
            flagged
                .entry(issue.index)
                .or_default()
                .push(issue.message.clone());
        }
    }
    let mut out = String::from("顺序\t标题\t字数\t检查\n");
    for entry in entries(book) {
        let ord = entry
            .heading
            .as_ref()
            .and_then(|h| h.number)
            .map_or_else(String::new, |n| n.to_string());
        let title = book.chapters[entry.index].title.replace(['\r', '\n'], " ");
        let mark = match flagged.get(&entry.index) {
            Some(v) => format!("??? {}", v.join("；").replace(['\r', '\n'], " ")),
            None => String::new(),
        };
        out.push_str(&format!("{}\t{}\t{}\t{}\n", ord, title, entry.chars, mark));
    }
    for group in duplicate_exact(book) {
        let list = group
            .iter()
            .map(|i| (i + 1).to_string())
            .collect::<Vec<_>>()
            .join("、");
        out.push_str(&format!("\n完全重复的章（第 {list} 项）：仅建议人工核对\n"));
    }
    out
}
