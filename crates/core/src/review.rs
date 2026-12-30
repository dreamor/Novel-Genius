//! 校对审阅辅助：错字更正词表导入与拼音还原建议。
//!
//! 本模块只做**审阅提示**，不自动改写正文（见 docs/history/engineering-plan.md
//! 「多音、同音只审阅，确认词表才能修改」）：
//! - [`parse_pairs`] 读取 txtFormat `replace.txt` / `custerr.txt` 风格的更正词表，
//!   供预览层逐条确认后再决定是否替换。
//! - [`pinyin_suggestions`] 对带声调的完整拼音音节给出最常见汉字建议，
//!   同音多字一律标注「需人工确认」，绝不自动替换。
//! - [`quick_audit`] 对应 txtFormat「快速审核」对话框
//!   （docs/reference/txtformat-easypub.md §5.3，18 项）：对 LF 规范文本逐行
//!   只读扫描，返回全部类别的命中计数与样例，绝不修改文本。
//!
//! 拼音边界逻辑与 `heading::pinyin_spans` 保持一致，但在词表/拼音部分
//! 独立实现、零 crate 内依赖；`quick_audit` 复用 `heading::is_heading`
//! 与 `convert::traditional_char_count`。

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, LazyLock};

use regex::Regex;

use crate::{convert, heading};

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

/// 保守的带声调拼音 → 同音候选表（32 个常见音节）。
/// 首位为最常用字（与旧对照表一致），其余为常见候选，供上下文选字（报告 §6.2）；
/// 最终一律需人工确认。轻声 `ma` 在表内仅作对照：当前「必须含声调」门槛下
/// 不会触发，以免把英文 `ma` 等误判为拼音。
const PINYIN_CANDIDATES: &[(&str, &[&str])] = &[
    ("dēng", &["灯", "登", "蹬"]),
    ("sè", &["色", "涩", "瑟"]),
    ("xìng", &["性", "姓", "幸"]),
    ("mā", &["妈", "抹"]),
    ("ma", &["吗"]), // 轻声，仅对照，不触发
    ("shā", &["杀", "沙", "纱"]),
    ("sǐ", &["死"]),
    ("xuè", &["血"]),
    ("yīn", &["阴", "因", "音"]),
    ("jīng", &["精", "经", "京", "惊"]),
    ("shè", &["射", "社", "设"]),
    ("qíng", &["情", "晴"]),
    ("yù", &["欲", "玉", "遇"]),
    ("ròu", &["肉"]),
    ("luǒ", &["裸"]),
    ("tǐ", &["体"]),
    ("xiōng", &["胸", "兄", "凶"]),
    ("tuǐ", &["腿"]),
    ("nǚ", &["女"]),
    ("lǜ", &["绿", "律", "率"]),
    ("hǎo", &["好"]),
    ("shì", &["是", "事", "世", "市"]),
    ("wǒ", &["我"]),
    ("nǐ", &["你"]),
    ("tā", &["他", "她", "它"]),
    ("rén", &["人"]),
    ("dà", &["大"]),
    ("xiǎo", &["小", "晓"]),
    ("zhōng", &["中", "钟", "终"]),
    ("guó", &["国"]),
    ("tiān", &["天"]),
    ("hēi", &["黑"]),
];

/// 音节的同音候选（首位最常用）；未收录返回空切片。
/// 供问题清单按上下文选字入词表（报告 §6.2 同音多候选）。
pub fn pinyin_candidates(syllable: &str) -> &'static [&'static str] {
    PINYIN_CANDIDATES
        .iter()
        .find(|(k, _)| *k == syllable)
        .map(|(_, v)| *v)
        .unwrap_or(&[])
}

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
            pinyin_candidates(syllable)
                .first()
                .map(|han| (range, format!("{han}（需人工确认）")))
        })
        .collect()
}

/// 单遍多模式词典扫描：全部词构建为一条正则 alternation，一次扫描全文，
/// 避免大词典逐词 O(词数×全文)。重叠词按最长优先计一处（位置计数）。
pub fn scan_terms(text: &str, terms: &[String]) -> crate::Result<usize> {
    let mut sorted: Vec<&str> = terms
        .iter()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    if sorted.is_empty() {
        return Ok(0);
    }
    sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
    sorted.dedup();
    let pattern = sorted
        .iter()
        .map(|s| regex::escape(s))
        .collect::<Vec<_>>()
        .join("|");
    let re = regex::Regex::new(&pattern).map_err(|e| crate::Error::RegexCompile {
        rule: "词典扫描".into(),
        message: e.to_string(),
    })?;
    Ok(re.find_iter(text).count())
}

/// 从文本中提取「拼音音节 → 建议汉字」对（去掉「需人工确认」标注）。
/// 供审核问题清单的「加入拼音词表」：加入后默认停用，仍须预览确认才执行。
pub fn pinyin_suggestion_pairs(text: &str) -> Vec<(String, String)> {
    pinyin_suggestions(text)
        .into_iter()
        .map(|(range, suggestion)| {
            let han = suggestion.split('（').next().unwrap_or("").to_owned();
            (text[range].to_owned(), han)
        })
        .filter(|(syllable, han)| !syllable.is_empty() && !han.is_empty())
        .collect()
}

/// 用户确认词表的拼音还原（**需预览确认后调用，可撤销**）。
///
/// 与 [`pinyin_suggestions`] 的只读建议不同：本函数按用户导入并确认的
/// `拼音→汉字` 词表实际替换，但**仅当带声调整段与词表键逐字相等**时才替换。
/// 未命中音节、普通英文、未收录词、多候选一律原样保留；绝不使用内置词典
/// （[`PINYIN_CANDIDATES`] 只用于建议）。调用方应只传正文，不传标题，以保护标题。
///
/// `pairs` 宜来自 [`parse_pairs`]（已去重、首见优先）。返回 `(新文本, 替换段数)`。
/// 受 [`toned_spans`] 约束：键须为含声调、≤12 字节的音节/词，否则不会被命中。
pub fn pinyin_restore(text: &str, pairs: &[(String, String)]) -> (String, usize) {
    if pairs.is_empty() {
        return (text.to_owned(), 0);
    }
    let map: HashMap<&str, &str> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut count = 0;
    for range in toned_spans(text) {
        if let Some(&han) = map.get(&text[range.clone()]) {
            out.push_str(&text[last..range.start]);
            out.push_str(han);
            last = range.end;
            count += 1;
        }
    }
    if count == 0 {
        return (text.to_owned(), 0);
    }
    out.push_str(&text[last..]);
    (out, count)
}

// ---------------------------------------------------------------------------
// 快速审核（txtFormat「快速审核」对话框，docs/reference/txtformat-easypub.md §5.3，18 项）。
// 全部为保守启发式、只读提示：命中不等于错误，更不构成自动修改许可。
// ---------------------------------------------------------------------------

/// 快速审核的一个类别结果。`count == 0` 的类别也返回，便于 UI 展示全清单。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditFinding {
    /// 规格中的中文类别名。
    pub label: &'static str,
    /// 命中次数（各类别计数单位见 `quick_audit` 内注释）。
    pub count: usize,
    /// 至多 3 条样例，来自不同行；每条截断到约 40 字符并带行号，形如 `L12: …`。
    pub samples: Vec<String>,
}

/// 审核项的修复途径分类（检测→修复闭环）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixKind {
    /// 可通过修改排版方案 [`crate::automation::Plan`] 自动修复（预览确认）。
    Plan,
    /// 需用户导入确认拼音词表后预览还原（无内置词典）。
    Pinyin,
    /// 需结构操作（如删除完全重复章），预览确认。
    Structural,
    /// 无可靠自动修复，仅人工复核（或需显式授权规则）。
    Manual,
}

