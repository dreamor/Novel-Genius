//! 对已归一为 LF 的文本分章。按顺序拼接各章的 `heading.unwrap_or("")` 和 `body`
//! 可逐字节还原输入；展示标题不参与还原。

use crate::{Error, Result};
use regex::Regex;

#[derive(Debug, Clone)]
pub struct Book<'a> {
    pub title: String,
    pub author: Option<String>,
    pub chapters: Vec<Chapter<'a>>,
}

#[derive(Debug, Clone)]
pub struct Chapter<'a> {
    /// 去掉首尾空白的整行标题，或自动生成的“序”/“正文”。
    pub title: String,
    pub body: &'a str,
    /// 原始标题行，含缩进、尾空白及行末 LF（如有）。
    pub heading: Option<&'a str>,
    /// 分章时推断，编辑后以已确认的层级为准；导出不再解析展示标题。
    pub level: u8,
}

/// 默认和自定义正则都在去掉首尾空白的非空行上从行首匹配，不要求匹配整行。
/// 自定义规则完全替代默认规则。首个标题前只要有字节（即使仅空行）就保留为“序”。
/// 等同于 [`split_with_additional`] 传 `None`。
pub fn split<'a>(
    text: &'a str,
    title: &str,
    author: Option<&str>,
    pattern: Option<&str>,
) -> Result<Book<'a>> {
    split_with_additional(text, title, author, pattern, None)
}

