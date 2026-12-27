//! 校对审阅辅助：错字更正词表导入与拼音还原建议。
//!
//! 本模块只做**审阅提示**，不自动改写正文（见 docs/02-工程分析与后续规划.md
//! 「多音、同音只审阅，确认词表才能修改」）：
//! - [`parse_pairs`] 读取 txtFormat `replace.txt` / `custerr.txt` 风格的更正词表，
//!   供预览层逐条确认后再决定是否替换。
//! - [`pinyin_suggestions`] 对带声调的完整拼音音节给出最常见汉字建议，
//!   同音多字一律标注「需人工确认」，绝不自动替换。
//!
//! 拼音边界逻辑与 `heading::pinyin_spans` 保持一致，但在此独立实现，
//! 使本模块零 crate 内依赖，可单独编译与单测。

use std::collections::HashSet;
use std::ops::Range;

/// 解析更正词表。兼容四种常见写法：
/// 1. 每行 `错\t正`（制表符分隔）；
/// 2. 每行 `错=正`（等号分隔）；
/// 3. 每行 `错 正`（空白分隔，恰好两个词）；
/// 4. 两行一组：第一行错词、第二行正词（均为单词）。
///
/// 去除 BOM、空行与 `#` 注释；错词与正词均须非空且互不相同。
/// 同一错词以**首次出现**的更正为准（去重并消解冲突），保持原始顺序。
/// 含三个及以上空白分隔词、或悬挂的单行视为歧义/残缺，保守跳过。
pub fn parse_pairs(content: &str) -> Vec<(String, String)> {
    // 仅归一化词表自身的行尾；不改动错词/正词内部的字面空白。
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let content = content.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = content
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .peekable();

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |wrong: &str, right: &str| {
        if !wrong.is_empty() && !right.is_empty() && wrong != right && seen.insert(wrong.to_owned())
        {
            out.push((wrong.to_owned(), right.to_owned()));
        }
    };

    while let Some(line) = lines.next() {
        // 制表符优先，其次等号；右侧可含字面 '=' 或空白，按原样保留。
        if let Some((a, b)) = line.split_once('\t').or_else(|| line.split_once('=')) {
            add(a.trim(), b.trim());
            continue;
        }
        let mut words = line.split_whitespace();
        let first = words.next().expect("非空行至少有一个词");
        match words.next() {
            // 恰好两个词：行内空白分隔对。
            Some(second) if words.next().is_none() => add(first, second),
            // 三个及以上词：歧义，不猜测。
            Some(_) => {}
            // 单词：尝试与下一单词行组成两行一组。
            None => {
                if lines.peek().is_some_and(|next| is_single_word(next)) {
                    let right = lines.next().expect("peek 已确认存在");
                    add(first, right);
                }
            }
        }
    }
    out
}

/// 下一行是否也是无分隔符的单词（两行一组的正词行）。
fn is_single_word(line: &str) -> bool {
    !line.contains(['\t', '=']) && line.split_whitespace().count() == 1
}

/// 带声调的拼音字母（含 ü 与四声），与 `heading::pinyin_spans` 完全一致。
const TONED: [char; 25] = [
    'ā', 'á', 'ǎ', 'à', 'ē', 'é', 'ě', 'è', 'ī', 'í', 'ǐ', 'ì', 'ō', 'ó', 'ǒ', 'ò', 'ū', 'ú', 'ǔ',
    'ù', 'ǖ', 'ǘ', 'ǚ', 'ǜ', 'ü',
];

fn pinyin_letter(c: char) -> bool {
    c.is_ascii_lowercase() || TONED.contains(&c)
}

/// 找出含声调符号的拼音音节字节区间。要求至少一个声调字母且长度 ≤12 字节，
/// 避免把普通英文单词误判为拼音。逻辑独立实现，与 heading 保持一致。
fn toned_spans(s: &str) -> Vec<Range<usize>> {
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

/// 保守的带声调拼音 → 最常见汉字对照表（32 个常见音节）。
/// 同音多字仅取一个最常用者，注释列出主要候选；最终一律需人工确认。
/// 轻声 `ma` 在表内仅作对照：当前「必须含声调」门槛下不会触发，
/// 以免把英文 `ma` 等误判为拼音。
const PINYIN_MAP: &[(&str, &str)] = &[
    ("dēng", "灯"), // 灯/登/蹬
    ("sè", "色"),   // 色/涩/瑟
    ("xìng", "性"), // 性/姓/幸
    ("mā", "妈"),   // 妈/抹
    ("ma", "吗"),   // 轻声，仅对照，不触发
    ("shā", "杀"),  // 杀/沙/纱
    ("sǐ", "死"),
    ("xuè", "血"),
    ("yīn", "阴"),  // 阴/因/音
    ("jīng", "精"), // 精/经/京/惊
    ("shè", "射"),  // 射/社/设
    ("qíng", "情"), // 情/晴
    ("yù", "欲"),   // 欲/玉/遇
    ("ròu", "肉"),
    ("luǒ", "裸"),
    ("tǐ", "体"),
    ("xiōng", "胸"), // 胸/兄/凶
    ("tuǐ", "腿"),
    ("nǚ", "女"),
    ("lǜ", "绿"), // 绿/律/率
    ("hǎo", "好"),
    ("shì", "是"), // 是/事/世/市
    ("wǒ", "我"),
    ("nǐ", "你"),
    ("tā", "他"), // 他/她/它
    ("rén", "人"),
    ("dà", "大"),
    ("xiǎo", "小"),  // 小/晓
    ("zhōng", "中"), // 中/钟/终
    ("guó", "国"),
    ("tiān", "天"),
    ("hēi", "黑"),
];

/// 对文本中带声调的完整拼音音节给出最常见汉字建议。
///
/// 返回 `(字节区间, 建议字符串)`；建议形如 `灯（需人工确认）`。
/// 仅当音节完整命中对照表时给出建议；普通英文、未收录音节、
/// 轻声（无调号）一律不建议。这是审阅提示，调用方不得据此自动替换。
pub fn pinyin_suggestions(text: &str) -> Vec<(Range<usize>, String)> {
    toned_spans(text)
        .into_iter()
        .filter_map(|range| {
            let syllable = &text[range.clone()];
            PINYIN_MAP
                .iter()
                .find(|(key, _)| *key == syllable)
                .map(|(_, han)| (range, format!("{han}（需人工确认）")))
        })
        .collect()
}