/// 一条审核项对应的修复建议。`apply` 仅对 [`FixKind::Plan`] 有效，
/// 是作用在方案上的保守补丁；其余类别由调用方走拼音导入/结构操作/人工复核。
#[derive(Debug, Clone, Copy)]
pub struct AuditFix {
    pub label: &'static str,
    pub kind: FixKind,
    pub description: &'static str,
    pub apply: Option<fn(&mut crate::automation::Plan)>,
}

/// 把 [`quick_audit`] 的命中项映射为修复建议（仅返回 count>0 的项）。
/// 检测先于修复：本函数只给出建议与方案补丁，不直接改正文；
/// 是否执行由调用方预览确认。无法可靠自动处理的项标 [`FixKind::Manual`]。
pub fn audit_fixes(findings: &[AuditFinding]) -> Vec<AuditFix> {
    use crate::automation::Plan;
    use crate::convert::Variant;
    use crate::preset::Punctuation;
    let plan_fix = |label, description, apply: fn(&mut Plan)| AuditFix {
        label,
        kind: FixKind::Plan,
        description,
        apply: Some(apply),
    };
    let mut out = Vec::new();
    for f in findings.iter().filter(|f| f.count > 0) {
        let fix = match f.label {
            "防和谐间隔符" => {
                plan_fix(f.label, "开启屏蔽码还原（restore_mask）", |p| {
                    p.restore_mask = true
                })
            }
            "干扰符" => plan_fix(f.label, "开启屏蔽码还原（部分干扰符）", |p| {
                p.restore_mask = true
            }),
            "半角标点符号" => plan_fix(
                f.label,
                "标点转为全角（punctuation=Chinese）",
                |p| p.punctuation = Punctuation::Chinese,
            ),
            "硬回车" => plan_fix(f.label, "开启等宽断行续行（detect_wrap）", |p| {
                p.detect_wrap = true
            }),
            "繁体字" => plan_fix(
                f.label,
                "繁→简转换（convert=t2s，需复核）",
                |p| p.convert = Some(Variant::Simplified),
            ),
            "中文间空格" => plan_fix(f.label, "压缩汉字间空格（compact_han）", |p| {
                p.compact_han = true
            }),
            "不规则标点" => {
                plan_fix(f.label, "规范省略号/破折号与标点连击", |p| {
                    p.normalize_ellipsis = true;
                    p.normalize_dash = true;
                    p.normalize_punct_runs = true;
                })
            }
            "引号不匹配" => plan_fix(
                f.label,
                "直引号转弯引号（normalize_quotes）",
                |p| p.normalize_quotes = true,
            ),
            "拼音" => AuditFix {
                label: f.label,
                kind: FixKind::Pinyin,
                description: "导入用户确认拼音词表后预览还原（无内置词典）",
                apply: None,
            },
            "重复章节名" => AuditFix {
                label: f.label,
                kind: FixKind::Structural,
                description: "删除完全重复章（标题+正文逐字相同，预览确认）",
                apply: None,
            },
            "HTML 标识" => AuditFix {
                label: f.label,
                kind: FixKind::Manual,
                description: "需显式授权 HTML 清理规则后预览",
                apply: None,
            },
            "含 PS 的行" => AuditFix {
                label: f.label,
                kind: FixKind::Manual,
                description: "需显式授权 PS 行删除规则后预览",
                apply: None,
            },
            _ => AuditFix {
                label: f.label,
                kind: FixKind::Manual,
                description: "仅人工复核，无可靠自动修复",
                apply: None,
            },
        };
        out.push(fix);
    }
    out
}

/// 18 个类别名，顺序与 docs/reference/txtformat-easypub.md §5.3 一致。
const LABELS: [&str; 18] = [
    "防和谐间隔符",
    "半角标点符号",
    "硬回车",
    "繁体字",
    "字母串",
    "含 PS 的行",
    "【】",
    "各种括号",
    "不匹配括号",
    "重复章节名",
    "拼音",
    "干扰符",
    "中文间空格",
    "不常见特殊字符",
    "引号不匹配",
    "不规则标点",
    "HTML 标识",
    "数字串",
];

const I_MASK: usize = 0;
const I_HALF: usize = 1;
const I_HARD: usize = 2;
const I_TRAD: usize = 3;
const I_ALPHA: usize = 4;
const I_PS: usize = 5;
const I_LBRACKET: usize = 6;
const I_BRACKET: usize = 7;
const I_UNMATCHED: usize = 8;
const I_DUP: usize = 9;
const I_PINYIN: usize = 10;
const I_JAM: usize = 11;
const I_SPACE: usize = 12;
const I_SPECIAL: usize = 13;
const I_QUOTE: usize = 14;
const I_IRREG: usize = 15;
const I_HTML: usize = 16;
const I_DIGIT: usize = 17;

/// 汉字判定，与 preset/format.rs 保持一致（含扩展 A/B/C 区）。
fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{20000}'..='\u{2a6df}' | '\u{30000}'..='\u{3134f}')
}

/// 防和谐间隔符：复用 preset 屏蔽码思路（MASK 六字符），另加 `·`/`•`。
/// 注意 `·` 也可能是合法人名间隔符（如维吾尔人名），只提示、不删除。
const MASK_CHARS: &[char] = &['*', '＊', '|', '｜', '^', '＾', '·', '•'];

/// 半角标点：仅当与汉字邻接时才算命中，避免误报 3.14、英文句点等。
const HALF_PUNCT: &[char] = &[',', '.', '!', '?', ';', ':'];

/// 干扰符：汉字间的单个方块/波浪类装饰字符（保守集合，与防和谐间隔符区分）。
const JAM_CHARS: &[char] = &[
    '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█', '░', '▒', '▓', '〓', '﹏', '﹋', '﹌', '〰',
];

/// 不常见特殊字符：保守集合（性别/星形/几何/箭头/杂项符号），只提示复核。
const SPECIAL_CHARS: &[char] = &[
    '♀', '♂', '★', '☆', '◆', '◇', '■', '□', '●', '○', '◎', '※', '♪', '♫', '♥', '❤', '☀', '☁', '☂',
    '☃', '✓', '✔', '✗', '✘', '→', '←', '↑', '↓',
];

/// 参与配对检查的括号对。【】单列一类，但同样参与不匹配检查。
const BRACKETS: [(char, char); 10] = [
    ('(', ')'),
    ('（', '）'),
    ('[', ']'),
    ('［', '］'),
    ('{', '}'),
    ('｛', '｝'),
    ('【', '】'),
    ('〔', '〕'),
    ('〈', '〉'),
    ('《', '》'),
];

/// 不规则标点：同一全角标点连续重复（，，/。。等）。
/// 合法省略号 `……` 与破折号 `——` 不在集合内，天然豁免。
/// 复杂组合（省略号/破折号变体、点号叠用）另见 [`complex_punct_run`]，同计本类。
const IRREG_PUNCT: &[char] = &['，', '。', '；', '：', '！', '？'];

/// 复杂组合标点（报告 §8.1）：省略号变体字符集（… 与半角/全角点号混用）。
const ELLIPSIS_CHARS: &[char] = &['…', '.', '．'];
/// 复杂组合标点：破折号变体字符集（— ― － – ─ -）。
const DASH_CHARS: &[char] = &['—', '―', '－', '–', '─', '-'];
/// 复杂组合标点：句末/句内点号集合，用于邻接叠用检查。
const TERMINAL_CHARS: &[char] = &['。', '，', '、', '；', '：', '！', '？'];

