//! 可编辑书籍模型（owned）。编辑/项目/批处理用它；导出时转成借用的 [`crate::chapter::Book`]。
//! `to_text` 按 `heading + body` 顺序拼接，可还原分章前的文本（删除/重排除外）。

use crate::{
    chapter::{self, Book, Chapter},
    Error, Result,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnedChapter {
    pub title: String,
    pub heading: Option<String>,
    pub body: String,
    /// 0=卷/部/篇，1=章/回，2=节。用于多级目录。
    #[serde(default = "default_level")]
    pub level: u8,
}

fn default_level() -> u8 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnedBook {
    pub title: String,
    pub author: Option<String>,
    pub chapters: Vec<OwnedChapter>,
}

/// 由标题文本推断层级。
pub fn detect_level(title: &str) -> u8 {
    let t = title.trim();
    if regex::Regex::new(
        r"^(第\s*[0-9０-９零〇一二三四五六七八九十百千]+\s*[卷部篇集]|(?i:volume|part)\s*[0-9]+)",
    )
    .unwrap()
    .is_match(t)
    {
        0
    } else if regex::Regex::new(r"^第\s*[0-9０-９零〇一二三四五六七八九十百千]+\s*[节節]")
        .unwrap()
        .is_match(t)
    {
        2
    } else {
        1
    }
}

impl OwnedBook {
    pub fn from_text(
        text: &str,
        title: &str,
        author: Option<&str>,
        pattern: Option<&str>,
    ) -> Result<Self> {
        let book = chapter::split(text, title, author, pattern)?;
        Ok(Self::from_book(&book))
    }

    pub fn from_book(book: &Book<'_>) -> Self {
        Self {
            title: book.title.clone(),
            author: book.author.clone(),
            chapters: book
                .chapters
                .iter()
                .map(|c| OwnedChapter {
                    title: c.title.clone(),
                    heading: c.heading.map(|s| s.to_owned()),
                    body: c.body.to_owned(),
                    level: detect_level(&c.title),
                })
                .collect(),
        }
    }

    /// 拼接回文本（heading + body）。
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        for c in &self.chapters {
            if let Some(h) = &c.heading {
                s.push_str(h);
            }
            s.push_str(&c.body);
        }
        s
    }

    /// 借用视图，供导出。
    pub fn as_book(&self) -> Book<'_> {
        Book {
            title: self.title.clone(),
            author: self.author.clone(),
            chapters: self
                .chapters
                .iter()
                .map(|c| Chapter {
                    title: c.title.clone(),
                    body: &c.body,
                    heading: c.heading.as_deref(),
                })
                .collect(),
        }
    }

    /// 按长度均分（在行边界切），保留全部文本。
    pub fn split_by_length(
        text: &str,
        title: &str,
        author: Option<&str>,
        max_chars: usize,
    ) -> Result<Self> {
        if max_chars == 0 {
            return Err(Error::Book("均分长度必须大于 0".into()));
        }
        let mut chapters = Vec::new();
        let mut cur = String::new();
        let mut count = 0usize;
        let mut idx = 1usize;
        for line in text.split_inclusive('\n') {
            let n = line.chars().count();
            if count > 0 && count + n > max_chars {
                chapters.push(OwnedChapter {
                    title: format!("第{idx}段"),
                    heading: None,
                    body: std::mem::take(&mut cur),
                    level: 1,
                });
                idx += 1;
                count = 0;
            }
            cur.push_str(line);
            count += n;
        }
        if !cur.is_empty() || chapters.is_empty() {
            chapters.push(OwnedChapter {
                title: format!("第{idx}段"),
                heading: None,
                body: cur,
                level: 1,
            });
        }
        Ok(Self {
            title: title.trim().to_owned(),
            author: author
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            chapters,
        })
    }

    /// 合并第 i 章与下一章（保留第 i 章标题）。
    pub fn merge_with_next(&mut self, i: usize) -> Result<()> {
        if i + 1 >= self.chapters.len() {
            return Err(Error::Book("没有下一章可合并".into()));
        }
        let next = self.chapters.remove(i + 1);
        let cur = &mut self.chapters[i];
        if let Some(h) = &next.heading {
            cur.body.push_str(h);
        }
        cur.body.push_str(&next.body);
        Ok(())
    }

    pub fn remove(&mut self, i: usize) -> Result<()> {
        if i >= self.chapters.len() {
            return Err(Error::Book("章节索引越界".into()));
        }
        self.chapters.remove(i);
        Ok(())
    }

    pub fn move_chapter(&mut self, from: usize, to: usize) -> Result<()> {
        if from >= self.chapters.len() || to >= self.chapters.len() {
            return Err(Error::Book("章节索引越界".into()));
        }
        let c = self.chapters.remove(from);
        self.chapters.insert(to, c);
        Ok(())
    }

    pub fn rename(&mut self, i: usize, title: &str) -> Result<()> {
        let c = self
            .chapters
            .get_mut(i)
            .ok_or_else(|| Error::Book("章节索引越界".into()))?;
        c.title = title.trim().to_owned();
        c.level = detect_level(&c.title);
        Ok(())
    }

    /// 在第 i 章 body 的字节偏移（须为行首）插入切分点，拆成两章。
    pub fn split_at(&mut self, i: usize, body_offset: usize) -> Result<()> {
        let c = self
            .chapters
            .get(i)
            .ok_or_else(|| Error::Book("章节索引越界".into()))?;
        if body_offset == 0 || body_offset >= c.body.len() {
            return Err(Error::Book("切分点须在章节正文内部".into()));
        }
        if !c.body.is_char_boundary(body_offset) {
            return Err(Error::Book("切分点不在字符边界".into()));
        }
        if body_offset > 0 && c.body.as_bytes()[body_offset - 1] != b'\n' {
            return Err(Error::Book("切分点须在行首".into()));
        }
        let rest = c.body[body_offset..].to_owned();
        // 新章标题取_rest 的第一行
        let first_line = rest.lines().next().unwrap_or("").trim().to_owned();
        let (heading, body) = if first_line.is_empty() {
            (None, rest.clone())
        } else {
            let nl = rest.find('\n').map(|p| p + 1).unwrap_or(rest.len());
            (Some(rest[..nl].to_owned()), rest[nl..].to_owned())
        };
        let cur = &mut self.chapters[i];
        cur.body = cur.body[..body_offset].to_owned();
        let new_title = if first_line.is_empty() {
            format!("{}（续）", cur.title)
        } else {
            first_line
        };
        let level = detect_level(&new_title);
        self.chapters.insert(
            i + 1,
            OwnedChapter {
                title: new_title,
                heading,
                body,
                level,
            },
        );
        Ok(())
    }

    /// 批量重编号：对 level==1 的章按顺序重写标题为 `prefix+n+suffix`，并同步标题行。
    pub fn renumber(&mut self, prefix: &str, suffix: &str) {
        let mut n = 1usize;
        for c in &mut self.chapters {
            if c.level == 1 {
                c.title = format!("{prefix}{n}{suffix}");
                if c.heading.is_some() {
                    c.heading = Some(format!("{}\n", c.title));
                }
                n += 1;
            }
        }
    }

    /// 校验告警：重复标题、空章、过长/过短。
    pub fn warnings(&self) -> Vec<String> {
        let mut w = Vec::new();
        let mut seen = std::collections::HashMap::new();
        for (i, c) in self.chapters.iter().enumerate() {
            *seen.entry(c.title.clone()).or_insert(0usize) += 1;
            if c.body.trim().is_empty() {
                w.push(format!("第 {} 章「{}」为空章", i + 1, c.title));
            }
            let n = c.body.chars().count();
            if n > 20000 {
                w.push(format!("第 {} 章「{}」过长（{n} 字）", i + 1, c.title));
            }
        }
        for (t, n) in seen {
            if n > 1 {
                w.push(format!("标题「{t}」重复 {n} 次"));
            }
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_as_book() {
        let text = "序言\n第1章 起\n甲\n第2章 承\n乙\n";
        let b = OwnedBook::from_text(text, "书", Some("作者"), None).unwrap();
        assert_eq!(b.to_text(), text);
        let book = b.as_book();
        assert_eq!(book.chapters.len(), 3);
        assert_eq!(book.chapters[1].title, "第1章 起");
    }

    #[test]
    fn merge_remove_move_rename_split() {
        let text = "第1章 起\n甲\n第2章 承\n乙\n第3章 转\n丙\n";
        let mut b = OwnedBook::from_text(text, "书", None, None).unwrap();
        assert_eq!(b.chapters.len(), 3);
        b.merge_with_next(0).unwrap();
        assert_eq!(b.chapters.len(), 2);
        assert!(b.chapters[0].body.contains("乙"));
        b.rename(0, "第一卷 合集").unwrap();
        assert_eq!(b.chapters[0].level, 0);
        b.move_chapter(1, 0).unwrap();
        assert_eq!(b.chapters[0].title, "第3章 转");
        b.remove(0).unwrap();
        assert_eq!(b.chapters.len(), 1);
        // split
        let mut b2 = OwnedBook::from_text("第1章\n甲\n乙\n丙\n", "书", None, None).unwrap();
        let off = b2.chapters[0].body.find("乙").unwrap();
        b2.split_at(0, off).unwrap();
        assert_eq!(b2.chapters.len(), 2);
        assert_eq!(b2.chapters[1].title, "乙");
        assert_eq!(b2.to_text(), "第1章\n甲\n乙\n丙\n");
    }

    #[test]
    fn length_split_preserves_text() {
        let text = "aaaa\nbbbb\ncccc\ndddd\n";
        let b = OwnedBook::split_by_length(text, "书", None, 6).unwrap();
        assert!(b.chapters.len() >= 2);
        assert_eq!(b.to_text(), text);
    }

    #[test]
    fn warnings_detect_empty_and_dup() {
        let mut b = OwnedBook::from_text("第1章\n\n第1章\nx\n", "书", None, None).unwrap();
        b.chapters[0].title = "同名".into();
        b.chapters[1].title = "同名".into();
        let w = b.warnings();
        assert!(w.iter().any(|s| s.contains("空章")));
        assert!(w.iter().any(|s| s.contains("重复")));
    }
}
