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
    /// 相邻正文段之间，0–16 行；不跨手工切点。
    pub paragraph_blank_lines: Option<usize>,
    /// 简繁转换（M6 可选末步）。None 不转换；字级映射，一简多繁需人工复核。
    pub convert: Option<crate::convert::Variant>,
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
            indent: self.indent.as_deref(),
            join_after: self.join_after,
            normalize_ellipsis: self.normalize_ellipsis,
            normalize_dash: self.normalize_dash,
            normalize_quotes: self.normalize_quotes,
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
        if self.join_after.is_some() && self.paragraph_blank_lines == Some(0) {
            return Err(Error::Edit("硬回车续行不能同时清除段间空行".into()));
        }
        Ok(())
    }

    /// 原子提交。返回实际发生变化的章节数，同一章内多次修改只计一次。
    pub fn apply(&self, book: &mut OwnedBook) -> Result<usize> {
        self.validate()?;
        if self == &Self::default() {
            return Ok(0);
        }
        let mut next = book.clone();
        let format = self.format();
        if format != FormatOptions::default() {
            for c in &mut next.chapters {
                c.body = format.preview(&c.body)?.into_text();
            }
        }
        if let Some(style) = self.numbers {
            heading::normalize(&mut next, style)?;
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
            next.title = variant.apply(&next.title);
            for c in &mut next.chapters {
                c.title = variant.apply(&c.title);
                if let Some(h) = &mut c.heading {
                    *h = variant.apply(h);
                }
                c.body = variant.apply(&c.body);
            }
        }
        let changed = book
            .chapters
            .iter()
            .zip(&next.chapters)
            .filter(|(a, b)| a != b)
            .count();
        if changed != 0 {
            *book = next;
        }
        Ok(changed)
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

/// 一键自动整理的安全默认方案：基础整理 + 省略号/破折号/直引号规范化。
/// **不含**广告删除、屏蔽码还原、导入规则、重编号、删章——那些需显式授权。
pub fn auto_plan() -> Plan {
    Plan {
        trim_trailing: true,
        compact_han: true,
        decode_han: true,
        normalize_ellipsis: true,
        normalize_dash: true,
        normalize_quotes: true,
        ..Plan::default()
    }
}

/// 一键自动整理：应用 [`auto_plan`] + 按章号稳定重排（修复倒序）。
/// 返回 `(排版改变章数, 重排移动章数)`。内容保真、不删章、不改章号、不动原文件；
/// 调用方把结果作为**一次可撤销事务**提交，无需逐步预览确认。
pub fn auto_organize(book: &mut OwnedBook) -> Result<(usize, usize)> {
    let formatted = auto_plan().apply(book)?;
    let moved = heading::reorder(book)?;
    Ok((formatted, moved))
}