/// 复杂组合标点 run 是否处于中文语境（run 任一侧紧邻汉字）。
/// 英文省略号/em dash/连字符（well-known、Hmm…）不受影响。
fn han_adjacent(cs: &[char], start: usize, end: usize) -> bool {
    (start > 0 && han(cs[start - 1])) || (end < cs.len() && han(cs[end]))
}

/// 复杂组合标点检查：从 i 开始的不规范标点 run，返回 run 结束下标；规范则 None。
/// 规则（保守，只提示不改写）：
/// - 省略号：纯 `…` run 须恰好 2 个；点号 run ≥3 个或与 `…` 混用须中文语境；
/// - 破折号：`——`（恰好 2 个 U+2014）豁免；单个 —/混用/其他变体须中文语境；
///   单个半角连字符歧义太大（连接号/外文名），不提示；
/// - 点号叠用：两个不同点号邻接（。！/，。/。：等）；`！？`/`？！` 表情叠用豁免，
///   同字符连续重复由 [`IRREG_PUNCT`] 检查负责。
fn complex_punct_run(cs: &[char], i: usize) -> Option<usize> {
    let c = cs[i];
    if TERMINAL_CHARS.contains(&c) {
        let n = *cs.get(i + 1)?;
        if TERMINAL_CHARS.contains(&n) && n != c && !matches!((c, n), ('！', '？') | ('？', '！'))
        {
            return Some(i + 2);
        }
        return None;
    }
    if ELLIPSIS_CHARS.contains(&c) {
        // 只在 run 起点检查，避免把合法「……」的第二个字符当作单个 …。
        if i > 0 && ELLIPSIS_CHARS.contains(&cs[i - 1]) {
            return None;
        }
        let mut j = i;
        while j < cs.len() && ELLIPSIS_CHARS.contains(&cs[j]) {
            j += 1;
        }
        let run = &cs[i..j];
        if run.iter().all(|&ch| ch == '…') {
            // 纯省略号：标准写法恰好 2 个；中文语境的单个/3 个以上才提示。
            return (run.len() != 2 && han_adjacent(cs, i, j)).then_some(j);
        }
        // 点号 run 或混用：中文语境且（≥3 个点号或含 …）才提示。
        if han_adjacent(cs, i, j) && (run.len() >= 3 || run.contains(&'…')) {
            return Some(j);
        }
        return None;
    }
    if DASH_CHARS.contains(&c) {
        // 只在 run 起点检查，避免把合法「——」的第二个字符当作单个 —。
        if i > 0 && DASH_CHARS.contains(&cs[i - 1]) {
            return None;
        }
        let mut j = i;
        while j < cs.len() && DASH_CHARS.contains(&cs[j]) {
            j += 1;
        }
        let run = &cs[i..j];
        if run.len() == 2 && run.iter().all(|&ch| ch == '—') {
            return None;
        }
        if run.len() == 1 && run[0] == '-' {
            return None;
        }
        return han_adjacent(cs, i, j).then_some(j);
    }
    None
}

/// 硬回车判定的「句末」集合：句末点号、省略号/破折号及各类闭引号/闭括号。
/// 行尾是闭引号/闭括号时视为正常收句（真正的句末标点在其内侧）。
const SENTENCE_END: &[char] = &[
    '。', '．', '.', '！', '!', '？', '?', '；', ';', '：', ':', '…', '—', '～', '~', '”', '’',
    '"', '\'', '」', '』', '）', ')', '】', ']', '》', '〉',
];

/// 硬回车的行长阈值（字符数）：短于 40 字且无句末标点的行疑似被硬折行。
/// 纯启发式：诗歌、歌词、对话短句可能误报，仅供人工复核。
const HARD_WRAP_LIMIT: usize = 40;

/// HTML 标识：`<tag …>`/`</tag>` 形式或 `&entity;`/`&#123;` 实体。
/// 启发式：`a<b>c` 这类数学写法会误报 `<b>`，只提示复核。
static HTML_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"</?[a-zA-Z][^<>]*>|&(?:[a-zA-Z][a-zA-Z0-9]{1,9}|#[0-9]{1,7});").unwrap()
});

/// 行内是否含独立的 PS / P.S.（不区分大小写，输入须已转小写）。
/// `ps` 两侧不得紧邻 ASCII 字母，避免把 laptops、PSP 之类误报；
/// `ps2` 等后接数字的写法仍会命中（保守，只提示）。
fn has_ps(lower: &str) -> bool {
    if lower.contains("p.s.") {
        return true;
    }
    lower.match_indices("ps").any(|(i, _)| {
        let before = lower[..i].chars().next_back();
        let after = lower[i + 2..].chars().next();
        !before.is_some_and(|c| c.is_ascii_alphabetic())
            && !after.is_some_and(|c| c.is_ascii_alphabetic())
    })
}

fn audit_digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '０'..='９')
}

/// 样例：整行去首尾空白后截断到 40 字符，前缀行号。
fn audit_sample(line_no: usize, line: &str) -> String {
    let t = line.trim();
    let mut s: String = t.chars().take(40).collect();
    if t.chars().count() > 40 {
        s.push('…');
    }
    format!("L{line_no}: {s}")
}

#[derive(Default)]
struct Tally {
    count: usize,
    /// 命中行（行号, 完整 trim 行文本）；每行至多一条，每类上限 1000 条防内存膨胀。
    /// NG-048：保留完整行文本供定位全部命中（展示摘要另行截取），
    /// 不能用截断文本反推修复范围。
    hits: Vec<(usize, String)>,
    last_line: usize,
}

/// NG-087：不再按行截断命中（行文本已 Arc 共享，内存有界），使统计与问题
/// 清单同源；保留常量仅供说明，实际不截断。
const MAX_HITS_PER_LABEL: usize = usize::MAX;

impl Tally {
    fn hit(&mut self, line_no: usize, line: &str) {
        self.add(1, line_no, line);
    }

    /// 累加 n 次命中；命中行每行至多一条（去重），不按数量截断（NG-087）。
    fn add(&mut self, n: usize, line_no: usize, line: &str) {
        if n == 0 {
            return;
        }
        self.count += n;
        if self.hits.len() < MAX_HITS_PER_LABEL && self.last_line != line_no {
            self.hits.push((line_no, line.trim().to_owned()));
            self.last_line = line_no;
        }
    }
}

