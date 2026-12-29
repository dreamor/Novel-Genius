//! 单本和批量共用的正文整理方案。以已确认的章节为边界，不从排版结果反推目录。
use crate::{
    heading::{self, NumberStyle},
    model::OwnedBook,
    preset::{format::protected, FormatOptions, Punctuation},
    Error, Result,
};
use serde::{Deserialize, Serialize};

/// 缺省字段一律关闭。规则库和导出样式由调用端另存，不随排版开关隐式授权。
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plan {
    pub trim_trailing: bool,
    pub compact_han: bool,
    pub decode_han: bool,
    pub split_sentences: bool,
    pub restore_mask: bool,
    pub punctuation: Punctuation,
    pub digits: Punctuation,
    pub letters: Punctuation,
    /// 仅重排同一父节点下连续的高置信度章节。
    pub reorder: bool,
    /// 仅在连续等宽行提供断行证据时启用续行；显式阈值优先。
    pub detect_wrap: bool,
    /// None 保留，Some("") 顶格，或最多 32 个半角/全角空格、Tab。
    pub indent: Option<String>,
    pub join_after: Option<usize>,
    /// None 不动标题；Some(Keep) 整理标题但保留编号写法。不重编号。
    pub numbers: Option<NumberStyle>,
    /// 物理标题前后，0–16 行；相邻空章共用一个间隔。
    pub blank_lines: Option<usize>,
    pub normalize_ellipsis: bool,
    pub normalize_dash: bool,
    /// 同一行内成对的直引号转弯曲引号（“”‘’）；落单、URL 内、英文单词内部不动，幂等。
    pub normalize_quotes: bool,
    /// 连续重复全角终止标点保守归一（。。。→。），默认关、预览确认；语义待老工具差分。
    pub normalize_punct_runs: bool,
    /// 相邻正文段之间，0–16 行；不跨手工切点。
    pub paragraph_blank_lines: Option<usize>,
    /// 简繁转换（M6 可选末步）。None 不转换；字级映射，一简多繁需人工复核。
    pub convert: Option<crate::convert::Variant>,
    /// 简→繁保守词组消歧（默认关闭）。仅对 [`Variant::Traditional`] 生效，
    /// 在字级映射前按 curated 高频词组纠正一简多繁；**部分覆盖，非 OpenCC 质量**，
    /// 需人工复核。繁→简为多对一无歧义，此开关对其无效。
    pub convert_phrases: bool,
}

impl Plan {
    /// 基础整理不改变标点、段落和标题，不开启屏蔽码删除。
    pub fn standard() -> Self {
        Self {
            trim_trailing: true,
            compact_han: true,
            decode_han: true,
            ..Self::default()
        }
    }