/// 在 `split` 的主规则（默认或自定义）之外，`additional` 非空时也在去掉首尾
/// 空白的行上从行首匹配，命中即为切点；与主规则命中的行合并去重，同一行只切一次。
/// `None` 或空串等同于 `split`。附加正则编译失败或可匹配空串时报错。
pub fn split_with_additional<'a>(
    text: &'a str,
    title: &str,
    author: Option<&str>,
    pattern: Option<&str>,
    additional: Option<&str>,
) -> Result<Book<'a>> {
    let title = title.trim();
    if title.is_empty() {
        return Err(Error::Book("书名不能为空".into()));
    }
    if text.trim().is_empty() {
        return Err(Error::Book("文本不能为空".into()));
    }
    let custom = pattern
        .map(Regex::new)
        .transpose()
        .map_err(|e| Error::Book(format!("分章正则编译失败: {e}")))?;
    if custom.as_ref().is_some_and(|re| re.is_match("")) {
        return Err(Error::Book(
            "分章正则不能匹配空串，请提供明确的标题条件".into(),
        ));
    }
    let extra = additional
        .filter(|s| !s.is_empty())
        .map(Regex::new)
        .transpose()
        .map_err(|e| Error::Book(format!("附加分章正则编译失败: {e}")))?;
    if extra.as_ref().is_some_and(|re| re.is_match("")) {
        return Err(Error::Book(
            "附加分章正则不能匹配空串，请提供明确的标题条件".into(),
        ));
    }

    let mut chapters = Vec::new();
    let mut heading: Option<&str> = None;
    let mut body_start = 0;
    let mut offset = 0;
    for raw in text.split_inclusive('\n') {
        let start = offset;
        offset += raw.len();
        let line = raw.trim();
        let is_heading = match &custom {
            Some(re) => re.find(line).is_some_and(|m| m.start() == 0),
            None => crate::heading::parse(raw).is_some_and(|h| {
                h.split && !(h.echoes_chapter(heading) && text[body_start..start].trim().is_empty())
            }),
        } || extra
            .as_ref()
            .is_some_and(|re| re.find(line).is_some_and(|m| m.start() == 0));
        if !is_heading {
            continue;
        }
        if start > 0 {
            chapters.push(Chapter {
                title: heading.map_or("序", str::trim).to_owned(),
                level: heading.map_or(1, crate::model::detect_level),
                body: &text[body_start..start],
                heading,
            });
        }
        heading = Some(raw);
        body_start = offset;
    }
    chapters.push(Chapter {
        title: heading.map_or("正文", str::trim).to_owned(),
        level: heading.map_or(1, crate::model::detect_level),
        body: &text[body_start..],
        heading,
    });
    Ok(Book {
        title: title.to_owned(),
        author: author
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        chapters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_round_trip(text: &str, book: &Book<'_>) {
        let mut rest = text;
        for chapter in &book.chapters {
            rest = rest.strip_prefix(chapter.heading.unwrap_or("")).unwrap();
            rest = rest.strip_prefix(chapter.body).unwrap();
        }
        assert!(rest.is_empty());
    }

    #[test]
    fn preface_indentation_and_empty_chapters() {
        let text = "\n引言\n　第一节 晨光  \n第2章：夜\n  保留空格 \n\nCHAPTER 3";
        let book = split(text, " 书 ", Some(" 作者 "), None).unwrap();
        assert_eq!(book.title, "书");
        assert_eq!(book.author.as_deref(), Some("作者"));
        let c = &book.chapters;
        assert_eq!(c.len(), 4);
        assert_eq!(c[0].title, "序");
        assert_eq!(c[0].heading, None);
        assert_eq!(c[0].body, "\n引言\n");
        assert_eq!(c[1].title, "第一节 晨光");
        assert_eq!(c[1].heading, Some("　第一节 晨光  \n"));
        assert_eq!(c[1].body, "");
        assert_eq!(c[2].body, "  保留空格 \n\n");
        assert_eq!(c[3].heading, Some("CHAPTER 3"));
        assert_eq!(c[3].body, "");
        check_round_trip(text, &book);
    }

    #[test]
    fn leading_blank_lines_stay_before_the_heading() {
        let text = "\n \t\n第1章\n末行";
        let book = split(text, "书", None, None).unwrap();
        assert_eq!(book.chapters.len(), 2);
        assert_eq!(book.chapters[0].body, "\n \t\n");
        assert_eq!(book.chapters[1].body, "末行");
        check_round_trip(text, &book);
    }

    #[test]
    fn prose_is_not_a_heading() {
        let text = "\n见第1章或 Chapter 2\n第一章 讲的是春天。\nChapter 12th\n";
        let book = split(text, "书", None, None).unwrap();
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.chapters[0].title, "正文");
        assert_eq!(book.chapters[0].heading, None);
        assert_eq!(book.chapters[0].body, text);
    }

    #[test]
    fn custom_pattern_replaces_defaults_and_matches_only_at_start() {
        let text = "  @开篇。 \n第1章\n提到 @开篇\n　#结束\n";
        let book = split(text, "书", None, Some("#|@")).unwrap();
        assert_eq!(book.chapters.len(), 2);
        assert_eq!(book.chapters[0].title, "@开篇。");
        assert_eq!(book.chapters[0].body, "第1章\n提到 @开篇\n");
        assert_eq!(book.chapters[1].title, "#结束");
        check_round_trip(text, &book);
    }

    #[test]
    fn explicit_separator_allows_a_sentence_as_title() {
        let text = "第1章 ：雨停了。\n第二章，雨又来了。\nChapter 2: Rain";
        let book = split(text, "书", None, None).unwrap();
        assert_eq!(book.chapters.len(), 2);
        assert_eq!(book.chapters[0].body, "第二章，雨又来了。\n");
        check_round_trip(text, &book);
    }

    #[test]
    #[ignore = "设置 NOVEL_GENIUS_REFERENCE_TXT 为本地 UTF-8 样本的绝对路径"]
    fn reference_txt() {
        let path = std::env::var_os("NOVEL_GENIUS_REFERENCE_TXT").unwrap();
        let source = std::fs::read_to_string(path).unwrap();
        let text = source.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let book = split(&text, "样本", None, None).unwrap();
        assert_eq!(book.chapters.len(), 1578);
        assert!(book.chapters[0].heading.is_none());
        assert!(book.chapters[1..].iter().all(|c| c.heading.is_some()));
        check_round_trip(&text, &book);
    }

    #[test]
    fn invalid_inputs() {
        assert!(split(" \n　", "书", None, None).is_err());
        assert!(split("内容", "　", None, None).is_err());
        assert!(split("内容", "书", None, Some("[")).is_err());
        assert!(split("内容", "书", None, Some("^\\s*")).is_err());
    }
}