/// 内部扫描：返回各类别命中统计与全部标题行（行号, 标题文本）。
/// 计数单位见 [`quick_audit`] 文档。
fn scan(text: &str) -> (Vec<Tally>, Vec<(usize, String)>) {
    let mut tallies: Vec<Tally> = LABELS.iter().map(|_| Tally::default()).collect();
    // 标题行 → 出现行号；用于重复章节名统计。
    let mut titles: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut lines = text.split('\n').peekable();
    let mut line_no = 0usize;

    while let Some(raw) = lines.next() {
        line_no += 1;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let is_title = heading::is_heading(line);
        if is_title {
            titles.entry(line).or_default().push(line_no);
        }

        // 繁体字：HashSet 命中计数（见 convert::traditional_char_count）。
        let trad = convert::traditional_char_count(line);
        tallies[I_TRAD].add(trad, line_no, line);

        // 含 PS 的行：每行至多计 1。
        if line.contains(['p', 'P']) && has_ps(&line.to_ascii_lowercase()) {
            tallies[I_PS].hit(line_no, line);
        }

        // 拼音：复用建议表计数（未收录音节不计，保守）。
        let py = pinyin_suggestions(line).len();
        tallies[I_PINYIN].add(py, line_no, line);

        // HTML 标识：先做廉价字符预筛再进正则。
        if line.contains(['<', '&']) {
            let n = HTML_MARK.find_iter(line).count();
            tallies[I_HTML].add(n, line_no, line);
        }

        // 行内单遍字符扫描。括号/引号按行内配对，跨行不配对计为不匹配。
        let cs: Vec<char> = line.chars().collect();
        let mut stack: Vec<char> = Vec::new(); // 开括号栈
        let mut dq = 0usize; // “ 深度
        let mut sq = 0usize; // ‘ 深度
        let mut straight_d = 0usize; // 直双引号个数（按行奇偶校验）
        let mut straight_s = 0usize; // 直单引号个数
        let mut i = 0usize;
        while i < cs.len() {
            let c = cs[i];
            let prev = if i > 0 { Some(cs[i - 1]) } else { None };
            let next = cs.get(i + 1).copied();
            let both_han = prev.is_some_and(han) && next.is_some_and(han);

            // 防和谐间隔符：两汉字间的单个 *|·^ 等。
            if both_han && MASK_CHARS.contains(&c) {
                tallies[I_MASK].hit(line_no, line);
            }
            // 干扰符：两汉字间的单个方块/波浪装饰符。
            if both_han && JAM_CHARS.contains(&c) {
                tallies[I_JAM].hit(line_no, line);
            }
            // 半角标点：与汉字邻接的 ,.!?;: 。
            if HALF_PUNCT.contains(&c) && (prev.is_some_and(han) || next.is_some_and(han)) {
                tallies[I_HALF].hit(line_no, line);
            }
            // 中文间空格：两汉字间的单个或连续半角/全角空格，按段计；标题豁免。
            if !is_title && matches!(c, ' ' | '\u{3000}') && prev.is_some_and(han) {
                let mut j = i;
                while j < cs.len() && matches!(cs[j], ' ' | '\u{3000}') {
                    j += 1;
                }
                if cs.get(j).copied().is_some_and(han) {
                    tallies[I_SPACE].hit(line_no, line);
                }
                i = j;
                continue;
            }
            // 不常见特殊字符：保守集合，任意位置命中即计。
            if SPECIAL_CHARS.contains(&c) {
                tallies[I_SPECIAL].hit(line_no, line);
            }
            // 括号：【】单列；其余括号对计字符出现数；栈式配对查不匹配。
            if c == '【' || c == '】' {
                tallies[I_LBRACKET].hit(line_no, line);
            }
            if let Some(&(open, _)) = BRACKETS.iter().find(|&&(o, cl)| o == c || cl == c) {
                if c == open {
                    if c != '【' {
                        tallies[I_BRACKET].hit(line_no, line);
                    }
                    stack.push(c);
                } else {
                    if c != '】' {
                        tallies[I_BRACKET].hit(line_no, line);
                    }
                    if stack.last() == Some(&open) {
                        stack.pop();
                    } else {
                        tallies[I_UNMATCHED].hit(line_no, line);
                    }
                }
            }
            // 引号：弯引号按行内深度配对；直引号按行内奇偶校验。
            // 注意 ’ 也可能是英文撇号（don’t），保守计入、需人工复核。
            match c {
                '“' => dq += 1,
                '”' => {
                    if dq > 0 {
                        dq -= 1;
                    } else {
                        tallies[I_QUOTE].hit(line_no, line);
                    }
                }
                '‘' => sq += 1,
                '’' => {
                    if sq > 0 {
                        sq -= 1;
                    } else {
                        tallies[I_QUOTE].hit(line_no, line);
                    }
                }
                '"' => straight_d += 1,
                '\'' => straight_s += 1,
                _ => {}
            }
            // 不规则标点：同一全角标点连续重复，按段计。
            if IRREG_PUNCT.contains(&c) && next == Some(c) {
                let mut j = i;
                while j < cs.len() && cs[j] == c {
                    j += 1;
                }
                tallies[I_IRREG].hit(line_no, line);
                i = j;
                continue;
            }
            // 复杂组合标点（报告 §8.1）：省略号/破折号变体与点号叠用，按段计。
            if let Some(j) = complex_punct_run(&cs, i) {
                tallies[I_IRREG].hit(line_no, line);
                i = j;
                continue;
            }
            // 字母串：连续 ≥4 个 ASCII 字母；标题豁免。
            // 未排除 URL 片段（网址本身也值得复核），从简注明。
            if !is_title
                && c.is_ascii_alphabetic()
                && !prev.is_some_and(|p| p.is_ascii_alphabetic())
            {
                let mut j = i;
                while j < cs.len() && cs[j].is_ascii_alphabetic() {
                    j += 1;
                }
                if j - i >= 4 {
                    tallies[I_ALPHA].hit(line_no, line);
                }
                i = j;
                continue;
            }
            // 数字串：连续 ≥6 位数字（含全角）；标题豁免（番号/日期正常）。
            if !is_title && audit_digit(c) && !prev.is_some_and(audit_digit) {
                let mut j = i;
                while j < cs.len() && audit_digit(cs[j]) {
                    j += 1;
                }
                if j - i >= 6 {
                    tallies[I_DIGIT].hit(line_no, line);
                }
                i = j;
                continue;
            }
            i += 1;
        }

        // 行尾结算：行内未闭合的开括号/弯引号计为不匹配（跨行不配对）。
        tallies[I_UNMATCHED].add(stack.len(), line_no, line);
        tallies[I_QUOTE].add(dq + sq, line_no, line);
        if straight_d % 2 == 1 {
            tallies[I_QUOTE].hit(line_no, line);
        }
        // 直单引号常作英文撇号：仅当行内含汉字时才做奇偶校验。
        if straight_s % 2 == 1 && cs.iter().any(|&c| han(c)) {
            tallies[I_QUOTE].hit(line_no, line);
        }

        // 硬回车（启发式）：非标题行、去空白后 <40 字、末字符不在句末集合，
        // 且下一行非空且非标题 → 疑似段落被硬折行。只提示，不自动接行。
        if !is_title
            && cs.len() < HARD_WRAP_LIMIT
            && !SENTENCE_END.contains(&cs[cs.len() - 1])
            && lines.peek().is_some_and(|l| !l.trim().is_empty())
            && !lines.peek().is_some_and(|l| heading::is_heading(l))
        {
            tallies[I_HARD].hit(line_no, line);
        }
    }

    // 重复章节名：同一标题行出现 n 次记 n-1；样例指向重复出现的行。
    let mut groups: Vec<(&str, &Vec<usize>)> = titles
        .iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(k, v)| (*k, v))
        .collect();
    groups.sort_by_key(|(_, v)| v[0]);
    for (title, locs) in groups {
        for &ln in &locs[1..] {
            tallies[I_DUP].add(1, ln, title);
        }
    }

    let mut heading_lines: Vec<(usize, String)> = titles
        .iter()
        .flat_map(|(t, lns)| lns.iter().map(move |ln| (*ln, (*t).to_owned())))
        .collect();
    heading_lines.sort_by_key(|(ln, _)| *ln);
    (tallies, heading_lines)
}

