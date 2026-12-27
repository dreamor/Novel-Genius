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

pub(crate) fn ending(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

/// 仅规范明确的物理标题，不从正文或自动生成的展示名推测标题。
pub fn normalize(book: &mut OwnedBook, style: NumberStyle) -> Result<()> {
    for c in &mut book.chapters {
        let Some(h) = c.heading.as_deref().and_then(parse) else {
            continue;
        };
        if h.clear && c.title.trim() == h.raw.trim() {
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
        let Some(h) = c.heading.as_deref().and_then(parse) else {
            continue;
        };
        if c.level != 1 || !h.clear || h.kind != Kind::Chapter || c.title.trim() != h.raw.trim() {
            continue;
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
            if !h.clear || c.title.trim() != h.raw.trim() {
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
            if parse(line).is_some_and(|h| !h.split) {
                issues.push(Issue {
                    index: entry.index,
                    range: offset..offset + line.len(),
                    kind: LowConfidence,
                    message: "低置信度：正文中可能有未分章标题".into(),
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

fn emit_sorted(
    units: &[(Option<u64>, Vec<usize>)],
    book: &OwnedBook,
    out: &mut Vec<OwnedChapter>,
    moved: &mut usize,
) {
    if units.is_empty() {
        return;
    }
    let mut order: Vec<usize> = (0..units.len()).collect();
    // 章号升序；重号保持原相对顺序（sort_by_key 稳定）。
    order.sort_by_key(|&k| (units[k].0.unwrap_or(u64::MAX), k));
    for (pos, &k) in order.iter().enumerate() {
        if pos != k {
            *moved += 1;
        }
        for &idx in &units[k].1 {
            out.push(book.chapters[idx].clone());
        }
    }
}

/// 按解析出的章号稳定重排卷内章/回（对应 txtFormat「重排章节顺序」）。
/// 卷、序/番外/手工边界等无编号章作为锚点不移动；节随所属章移动；重号保持原相对顺序。
/// 只移动整章（标题+正文），不改写任何正文；返回发生位移的单元数。
pub fn reorder(book: &mut OwnedBook) -> Result<usize> {
    let n = book.chapters.len();
    let mut out = Vec::with_capacity(n);
    let mut moved = 0;
    let mut i = 0;
    while i < n {
        if book.chapters[i].level == 0 {
            out.push(book.chapters[i].clone());
            i += 1;
            continue;
        }
        let start = i;
        while i < n && book.chapters[i].level != 0 {
            i += 1;
        }
        let seg = &book.chapters[start..i];
        let mut units: Vec<(Option<u64>, Vec<usize>)> = Vec::new();
        let mut anchor: Option<Vec<usize>> = None;
        for (k, c) in seg.iter().enumerate() {
            let idx = start + k;
            if c.level == 2 && !units.is_empty() && anchor.is_none() {
                units.last_mut().unwrap().1.push(idx);
                continue;
            }
            let num = c
                .heading
                .as_deref()
                .and_then(parse)
                .filter(|h| h.kind == Kind::Chapter)
                .and_then(|h| h.number);
            if num.is_some() {
                if let Some(a) = anchor.take() {
                    out.extend(a.iter().map(|&j| book.chapters[j].clone()));
                }
                units.push((num, vec![idx]));
            } else {
                emit_sorted(&units, book, &mut out, &mut moved);
                units.clear();
                anchor.get_or_insert_with(Vec::new).push(idx);
            }
        }
        emit_sorted(&units, book, &mut out, &mut moved);
        if let Some(a) = anchor {
            out.extend(a.iter().map(|&j| book.chapters[j].clone()));
        }
    }
    book.chapters = out;
    Ok(moved)
}

/// 找出标题与正文完全相同的重复章下标组（仅建议，不自动删除）。
pub fn duplicate_exact(book: &OwnedBook) -> Vec<Vec<usize>> {
    let mut groups: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (i, c) in book.chapters.iter().enumerate() {
        groups
            .entry((c.title.trim(), c.body.as_str()))
            .or_default()
            .push(i);
    }
    let mut out: Vec<Vec<usize>> = groups
        .into_values()
        .filter(|v| v.len() > 1)
        .map(|mut v| {
            v.sort_unstable();
            v
        })
        .collect();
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