    fn format(&self) -> FormatOptions<'_> {
        FormatOptions {
            trim_trailing: self.trim_trailing,
            compact_han: self.compact_han,
            decode_han: self.decode_han,
            split_sentences: self.split_sentences,
            restore_mask: self.restore_mask,
            punctuation: self.punctuation,
            digits: self.digits,
            letters: self.letters,
            indent: self.indent.as_deref(),
            join_after: self.join_after,
            normalize_ellipsis: self.normalize_ellipsis,
            normalize_dash: self.normalize_dash,
            normalize_quotes: self.normalize_quotes,
            normalize_punct_runs: self.normalize_punct_runs,
        }
    }

    pub fn validate(&self) -> Result<()> {
        self.format().validate()?;
        if self
            .blank_lines
            .max(self.paragraph_blank_lines)
            .is_some_and(|n| n > 16)
        {
            return Err(Error::Edit("标题和段落空行数须在 0–16 之间".into()));
        }
        // 去掉空行后再次执行续行将丢失原有段落边界。
        if (self.join_after.is_some() || self.detect_wrap) && self.paragraph_blank_lines == Some(0)
        {
            return Err(Error::Edit("硬回车续行不能同时清除段间空行".into()));
        }
        Ok(())
    }

    /// 原子提交。返回实际发生变化的章节数，同一章内多次修改只计一次。
    pub fn apply(&self, book: &mut OwnedBook) -> Result<usize> {
        Ok(self.apply_counted(book)?.changed)
    }

    pub(crate) fn apply_counted(&self, book: &mut OwnedBook) -> Result<Changes> {
        self.validate()?;
        let mut stats = Changes::default();
        if self == &Self::default() {
            return Ok(stats);
        }
        let mut next = book.clone();
        // 在规范标题之前判断排序资格，按最终顺序计算标题间距。
        if self.reorder {
            stats.moved = heading::reorder(&mut next)?;
        }
        let format = self.format();
        if format != FormatOptions::default() || self.detect_wrap {
            for c in &mut next.chapters {
                if self.detect_wrap && self.join_after.is_none() {
                    stats.joined += join_wrapped(&mut c.body);
                }
                let preview = format.preview(&c.body)?;
                let counts = &preview.counts;
                stats.decoded += counts.decoded;
                stats.entity_delta += counts.entity_delta;
                stats.ellipsis += counts.ellipsis;
                stats.ellipsis_delta += counts.ellipsis_delta;
                stats.dash += counts.dash;
                stats.dash_delta += counts.dash_delta;
                stats.quotes += counts.quotes;
                stats.masks += counts.masks;
                stats.punct_runs += counts.punct_runs;
                stats.punct_runs_delta += counts.punct_runs_delta;
                stats.indents += counts.indents;
                stats.joined += counts.joined;
                c.body = preview.into_text();
            }
        }
        if let Some(style) = self.numbers {
            let old: Vec<_> = next.chapters.iter().map(|c| c.heading.clone()).collect();
            heading::normalize(&mut next, style)?;
            stats.titles = next
                .chapters
                .iter()
                .zip(old)
                .filter(|(c, h)| c.heading != *h)
                .count();
        }
        if self.blank_lines.is_some() || self.paragraph_blank_lines.is_some() {
            for i in 0..next.chapters.len() {
                let before_heading = next
                    .chapters
                    .get(i + 1)
                    .is_some_and(|c| c.heading.is_some());
                let c = &mut next.chapters[i];
                if self.blank_lines.is_some() && (before_heading || !c.body.trim().is_empty()) {
                    if let Some(h) = &mut c.heading {
                        if !h.ends_with('\n') {
                            h.push('\n');
                        }
                    }
                }
                c.body = self.space_body(&c.body, c.heading.is_some(), before_heading);
            }
        }
        if let Some(variant) = self.convert {
            // 词组消歧仅简→繁且显式开启时生效；否则保持字级（向后兼容）。
            let phrased = self.convert_phrases && variant == crate::convert::Variant::Traditional;
            let conv = |s: &str| -> String {
                if phrased {
                    crate::convert::to_traditional_phrased(s)
                } else {
                    variant.apply(s)
                }
            };
            next.title = conv(&next.title);
            next.author = next.author.as_deref().map(conv);
            for c in &mut next.chapters {
                c.title = conv(&c.title);
                if let Some(h) = &mut c.heading {
                    *h = conv(h);
                }
                // NG-040：简繁转换保护图片路径/HTML/URL，只转换普通正文与 alt。
                c.body = crate::epub::transform_preserving_structure(&c.body, conv);
            }
        }
        let changed = book
            .chapters
            .iter()
            .zip(&next.chapters)
            .filter(|(a, b)| a != b)
            .count();
        if changed != 0 || book.title != next.title || book.author != next.author {
            *book = next;
        }
        stats.changed = changed;
        Ok(stats)
    }

    // 内部文本为 LF。空白放在 body 而不是 heading，保证标题始终只有一行。
    // 延迟写出间隔，直到知道两侧的行类型；只替换指定间隔，不 trim 正文或缩进。
    fn space_body(&self, body: &str, after_heading: bool, before_heading: bool) -> String {
        let mut out = String::with_capacity(body.len());
        let mut previous = after_heading.then_some(true);
        let mut start = 0;
        let mut offset = 0;
        for raw in body.split_inclusive('\n') {
            let line = raw.trim();
            if !line.is_empty() {
                let title = protected(line);
                let count = match previous {
                    Some(prev_title) if prev_title || title => self.blank_lines,
                    Some(_) => self.paragraph_blank_lines,
                    None => None,
                };
                if let Some(n) = count {
                    out.extend(std::iter::repeat_n('\n', n));
                } else {
                    out.push_str(&body[start..offset]);
                }
                out.push_str(raw);
                previous = Some(title);
                start = offset + raw.len();
            }
            offset += raw.len();
        }
        if let Some(n) = self.blank_lines.filter(|_| before_heading) {
            // 书首纯空白的自动序不产生前导空行；相邻两个标题只生成一份间距。
            if previous.is_some() {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.extend(std::iter::repeat_n('\n', n));
            }
        } else if !(self.blank_lines.is_some() && after_heading && start == 0) {
            out.push_str(&body[start..]);
        }
        out
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Changes {
    pub changed: usize,
    pub moved: usize,
    pub titles: usize,
    pub decoded: usize,
    pub entity_delta: i64,
    pub ellipsis: usize,
    pub ellipsis_delta: i64,
    pub dash: usize,
    pub dash_delta: i64,
    pub quotes: usize,
    pub masks: usize,
    pub joined: usize,
    pub indents: usize,
    pub punct_runs: usize,
    pub punct_runs_delta: i64,
}

// 仅连接至少三条连续等宽、无句末标点的汉字行及其短尾行。缩进、引语、
// 标题候选和空行均中断推断；不把局部证据推广到全书。
fn join_wrapped(body: &mut String) -> usize {
    let han = |ch: char| matches!(ch, '\u{3400}'..='\u{9fff}');
    let lines = body.split_inclusive('\n');
    let mut start = 0;
    let mut width = 0;
    let mut run = 0;
    let mut cuts = Vec::new();
    for line in lines {
        let raw = line.trim_end();
        let text = raw.trim_start();
        let n = text.chars().count();
        let safe = text.starts_with(han)
            && !text.contains(['“', '”', '「', '」', '『', '』', '"'])
            && !protected(text);
        let full = safe && text.ends_with(han) && (20..=100).contains(&n);
        let continues = safe && text == raw && run > 0 && n <= width;
        if continues && ((full && n == width) || run >= 3) {
            cuts.push(start);
        }
        if full && continues && n == width {
            run += 1;
        } else {
            if run > 0 && run < 3 {
                cuts.truncate(cuts.len() - (run - 1));
            }
            run = usize::from(full && !continues);
            width = n;
        }
        start += line.len();
    }
    if run > 0 && run < 3 {
        cuts.truncate(cuts.len() - (run - 1));
    }
    if !cuts.is_empty() {
        let mut result = String::with_capacity(body.len());
        let mut from = 0;
        for &end in &cuts {
            result.push_str(body[from..end].trim_end());
            from = end;
        }
        result.push_str(&body[from..]);
        *body = result;
    }
    cuts.len()
}

/// 智能整理不自动授权规则，不重编号、不删章。
pub fn auto_plan() -> Plan {
    Plan {
        normalize_ellipsis: true,
        normalize_dash: true,
        normalize_quotes: true,
        numbers: Some(NumberStyle::Keep),
        reorder: true,
        detect_wrap: true,
        indent: Some("　　".into()),
        blank_lines: Some(1),
        paragraph_blank_lines: Some(1),
        ..Plan::standard()
    }
}

/// 兼容仅需默认排版的调用方；完整处理由 workflow::Workflow 组织。
pub fn auto_organize(book: &mut OwnedBook) -> Result<(usize, usize)> {
    let stats = auto_plan().apply_counted(book)?;
    Ok((stats.changed, stats.moved))
}

/// 保守整理：仅修复明确的格式问题（清洗/标点/标题间距规范化/按章号重排），
/// 不改正文缩进、不续行硬回车、不重编号、不删章。适合怕动版式的用户。
pub fn conservative_plan() -> Plan {
    Plan {
        normalize_ellipsis: true,
        normalize_dash: true,
        normalize_quotes: true,
        numbers: Some(NumberStyle::Keep),
        reorder: true,
        ..Plan::standard()
    }
}

/// 网文精校：在智能整理基础上额外开启屏蔽码还原与句号分段，
/// 配合已授权的广告/错字规则与拼音词表（由调用方授权）做更深度清理。
pub fn webnovel_plan() -> Plan {
    Plan {
        restore_mask: true,
        split_sentences: true,
        ..auto_plan()
    }
}

/// 命名方案预设（供桌面/CLI 选择）。`自定义` 不在此列（保留用户当前方案）。
pub fn preset_plan(name: &str) -> Option<Plan> {
    match name {
        "智能整理" => Some(auto_plan()),
        "保守整理" => Some(conservative_plan()),
        "网文精校" => Some(webnovel_plan()),
        "Kindle成书" => Some(auto_plan()),
        _ => None,
    }
}

/// 预设对应的电子书样式（报告 5.1 完整制作方案矩阵）。
/// 保守/智能/Kindle 用简洁样式，网文精校用网文护眼样式。
pub fn preset_theme(name: &str) -> Option<crate::epub_style::Theme> {
    use crate::epub_style::Theme;
    match name {
        "智能整理" | "保守整理" | "Kindle成书" => Some(Theme::Simple),
        "网文精校" => Some(Theme::Webnovel),
        _ => None,
    }
}

/// 预设是否默认输出 Kindle 格式（报告 5.1）。Kindle成书默认 EPUB+MOBI，
/// 其余预设默认仅 EPUB（TXT 始终随附）。用户仍可在导出页改格式。
pub fn preset_kindle(name: &str) -> bool {
    name == "Kindle成书"
}