/// txtFormat「快速审核」的只读实现：对 **LF 规范文本** 逐行扫描，
/// 返回 [`LABELS`] 全部 18 个类别（含 count=0 项）。O(n) 级别，不修改文本。
///
/// 计数单位：
/// - 字符级（间隔符/半角标点/繁体字/干扰符/特殊字符/括号字符/不匹配符）按字符计；
/// - 字母串/数字串/不规则标点/中文间空格按「段」计；
/// - 含 PS 的行按行计；重复章节名按「多余出现次数」计（同名 n 次记 n-1）；
/// - 拼音按 [`pinyin_suggestions`] 的建议数计；HTML 按匹配数计。
///
/// 标题行（[`heading::is_heading`]）豁免：字母串、数字串、中文间空格
/// （Chapter/番号/「第一章 标题」的分隔空格均属正常）、硬回车。
pub fn quick_audit(text: &str) -> Vec<AuditFinding> {
    let (tallies, _) = scan(text);
    LABELS
        .iter()
        .enumerate()
        .map(|(i, &label)| AuditFinding {
            label,
            count: tallies[i].count,
            samples: tallies[i]
                .hits
                .iter()
                .take(3)
                .map(|(ln, t)| audit_sample(*ln, t))
                .collect(),
        })
        .collect()
}

/// 一条可定位的审核命中（行号为输入文本内 1 起物理行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedAudit {
    pub label: &'static str,
    pub line: usize,
    pub text: String,
    /// 问题在 `text`（trim 后行文本）内的字节范围；无法精确定位的类别为 None。
    pub span: Option<Range<usize>>,
}

/// 与 [`quick_audit`] 同一扫描，但返回全部命中行（每类上限 1000 条），
/// 供问题清单逐条跳转处理，而不只是前 3 条样例。
pub fn audit_located(text: &str) -> Vec<LocatedAudit> {
    let (tallies, _) = scan(text);
    let mut out = Vec::new();
    for (i, t) in tallies.iter().enumerate() {
        for (ln, txt) in &t.hits {
            out.push(LocatedAudit {
                label: LABELS[i],
                line: *ln,
                span: locate(LABELS[i], txt),
                text: txt.clone(),
            });
        }
    }
    out.sort_by_key(|h| h.line);
    out
}

/// 全书可定位审核问题：类别 + 章节下标 + 章内行号（1 起，含标题行）+ 行文本。
/// 「重复章节名」跨章统计（同名 n 次记 n-1，指向重复出现处）；其余类别逐章扫描。
pub fn audit_hits(book: &crate::model::OwnedBook) -> Vec<AuditHit> {
    audit_hits_counted(book).0
}

/// 与 [`audit_hits`] 同一展开，另返回**受保护结构排除的命中数**与**逐类别展开
/// 命中数**（NG-103/104）。三者出自同一次逐 span 展开（同一口径）：
/// 返回 `(命中清单, 受保护排除数, 按 LABELS 对齐的类别计数)`，类别计数含受保护
/// 排除，其总和恒等于 命中数 + 排除数。供界面「结构保护排除」与分类计数直接消费，
/// 而非用快速审核（字符/行计数）减去命中数（两种口径相减）。
pub fn audit_hits_counted(
    book: &crate::model::OwnedBook,
) -> (Vec<AuditHit>, usize, Vec<usize>) {
    let mut out = Vec::new();
    let mut protected_excluded = 0usize;
    // NG-104：逐类别展开命中数（含受保护排除），与总数同一口径（按可定位 span，
    // 非 quick_audit 的字符/行计数），供界面分类计数与总数统一单位。对齐 LABELS。
    let mut by_label = vec![0usize; LABELS.len()];
    let mut titles: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for (ci, c) in book.chapters.iter().enumerate() {
        let heading = c.heading.clone().unwrap_or_default();
        let heading_len = heading.len();
        let text = format!("{heading}{}", c.body);
        let starts = line_byte_starts(&text);
        let raws: Vec<&str> = text.split('\n').collect();
        let (tallies, heading_lines) = scan(&text);
        // NG-064：正文受保护结构（图片路径/URL/HTML）区间，落在其中的命中不报告/修复。
        let protected = crate::epub::protected_path_ranges(&c.body);
        let in_protected =
            |r: &Range<usize>| protected.iter().any(|p| r.start < p.end && p.start < r.end);
        for (i, t) in tallies.iter().enumerate() {
            if LABELS[i] == "重复章节名" {
                continue; // 跨章统一统计
            }
            for (ln, txt) in &t.hits {
                let raw = raws.get(ln - 1).copied().unwrap_or("");
                let line_start = starts.get(ln - 1).copied().unwrap_or(0);
                // NG-061：同一行命中共用一份行文本（Arc），避免逐命中复制整行。
                let shared: Arc<str> = Arc::from(txt.as_str());
                // NG-023：同一行多处同类命中全部展开，供同类修复全覆盖。
                let spans = locate_all(LABELS[i], txt);
                if spans.is_empty() {
                    by_label[i] += 1;
                    out.push(AuditHit {
                        label: LABELS[i],
                        chapter: ci,
                        line: *ln,
                        span: None,
                        text: shared.clone(),
                        field: TextField::Body,
                        range: None,
                    });
                } else {
                    for sp in spans {
                        // NG-104：每个展开 span 都计入类别总数（含受保护排除）。
                        by_label[i] += 1;
                        let (field, range) = field_range(heading_len, line_start, raw, sp.clone());
                        // NG-064：跳过落在资源路径/URL/HTML 内的命中。
                        if field == TextField::Body && in_protected(&range) {
                            // NG-103/104：同一展开内累计受保护排除数，供同源统计。
                            protected_excluded += 1;
                            continue;
                        }
                        out.push(AuditHit {
                            label: LABELS[i],
                            chapter: ci,
                            line: *ln,
                            span: Some(sp),
                            text: shared.clone(),
                            field,
                            range: Some(range),
                        });
                    }
                }
            }
        }
        for (ln, t) in heading_lines {
            titles.entry(t).or_default().push((ci, ln));
        }
    }
    let mut groups: Vec<(&String, &Vec<(usize, usize)>)> =
        titles.iter().filter(|(_, v)| v.len() > 1).collect();
    groups.sort_by_key(|(_, v)| v[0]);
    for (title, locs) in groups {
        for &(ci, ln) in &locs[1..] {
            let c = &book.chapters[ci];
            let heading = c.heading.clone().unwrap_or_default();
            let text = format!("{heading}{}", c.body);
            let starts = line_byte_starts(&text);
            let raw = text.split('\n').nth(ln - 1).unwrap_or("");
            let line_start = starts.get(ln - 1).copied().unwrap_or(0);
            let span = 0..title.len();
            let (field, range) = field_range(heading.len(), line_start, raw, span.clone());
            by_label[I_DUP] += 1;
            out.push(AuditHit {
                label: "重复章节名",
                chapter: ci,
                line: ln,
                text: Arc::from(title.as_str()),
                span: Some(span),
                field,
                range: Some(range),
            });
        }
    }
    out.sort_by_key(|h| {
        (
            h.chapter,
            h.line,
            h.range.as_ref().map(|r| r.start).unwrap_or(0),
        )
    });
    (out, protected_excluded, by_label)
}

/// 命中所在字段（NG-021）：标题或正文。界面据此直接取字节区间，
/// 不再用「含标题行号」自行换算正文行号（消除一行偏移）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextField {
    Heading,
    Body,
}

/// 一条全书审核问题：类别 + 章节下标 + 章内行号 + 行文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditHit {
    pub label: &'static str,
    pub chapter: usize,
    /// 章内「标题+正文」拼接文本的 1 起物理行号，仅用于展示/滚动。
    pub line: usize,
    /// NG-061：行文本以 Arc 共享，同一行多处命中复用一份，避免平方级内存。
    pub text: Arc<str>,
    /// 问题在 `text`（trim 后行文本）内的字节范围；无法精确定位的类别为 None。
    pub span: Option<Range<usize>>,
    /// 命中所在字段（NG-021）。
    pub field: TextField,
    /// 问题在该字段（标题串或正文串）内的绝对字节范围；无法精确定位为 None。
    /// 界面/修复直接消费此区间，不再二次查找原文（NG-021/NG-023）。
    pub range: Option<Range<usize>>,
}

/// 定位命中行内第一处问题的字节范围（相对 trim 后的行文本）。
/// 括号/引号匹配、硬回车等无法可靠单点定位的类别返回 None（仍按行跳转）。
pub fn locate(label: &str, text: &str) -> Option<Range<usize>> {
    match label {
        "拼音" => pinyin_suggestions(text).into_iter().next().map(|(r, _)| r),
        "HTML 标识" => HTML_MARK.find(text).map(|m| m.start()..m.end()),
        "繁体字" => {
            let set = convert::traditional_char_count;
            text.char_indices()
                .find(|(_, c)| set(&c.to_string()) > 0)
                .map(|(i, c)| i..i + c.len_utf8())
        }
        "防和谐间隔符" | "干扰符" | "半角标点符号" | "不常见特殊字符" => {
            let cs: Vec<(usize, char)> = text.char_indices().collect();
            for (k, &(i, c)) in cs.iter().enumerate() {
                let prev = k.checked_sub(1).map(|j| cs[j].1);
                let next = cs.get(k + 1).map(|&(_, c)| c);
                let both_han = prev.is_some_and(han) && next.is_some_and(han);
                let hit = match label {
                    "防和谐间隔符" => both_han && MASK_CHARS.contains(&c),
                    "干扰符" => both_han && JAM_CHARS.contains(&c),
                    "半角标点符号" => {
                        HALF_PUNCT.contains(&c) && (prev.is_some_and(han) || next.is_some_and(han))
                    }
                    _ => SPECIAL_CHARS.contains(&c),
                };
                if hit {
                    return Some(i..i + c.len_utf8());
                }
            }
            None
        }
        "中文间空格" => {
            let cs: Vec<(usize, char)> = text.char_indices().collect();
            for (k, &(i, c)) in cs.iter().enumerate() {
                if !matches!(c, ' ' | '\u{3000}') {
                    continue;
                }
                let prev_han = k.checked_sub(1).is_some_and(|j| han(cs[j].1));
                let mut end = k;
                while end < cs.len() && matches!(cs[end].1, ' ' | '\u{3000}') {
                    end += 1;
                }
                let next_han = cs.get(end).is_some_and(|&(_, c)| han(c));
                if prev_han && next_han {
                    let byte_end = cs.get(end).map_or(text.len(), |&(i, _)| i);
                    return Some(i..byte_end);
                }
            }
            None
        }
        _ => None,
    }
}

/// 定位命中行内**全部**同类问题的字节范围（NG-023）：逐处推进，
/// 使「全部同类修复」覆盖同一行的多处命中，而不只是第一处。
pub fn locate_all(label: &str, text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset < text.len() {
        let Some(r) = locate(label, &text[offset..]) else {
            break;
        };
        if r.end == 0 {
            break;
        }
        out.push((offset + r.start)..(offset + r.end));
        offset += r.end;
    }
    out
}

/// 与 `scan` 的 `split('\n')` 行号一致的各行起始字节偏移（1 起行号 → 下标 0 起）。
fn line_byte_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut pos = 0usize;
    for seg in text.split('\n') {
        starts.push(pos);
        pos += seg.len() + 1;
    }
    starts
}

/// 把「trim 行文本内 span」换算为标题/正文字段内的绝对字节范围（NG-021）。
/// `heading_len` 为标题串字节长度；`line_start` 为该物理行在拼接文本中的起始偏移；
/// `raw` 为未 trim 的原始行。命中完全落在标题内归 Heading，落在正文内归 Body。
fn field_range(
    heading_len: usize,
    line_start: usize,
    raw: &str,
    span: Range<usize>,
) -> (TextField, Range<usize>) {
    let lead = raw.len() - raw.trim_start().len();
    let a = line_start + lead + span.start;
    let b = line_start + lead + span.end;
    if b <= heading_len {
        (TextField::Heading, a..b)
    } else {
        (
            TextField::Body,
            a.saturating_sub(heading_len)..b.saturating_sub(heading_len),
        )
    }
}

/// 保守单点修复：返回 (行文本内字节范围, 替换文本)。
/// 仅覆盖字符级无歧义的类别（半角标点→全角、中文间空格/间隔符/干扰符删除、
/// 繁体单字→简体）；拼音走用户词表确认，其余类别仅人工复核（报告 §6.2）。
/// 与 [`locate`] 同一判据，保证「定位到的那一处」就是「修复的那一处」。
/// 该标签是否支持「修复此处 / 同类批量」最小替换（报告 §6.2）。
/// 其余标签需整类方案、词表授权或人工复核，不走单点替换。
pub fn single_fixable(label: &str) -> bool {
    matches!(
        label,
        "半角标点符号" | "中文间空格" | "防和谐间隔符" | "干扰符" | "繁体字"
    )
}

pub fn single_fix(label: &str, text: &str) -> Option<(Range<usize>, String)> {
    let span = locate(label, text)?;
    let replacement = replacement_for(label, &text[span.clone()])?;
    Some((span, replacement))
}

/// 给定命中片段，计算最小替换文本（NG-023：供逐处修复复用同一判据）。
/// 与 [`single_fix`] 同一规则；不可靠自动修复的片段返回 None。
pub fn replacement_for(label: &str, piece: &str) -> Option<String> {
    let replacement = match label {
        "半角标点符号" => {
            let c = piece.chars().next()?;
            match c {
                ',' => "，",
                '.' => "。",
                '!' => "！",
                '?' => "？",
                ';' => "；",
                ':' => "：",
                _ => return None,
            }
            .to_owned()
        }
        "中文间空格" | "干扰符" => String::new(),
        // NG-022：·/• 可能是合法人名间隔符（如 安·娜），只提示不默认删除；
        // 仅高置信度的 */|/^ 等屏蔽变体才提供单点删除。
        "防和谐间隔符" => {
            if matches!(piece.chars().next(), Some('·' | '•')) {
                return None;
            }
            String::new()
        }
        "繁体字" => convert::to_simplified(piece),
        _ => return None,
    };
    Some(replacement)
}

/// 一条审阅词命中：词 + 章节下标 + 章内行号（1 起，含标题行）+ 行文本与字节范围。
/// 供审阅词扫描给出具体命中位置而不只是总数（报告 §6.2）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermHit {
    pub term: String,
    pub chapter: usize,
    pub line: usize,
    /// NG-061：行文本以 Arc 共享，同一行多处命中复用一份。
    pub text: Arc<str>,
    pub span: Range<usize>,
    /// 命中所在字段（NG-021）。
    pub field: TextField,
    /// 命中在该字段内的绝对字节范围（NG-021），界面直接消费。
    pub range: Range<usize>,
}

/// 全书审阅词命中位置。与 [`audit_hits`] 同一口径（标题+正文、trim 行文本）；
/// 重叠词最长优先，与 [`scan_terms`] 一致。空词典返回空列表。
pub fn term_hits(book: &crate::model::OwnedBook, terms: &[String]) -> crate::Result<Vec<TermHit>> {
    let mut sorted: Vec<&str> = terms
        .iter()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    if sorted.is_empty() {
        return Ok(Vec::new());
    }
    sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
    sorted.dedup();
    let pattern = sorted
        .iter()
        .map(|s| regex::escape(s))
        .collect::<Vec<_>>()
        .join("|");
    let re = regex::Regex::new(&pattern).map_err(|e| crate::Error::RegexCompile {
        rule: "词典扫描".into(),
        message: e.to_string(),
    })?;
    let mut out = Vec::new();
    for (ci, c) in book.chapters.iter().enumerate() {
        let heading = c.heading.clone().unwrap_or_default();
        let heading_len = heading.len();
        let text = format!("{heading}{}", c.body);
        let starts = line_byte_starts(&text);
        for (ln0, raw) in text.split('\n').enumerate() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            let line_start = starts.get(ln0).copied().unwrap_or(0);
            let shared: Arc<str> = Arc::from(line);
            for m in re.find_iter(line) {
                let span = m.start()..m.end();
                let (field, range) = field_range(heading_len, line_start, raw, span.clone());
                out.push(TermHit {
                    term: m.as_str().to_owned(),
                    chapter: ci,
                    line: ln0 + 1,
                    text: shared.clone(),
                    span,
                    field,
                    range,
                });
            }
        }
    }
    out.sort_by_key(|h| (h.chapter, h.line, h.span.start));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn pinyin_restore_only_exact_confirmed_spans() {
        let p = pairs(&[("dēng", "灯"), ("xìngfú", "幸福")]);
        let (out, n) = pinyin_restore("dēng 光了，xìngfú 生活，hello world，māma", &p);
        assert_eq!(n, 2);
        assert!(out.contains("灯 光了"));
        assert!(out.contains("幸福 生活"));
        assert!(out.contains("hello world"));
        assert!(out.contains("māma")); // 未收录，保留
                                       // 子串不替换：dēnglong 整段 ≠ dēng。
        let (out, n) = pinyin_restore("dēnglong", &p);
        assert_eq!(n, 0);
        assert_eq!(out, "dēnglong");
        // 空词表无操作。
        let (out, n) = pinyin_restore("dēng", &[]);
        assert_eq!(n, 0);
        assert_eq!(out, "dēng");
        // 无拼音文本原样。
        let (out, n) = pinyin_restore("普通正文 abc", &p);
        assert_eq!(n, 0);
        assert_eq!(out, "普通正文 abc");
    }

    #[test]
    fn pinyin_restore_preserves_gaps_and_order() {
        let p = pairs(&[("wǒ", "我"), ("nǐ", "你")]);
        let (out, n) = pinyin_restore("wǒ 和 nǐ 一起", &p);
        assert_eq!(n, 2);
        assert_eq!(out, "我 和 你 一起");
    }

    #[test]
    fn scan_terms_single_pass_longest_first() {
        let terms = vec!["张三".to_owned(), "张三丰".to_owned(), "广告".to_owned()];
        let text = "张三丰来了，张三走了，广告广告。";
        // 张三丰 1 处（最长优先）、张三 1 处、广告 2 处。
        assert_eq!(scan_terms(text, &terms).unwrap(), 4);
        assert_eq!(scan_terms(text, &[]).unwrap(), 0);
        assert_eq!(scan_terms("普通正文", &terms).unwrap(), 0);
    }

    #[test]
    fn pinyin_suggestion_pairs_strip_confirmation_note() {
        let pairs = pinyin_suggestion_pairs("他dēng上山顶，sè彩。");
        assert!(pairs.contains(&("dēng".to_owned(), "灯".to_owned())));
        assert!(pairs.contains(&("sè".to_owned(), "色".to_owned())));
        assert!(pinyin_suggestion_pairs("普通英文 hello").is_empty());
    }

    #[test]
    fn audit_hits_locate_chapters_lines_and_duplicate_titles() {
        let book = crate::model::OwnedBook::from_text(
            "第1章 起\n他dēng上山顶。\n第2章 承\n你好,世界。\n第1章 起\n重复正文。\n",
            "书",
            None,
            None,
        )
        .unwrap();
        let hits = audit_hits(&book);
        let py = hits.iter().find(|h| h.label == "拼音").expect("拼音命中");
        assert_eq!(py.chapter, 0);
        assert_eq!(py.line, 2); // 标题为第 1 行
        assert!(hits
            .iter()
            .any(|h| h.label == "半角标点符号" && h.chapter == 1));
        // 重复章节名跨章统计：同名 2 次记 1，指向重复出现处。
        let dup: Vec<_> = hits.iter().filter(|h| h.label == "重复章节名").collect();
        assert_eq!(dup.len(), 1);
        assert_eq!(dup[0].chapter, 2);
        // 与 quick_audit 的计数一致（除重复章节名按全书统计外）。
        let findings = quick_audit(&book.to_text());
        let total: usize = findings.iter().map(|f| f.count).sum();
        assert!(total >= hits.len());
    }

    /// §6.2：locate 与 single_fix 同一判据，定位到的就是修复的那一处。
    #[test]
    fn single_fixable_covers_exactly_the_minimal_labels() {
        for label in LABELS {
            if !single_fixable(label) {
                // 非单点标签在任何样本上都不给出最小替换。
                assert!(
                    single_fix(label, "你好,世界。防*和谐 dēng").is_none(),
                    "{label}"
                );
            }
        }
        for label in [
            "半角标点符号",
            "中文间空格",
            "防和谐间隔符",
            "干扰符",
            "繁体字",
        ] {
            assert!(single_fixable(label), "{label}");
        }
    }

    #[test]
    fn locate_and_single_fix_agree_on_first_spot() {
        // 半角标点：首个与汉字邻接的半角逗号 → 全角。
        let text = "你好,世界, again";
        let span = locate("半角标点符号", text).unwrap();
        assert_eq!(&text[span.clone()], ",");
        let (fix_span, repl) = single_fix("半角标点符号", text).unwrap();
        assert_eq!(fix_span, span);
        assert_eq!(repl, "，");

        // 中文间空格：两汉字间的空格段整段删除。
        let text = "甲 乙　丙";
        let (span, repl) = single_fix("中文间空格", text).unwrap();
        assert_eq!(&text[span], " ");
        assert_eq!(repl, "");

        // 防和谐间隔符：两汉字间的 * 删除。
        let text = "防*和谐";
        let (span, repl) = single_fix("防和谐间隔符", text).unwrap();
        assert_eq!(&text[span], "*");
        assert_eq!(repl, "");

        // 繁体字：首个繁体单字 → 简体。
        let text = "頭髮很黑";
        let (span, repl) = single_fix("繁体字", text).unwrap();
        assert_eq!(&text[span], "頭");
        assert_eq!(repl, "头");

        // 拼音：定位到首个带声调音节。
        let text = "dēng 光了";
        let span = locate("拼音", text).unwrap();
        assert_eq!(&text[span], "dēng");
        // 拼音不走 single_fix（须用户词表确认）。
        assert!(single_fix("拼音", text).is_none());

        // 无法可靠单点定位的类别返回 None。
        assert!(locate("不匹配括号", "（甲").is_none());
        assert!(single_fix("引号不匹配", "“甲").is_none());
    }

    /// §6.2：同音多候选，首位与旧建议一致。
    #[test]
    fn pinyin_candidates_first_matches_suggestion() {
        assert_eq!(pinyin_candidates("dēng"), &["灯", "登", "蹬"]);
        assert_eq!(pinyin_candidates("tā"), &["他", "她", "它"]);
        assert!(pinyin_candidates("unknown").is_empty());
        let sug = pinyin_suggestions("dēng 光了");
        assert_eq!(sug.len(), 1);
        assert!(sug[0].1.starts_with("灯"));
    }

    /// §6.2：审阅词扫描给出具体命中位置（章/行/字节范围），最长优先。
    #[test]
    fn term_hits_locate_each_occurrence() {
        let book = crate::model::OwnedBook::from_text(
            "第1章 甲\n敏感词出现在这里\n第二行也有敏感词\n第2章 乙\n敏感词组长词优先\n",
            "书",
            None,
            None,
        )
        .unwrap();
        let terms = vec!["敏感词".to_string(), "敏感词组".to_string()];
        let hits = term_hits(&book, &terms).unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].chapter, 0);
        assert_eq!(hits[0].line, 2); // 标题为第 1 行
        assert_eq!(&hits[0].text[hits[0].span.clone()], "敏感词");
        // 最长优先：「敏感词组」整体命中，不再拆出「敏感词」。
        let last = hits.last().unwrap();
        assert_eq!(last.term, "敏感词组");
        assert_eq!(last.chapter, 1);
        // 空词典不报错、无命中。
        assert!(term_hits(&book, &[]).unwrap().is_empty());
    }

    /// NG-021：命中绝对字节范围直接落在正文正确行，消除「含标题行号-1」偏移。
    #[test]
    fn audit_hit_range_points_to_correct_body_line() {
        let book = crate::model::OwnedBook::from_text("第1章\n甲,乙。\n丙丁。\n", "书", None, None)
            .unwrap();
        let hits = audit_hits(&book);
        let h = hits
            .iter()
            .find(|h| h.label == "半角标点符号")
            .expect("半角命中");
        assert_eq!(h.chapter, 0);
        assert_eq!(h.line, 2); // 展示行号含标题
        assert_eq!(h.field, TextField::Body);
        let r = h.range.clone().expect("精确区间");
        let body = &book.chapters[0].body;
        assert_eq!(&body[r.clone()], ",");
        // 区间落在正文第一行（首个换行之前），而非第二行「丙丁。」。
        let first_nl = body.find('\n').unwrap();
        assert!(r.end <= first_nl, "range={r:?} first_nl={first_nl}");
    }

    /// NG-023：同一行多处同类命中全部展开，供同类修复全覆盖。
    #[test]
    fn audit_hits_expand_all_occurrences_in_one_line() {
        let book =
            crate::model::OwnedBook::from_text("第1章\n甲,乙,丙。\n", "书", None, None).unwrap();
        let hits: Vec<_> = audit_hits(&book)
            .into_iter()
            .filter(|h| h.label == "半角标点符号")
            .collect();
        assert_eq!(hits.len(), 2, "{hits:?}");
        let body = &book.chapters[0].body;
        for h in &hits {
            let r = h.range.clone().unwrap();
            assert_eq!(&body[r], ",");
        }
        assert_ne!(hits[0].range, hits[1].range);
        // 与快速审核计数一致（按出现次数）。
        let findings = quick_audit(&book.to_text());
        let half = findings.iter().find(|f| f.label == "半角标点符号").unwrap();
        assert_eq!(half.count, 2);
    }

    /// NG-022：合法人名间隔符 ·/• 不提供默认删除；高置信屏蔽变体仍可修。
    #[test]
    fn name_separator_is_not_auto_deleted() {
        assert!(single_fix("防和谐间隔符", "安·娜。").is_none());
        assert!(replacement_for("防和谐间隔符", "·").is_none());
        assert!(replacement_for("防和谐间隔符", "•").is_none());
        // 高置信度的 * 仍可单点删除。
        let (span, rep) = single_fix("防和谐间隔符", "防*和谐").unwrap();
        assert_eq!(rep, "");
        assert_eq!(&"防*和谐"[span], "*");
    }

    /// NG-048：长段落（>80 字）中靠后的命中也能定位，不受摘要截断限制。
    #[test]
    fn audit_locates_hits_beyond_80_char_summary() {
        let long = "中".repeat(100);
        let text = format!("第1章\n甲,{long},乙。\n");
        let book = crate::model::OwnedBook::from_text(&text, "书", None, None).unwrap();
        let hits: Vec<_> = audit_hits(&book)
            .into_iter()
            .filter(|h| h.label == "半角标点符号")
            .collect();
        assert_eq!(hits.len(), 2, "长段落两处半角逗号都须定位");
        let findings = quick_audit(&book.to_text());
        let half = findings.iter().find(|f| f.label == "半角标点符号").unwrap();
        assert_eq!(half.count, 2);
    }

    /// NG-061：同一行多处命中共用一份行文本 Arc，内存不随命中数平方增长。
    #[test]
    fn audit_hits_share_line_text_arc() {
        let line = "龍".repeat(200);
        let text = format!("第1章\n{line}\n");
        let book = crate::model::OwnedBook::from_text(&text, "书", None, None).unwrap();
        let hits: Vec<_> = audit_hits(&book)
            .into_iter()
            .filter(|h| h.label == "繁体字")
            .collect();
        assert!(hits.len() >= 100);
        let first = &hits[0].text;
        assert!(
            hits.iter().all(|h| std::sync::Arc::ptr_eq(&h.text, first)),
            "同一行命中须共享文本"
        );
    }

    /// NG-064：审核跳过图片路径内的半角句号，修复不改扩展名。
    #[test]
    fn audit_skips_half_punct_inside_image_path() {
        let book =
            crate::model::OwnedBook::from_text("第1章\n甲,乙。![图](插图.png)\n", "书", None, None)
                .unwrap();
        let hits: Vec<_> = audit_hits(&book)
            .into_iter()
            .filter(|h| h.label == "半角标点符号")
            .collect();
        assert_eq!(hits.len(), 1, "只命中正文逗号，不命中图片路径句号");
        let body = &book.chapters[0].body;
        assert_eq!(&body[hits[0].range.clone().unwrap()], ",");
    }

    /// NG-103/104：受保护排除数与命中清单出自同一次展开（同一口径）。
    #[test]
    fn audit_hits_counted_reports_protected_exclusions() {
        let book =
            crate::model::OwnedBook::from_text("第1章\n甲,乙。![图](插图.png)\n", "书", None, None)
                .unwrap();
        let (hits, protected, by_label) = audit_hits_counted(&book);
        let half: Vec<_> = hits.iter().filter(|h| h.label == "半角标点符号").collect();
        assert_eq!(half.len(), 1, "只命中正文逗号");
        assert_eq!(protected, 1, "图片路径句号计入同源保护排除");
        // 包装函数与计数版命中一致。
        assert_eq!(audit_hits(&book).len(), hits.len());
        // NG-104：类别计数之和 = 保护后命中 + 受保护排除（同一口径）。
        let half_idx = LABELS.iter().position(|&l| l == "半角标点符号").unwrap();
        assert_eq!(by_label[half_idx], 2, "逗号 1 + 受保护句号 1");
        assert_eq!(
            by_label.iter().sum::<usize>(),
            hits.len() + protected,
            "类别计数之和须等于检测总数"
        );
    }

    /// NG-079：图片引用整体语法保护——紧邻中文的感叹号 `!` 不被当作半角标点修复。
    #[test]
    fn audit_protects_image_markup_bang() {
        let book =
            crate::model::OwnedBook::from_text("第1章\n见图![示意](插图.png)\n", "书", None, None)
                .unwrap();
        let hits: Vec<_> = audit_hits(&book)
            .into_iter()
            .filter(|h| h.label == "半角标点符号")
            .collect();
        assert!(hits.is_empty(), "图片标记 ! 与路径句号均须保护：{hits:?}");
    }

    /// NG-021：审阅词命中同样给出正文字段绝对区间。
    #[test]
    fn term_hit_range_points_to_correct_body_line() {
        let book = crate::model::OwnedBook::from_text(
            "第1章\n第一行正常。\n这里有敏感词。\n",
            "书",
            None,
            None,
        )
        .unwrap();
        let hits = term_hits(&book, &["敏感词".to_string()]).unwrap();
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        assert_eq!(h.field, TextField::Body);
        assert_eq!(&book.chapters[0].body[h.range.clone()], "敏感词");
    }
}
