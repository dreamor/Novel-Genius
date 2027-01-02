//! 可编辑书籍模型（owned）。编辑/项目/批处理用它；导出时转成借用的 [`crate::chapter::Book`]。
//! `to_text` 按 `heading + body` 顺序拼接，可还原分章前的文本（删除/重排除外）。

use crate::{
    chapter::{self, Book, Chapter},
    Error, Result,
};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedChapter {
    /// 稳定章节 ID：改名/移动/撤销重做均不变，供折叠状态等跨修订引用。
    /// 旧存档缺省为 0，加载时由 [`OwnedBook::ensure_ids`] 补齐。
    #[serde(default)]
    pub id: u64,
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

static NEXT_CHAPTER_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// 分配进程内唯一的章节 ID（0 保留为「未分配」）。
pub fn fresh_chapter_id() -> u64 {
    NEXT_CHAPTER_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// 把 ID 分配器抬到 `max` 之上：加载外部存档后，新分配的 ID
/// 不会与存档中已有的最大 ID 冲突（P0-03）。
fn reserve_ids_above(max: u64) {
    NEXT_CHAPTER_ID.fetch_max(max.saturating_add(1), std::sync::atomic::Ordering::Relaxed);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedBook {
    pub title: String,
    pub author: Option<String>,
    pub chapters: Vec<OwnedChapter>,
}

/// 行首拆分时如何处理切点所在行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitMode {
    /// 将切点行完整保留在新章正文中，不新增物理标题。
    PreserveLine,
    /// 将非空切点行从正文移入新章物理标题。
    UseLineAsTitle,
}

/// NG-111：结构锁区间——图片引用整体（`![alt](path)` 全段）与白名单成对强调
/// 标签整体，与排版引擎（preset/format.rs 的结构锁）同一口径。分章/切分点
/// 不得落在锁区间内部，否则引用语法被拆到两章致图片失效。
fn structural_locks(text: &str) -> Vec<Range<usize>> {
    let mut locks = crate::epub::image_ref_ranges(text);
    locks.extend(crate::epub::paired_tag_ranges(text));
    locks.sort_by_key(|r| r.start);
    locks
}

/// 位置是否严格位于某个锁区间内部（在锁起止边界上不算）。
fn in_locked_range(locks: &[Range<usize>], pos: usize) -> bool {
    locks.iter().any(|r| pos > r.start && pos < r.end)
}

/// 按字数均分时的切分边界模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LengthSplitMode {
    /// 物理行边界（默认，与旧版一致）。
    #[default]
    Lines,
    /// 段落边界（空行分段）。
    Paragraphs,
    /// 句子边界（。！？…及其后随闭引号/闭括号）。
    Sentences,
    /// 严格字数上限：到达字数即切，可能切断句子。
    Strict,
}

/// 把文本切成不重叠、完整覆盖的单元（行/段落/句子），供均分累积。
/// `locks` 为结构锁区间（NG-111）：句界落在锁内部（如 alt 含「！」的图片
/// 引用、成对强调标签内的句读）时不切，继续累积到锁外句界。
fn split_units<'a>(text: &'a str, mode: LengthSplitMode, locks: &[Range<usize>]) -> Vec<&'a str> {
    match mode {
        LengthSplitMode::Lines => text.split_inclusive('\n').collect(),
        LengthSplitMode::Paragraphs => {
            // 段落 = 若干非空行 + 其后的空行（含末尾换行），逐字覆盖全文。
            let mut units = Vec::new();
            let mut start = 0;
            let mut pos = 0;
            let mut saw_blank = false;
            for line in text.split_inclusive('\n') {
                let blank = line.trim().is_empty();
                if saw_blank && !blank {
                    units.push(&text[start..pos]);
                    start = pos;
                }
                saw_blank = blank;
                pos += line.len();
            }
            if start < text.len() {
                units.push(&text[start..]);
            }
            units
        }
        LengthSplitMode::Sentences => {
            const END: &[char] = &['。', '！', '？', '…', '．'];
            const CLOSE: &[char] = &['”', '’', '」', '』', '"', '\'', '）', ')', '】', '》'];
            let mut units = Vec::new();
            let mut start = 0;
            let mut chars = text.char_indices().peekable();
            while let Some((i, c)) = chars.next() {
                if END.contains(&c) {
                    // 吸收连续终止标点与其后的闭引号/闭括号。
                    let mut end = i + c.len_utf8();
                    while let Some(&(j, n)) = chars.peek() {
                        if END.contains(&n) || CLOSE.contains(&n) {
                            end = j + n.len_utf8();
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    // NG-111：句界在结构锁内部不切（图片引用/成对标签），
                    // 保证分章不切断结构——整段引用随下一句界一起成章。
                    if !in_locked_range(locks, end) {
                        units.push(&text[start..end]);
                        start = end;
                    }
                }
            }
            if start < text.len() {
                units.push(&text[start..]);
            }
            units
        }
        LengthSplitMode::Strict => vec![text],
    }
}

/// 由标题文本推断层级。
pub fn detect_level(title: &str) -> u8 {
    crate::heading::parse(title).map_or(1, |h| h.level())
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
                    id: fresh_chapter_id(),
                    title: c.title.clone(),
                    heading: c.heading.map(|s| s.to_owned()),
                    body: c.body.to_owned(),
                    level: c.level,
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
                    level: c.level,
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
        Self::split_by_length_with_mode(text, title, author, max_chars, LengthSplitMode::Lines)
    }

    /// 按指定边界模式均分：行/段落/句子边界或严格字数上限。全部文本逐字保留。
    /// 严格模式可能切断句子（用户明确要求字数上限时）；其余模式只在边界切，
    /// 单个超长单元不再强切，保证不破坏段落/句子结构。
    pub fn split_by_length_with_mode(
        text: &str,
        title: &str,
        author: Option<&str>,
        max_chars: usize,
        mode: LengthSplitMode,
    ) -> Result<Self> {
        if max_chars == 0 {
            return Err(Error::Book("均分长度必须大于 0".into()));
        }
        fn segment(idx: usize, body: String) -> OwnedChapter {
            OwnedChapter {
                id: fresh_chapter_id(),
                title: format!("第{idx}段"),
                heading: None,
                body,
                level: 1,
            }
        }
        let mut chapters: Vec<OwnedChapter> = Vec::new();
        // NG-111：结构锁（图片引用/成对标签）——句界与严格字数切点避让，
        // 分章绝不切断结构（行/段落模式单元不跨行，天然不切）。
        let locks = structural_locks(text);
        if mode == LengthSplitMode::Strict {
            // 严格字数上限：按字符计数硬切（保证字符边界），不依赖任何边界。
            // NG-111：切点落在结构锁内部时推迟到锁结束边界——宁超字数
            // 不切断图片引用/成对标签。
            let mut start = 0;
            let mut n = 0usize;
            let mut it = text.char_indices().peekable();
            while let Some((i, c)) = it.next() {
                n += 1;
                if n >= max_chars {
                    let mut cut = i + c.len_utf8();
                    if let Some(end) = locks
                        .iter()
                        .find(|r| cut > r.start && cut < r.end)
                        .map(|r| r.end)
                    {
                        cut = end;
                        // 锁内剩余字符属于刚切出的段落，跳过不计入新段。
                        while let Some(&(j, _)) = it.peek() {
                            if j < cut {
                                it.next();
                            } else {
                                break;
                            }
                        }
                    }
                    chapters.push(segment(chapters.len() + 1, text[start..cut].to_owned()));
                    start = cut;
                    n = 0;
                }
            }
            if start < text.len() || chapters.is_empty() {
                chapters.push(segment(chapters.len() + 1, text[start..].to_owned()));
            }
        } else {
            let mut cur = String::new();
            let mut count = 0usize;
            for unit in split_units(text, mode, &locks) {
                let n = unit.chars().count();
                if count > 0 && count + n > max_chars {
                    chapters.push(segment(chapters.len() + 1, std::mem::take(&mut cur)));
                    count = 0;
                }
                cur.push_str(unit);
                count += n;
            }
            if !cur.is_empty() || chapters.is_empty() {
                chapters.push(segment(chapters.len() + 1, cur));
            }
        }
        Ok(Self::with_chapters(title, author, chapters))
    }

    fn with_chapters(title: &str, author: Option<&str>, chapters: Vec<OwnedChapter>) -> Self {
        Self {
            title: title.trim().to_owned(),
            author: author
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            chapters,
        }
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
        if from == to {
            return Ok(());
        }
        let c = self.chapters.remove(from);
        self.chapters.insert(to, c);
        // 原末章进入书中时，补齐新边界（包括只有标题、无正文的末章）。
        let last = self.chapters.len() - 1;
        let displaced = if from == last {
            to
        } else if to == last {
            last - 1
        } else {
            return Ok(());
        };
        let next = &self.chapters[displaced + 1];
        let next_crlf = next
            .heading
            .as_deref()
            .unwrap_or(&next.body)
            .contains("\r\n");
        let c = &mut self.chapters[displaced];
        let eol = if c.heading.as_deref().is_some_and(|h| h.ends_with("\r\n"))
            || c.body.contains("\r\n")
            || (c.body.is_empty() && next_crlf)
        {
            "\r\n"
        } else {
            "\n"
        };
        if c.body.is_empty() {
            if let Some(h) = &mut c.heading {
                if !h.ends_with('\n') {
                    h.push_str(eol);
                }
            }
        } else if !c.body.ends_with('\n') {
            c.body.push_str(eol);
        }
        Ok(())
    }

    /// 移动以第 `from` 章为根的整棵子树（含其下所有节/子节）到 `to` 位置。
    /// 子树 = 从 from 起、层级严格大于根层级的连续章节。`to` 与 move_chapter
    /// 同一约定（移除后数组中的插入下标，越界钳制到末尾）。移动后保证非末章
    /// 以换行结尾，避免 to_text 拼接时章节粘连。
    pub fn move_subtree(&mut self, from: usize, to: usize) -> Result<()> {
        let len = self.chapters.len();
        if from >= len || to >= len {
            return Err(Error::Book("章节索引越界".into()));
        }
        if from == to {
            return Ok(());
        }
        let level = self.chapters[from].level;
        let mut end = from + 1;
        while end < len && self.chapters[end].level > level {
            end += 1;
        }
        let subtree: Vec<OwnedChapter> = self.chapters.drain(from..end).collect();
        let insert_at = to.min(self.chapters.len());
        for (k, c) in subtree.into_iter().enumerate() {
            self.chapters.insert(insert_at + k, c);
        }
        // 非末章必须以换行结尾（原末章可能止于 EOF 无换行）。
        self.protect_boundaries();
        Ok(())
    }

    /// 拖放重排：`to_row` 是**移除前**列表中的落点行号（界面坐标）。内部换算为
    /// [`move_subtree`] 约定的移除后插入下标——落点在自身子树内则无操作；在子树
    /// 之前下标不变；在子树之后左移子树长度。避免把移除前行号直接当移除后下标
    /// 解释，导致无关章节错挂到移动章之下。
    pub fn move_subtree_to_row(&mut self, from: usize, to_row: usize) -> Result<()> {
        let len = self.chapters.len();
        if from >= len || to_row >= len {
            return Err(Error::Book("章节索引越界".into()));
        }
        let level = self.chapters[from].level;
        let mut end = from + 1;
        while end < len && self.chapters[end].level > level {
            end += 1;
        }
        // 目标若是节/子节（level>1），落到其所属根子树**之后**，避免把源子树插进
        // 目标子树中间致无关章节错挂（源子树受保护，目标子树也须受保护）。
        let effective = if self.chapters[to_row].level > 1 {
            let mut root = to_row;
            while root > 0 && self.chapters[root].level > 1 {
                root -= 1;
            }
            let root_level = self.chapters[root].level;
            let mut sub_end = root + 1;
            while sub_end < len && self.chapters[sub_end].level > root_level {
                sub_end += 1;
            }
            sub_end
        } else {
            to_row
        };
        let to = if effective <= from {
            effective
        } else if effective >= end {
            effective - (end - from)
        } else {
            return Ok(());
        };
        self.move_subtree(from, to)
    }

    /// 提交前结构校验：层级合法（0–2），节（2）之前必须存在章/卷（0/1），
    /// 且已分配的稳定 ID 不得重复（P0-03）。只读检查，不修改书籍。
    pub fn validate_structure(&self) -> Result<()> {
        let mut min_prev = 3u8;
        let mut ids = std::collections::HashSet::new();
        for (i, c) in self.chapters.iter().enumerate() {
            if c.id != 0 && !ids.insert(c.id) {
                return Err(Error::Book(format!(
                    "第 {} 项「{}」的稳定 ID {} 与其他章节重复，请重新加载修复",
                    i + 1,
                    c.title,
                    c.id
                )));
            }
            if c.level > 2 {
                return Err(Error::Book(format!(
                    "第 {} 项「{}」层级 {} 非法（须为 0/1/2）",
                    i + 1,
                    c.title,
                    c.level
                )));
            }
            if c.level == 2 && min_prev >= 2 {
                return Err(Error::Book(format!(
                    "第 {} 项「{}」为节，但其前没有章/卷，目录无法嵌套",
                    i + 1,
                    c.title
                )));
            }
            min_prev = min_prev.min(c.level);
        }
        Ok(())
    }

    /// 加载外部数据时修复稳定 ID：补齐未分配（0）的 ID，并把重复 ID
    /// 重新分配（保留每组首个），同时把分配器抬到已有最大 ID 之上，
    /// 保证后续拆分/插入不会再造出冲突 ID（P0-03）。返回修复的章节数。
    pub fn ensure_ids(&mut self) -> usize {
        let max = self.chapters.iter().map(|c| c.id).max().unwrap_or(0);
        reserve_ids_above(max);
        let mut seen = std::collections::HashSet::new();
        let mut fixed = 0;
        for c in &mut self.chapters {
            if c.id == 0 || !seen.insert(c.id) {
                c.id = fresh_chapter_id();
                seen.insert(c.id);
                fixed += 1;
            }
        }
        fixed
    }

    /// 非末章必须以换行结尾（正文为空时补在物理标题上），避免 `to_text`
    /// 拼接或导出时章节粘连（P1-02）。结构操作提交前统一调用。
    pub fn protect_boundaries(&mut self) {
        if self.chapters.len() < 2 {
            return;
        }
        let last = self.chapters.len() - 1;
        for i in 0..last {
            let next_crlf = self.chapters[i + 1]
                .heading
                .as_deref()
                .unwrap_or(&self.chapters[i + 1].body)
                .contains("\r\n");
            let c = &mut self.chapters[i];
            let eol = if c.heading.as_deref().is_some_and(|h| h.ends_with("\r\n"))
                || c.body.contains("\r\n")
                || (c.body.is_empty() && next_crlf)
            {
                "\r\n"
            } else {
                "\n"
            };
            if c.body.is_empty() {
                if let Some(h) = &mut c.heading {
                    if !h.ends_with('\n') {
                        h.push_str(eol);
                    }
                }
            } else if !c.body.ends_with('\n') {
                c.body.push_str(eol);
            }
        }
    }

    pub fn rename(&mut self, i: usize, title: &str) -> Result<()> {
        let c = self
            .chapters
            .get_mut(i)
            .ok_or_else(|| Error::Book("章节索引越界".into()))?;
        if title.trim().is_empty() || title.contains(['\r', '\n']) {
            return Err(Error::Book("章节标题须为非空单行".into()));
        }
        let title = title.trim();
        // 显式改名也可为原先没有物理标题的手工边界创建标题，绝不替换正文首行。
        let eol = match &c.heading {
            Some(raw) => crate::heading::ending(raw),
            None if c.body.contains("\r\n") => "\r\n",
            None => "\n",
        };
        c.heading = Some(format!("{title}{eol}"));
        c.title = title.to_owned();
        Ok(())
    }

    /// 在第 i 章 body 的字节偏移（须为行首）插入切分点，拆成两章。
    /// 默认把切点行完整留在新章正文，避免普通正文行被当成标题覆盖。
    pub fn split_at(&mut self, i: usize, body_offset: usize) -> Result<()> {
        self.split_at_with_mode(i, body_offset, SplitMode::PreserveLine)
    }

    /// 按指定模式在第 i 章 body 的字节偏移（须为行首）拆成两章。
    pub fn split_at_with_mode(
        &mut self,
        i: usize,
        body_offset: usize,
        mode: SplitMode,
    ) -> Result<()> {
        self.split_impl(i, body_offset, mode, true)
    }

    /// 在任意字符边界（光标位置）拆章：切点行保留在新章正文，不要求行首。
    pub fn split_at_cursor(&mut self, i: usize, body_offset: usize) -> Result<()> {
        self.split_impl(i, body_offset, SplitMode::PreserveLine, false)
    }

    fn split_impl(
        &mut self,
        i: usize,
        body_offset: usize,
        mode: SplitMode,
        require_line_start: bool,
    ) -> Result<()> {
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
        if require_line_start && body_offset > 0 && c.body.as_bytes()[body_offset - 1] != b'\n' {
            return Err(Error::Book("切分点须在行首".into()));
        }
        // NG-111：切分点落在图片引用/成对强调标签内部会拆散结构致图片失效——
        // 拒绝并提示，请移到结构之外再切。
        if in_locked_range(&structural_locks(&c.body), body_offset) {
            return Err(Error::Book(
                "切分点位于图片引用或强调标签内部，请移到结构之外".into(),
            ));
        }
        let rest = c.body[body_offset..].to_owned();
        let first_line = rest.lines().next().unwrap_or("").trim().to_owned();
        let use_line_as_title = mode == SplitMode::UseLineAsTitle && !first_line.is_empty();
        let (heading, body) = if use_line_as_title {
            let nl = rest.find('\n').map(|p| p + 1).unwrap_or(rest.len());
            (Some(rest[..nl].to_owned()), rest[nl..].to_owned())
        } else {
            (None, rest)
        };
        let cur = &mut self.chapters[i];
        cur.body = cur.body[..body_offset].to_owned();
        let new_title = if use_line_as_title {
            first_line
        } else {
            format!("{}（续）", cur.title)
        };
        let level = if use_line_as_title {
            detect_level(&new_title)
        } else {
            cur.level
        };
        self.chapters.insert(
            i + 1,
            OwnedChapter {
                id: fresh_chapter_id(),
                title: new_title,
                heading,
                body,
                level,
            },
        );
        Ok(())
    }

    /// 兼容原入口：从 1 开始连续编号，保留副标题和章/回类型。非法多行参数不修改原书。
    pub fn renumber(&mut self, prefix: &str, suffix: &str) {
        let _ = crate::heading::renumber_with(self, 1, false, prefix, suffix);
    }

    /// 显式设置章节层级（0=卷/部/篇，1=章/回，2=节），用于树编辑重父级。
    /// 只改 `level`（影响目录嵌套），不动标题/正文一个字；越界或非法层级报错。
    pub fn set_level(&mut self, i: usize, level: u8) -> Result<()> {
        if level > 2 {
            return Err(Error::Book("层级须为 0（卷）/1（章）/2（节）".into()));
        }
        let c = self
            .chapters
            .get_mut(i)
            .ok_or_else(|| Error::Book("章节索引越界".into()))?;
        c.level = level;
        Ok(())
    }

    /// 在第 i 个位置（0..=len）插入一个空卷节点（level 0），用于树编辑插入卷。
    /// 标题须为非空单行；只新增标题行，不改动既有章节正文。
    pub fn insert_volume(&mut self, i: usize, title: &str) -> Result<()> {
        if i > self.chapters.len() {
            return Err(Error::Book("插入位置越界".into()));
        }
        if title.trim().is_empty() || title.contains(['\r', '\n']) {
            return Err(Error::Book("卷标题须为非空单行".into()));
        }
        let title = title.trim();
        let eol = self
            .chapters
            .get(i)
            .and_then(|c| c.heading.as_deref())
            .map(crate::heading::ending)
            .filter(|s| !s.is_empty())
            .unwrap_or("\n");
        self.chapters.insert(
            i,
            OwnedChapter {
                id: fresh_chapter_id(),
                title: title.to_owned(),
                heading: Some(format!("{title}{eol}")),
                body: String::new(),
                level: 0,
            },
        );
        Ok(())
    }

    /// 旧入口保留字符串返回值；需要位置及类别时使用 `heading::analyze`。
    pub fn warnings(&self) -> Vec<String> {
        crate::heading::analyze(self)
            .into_iter()
            .map(|issue| issue.message)
            .collect()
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
        b.set_level(0, 0).unwrap();
        b.rename(0, "第1章 新名").unwrap();
        assert_eq!(b.chapters[0].level, 0);
        b.set_level(0, 1).unwrap();
        b.rename(0, "第一卷 合集").unwrap();
        assert_eq!(b.chapters[0].level, 1);
        b.move_chapter(1, 0).unwrap();
        assert_eq!(b.chapters[0].title, "第3章 转");
        b.remove(0).unwrap();
        assert_eq!(b.chapters.len(), 1);
        // split
        let mut b2 = OwnedBook::from_text("第1章\n甲\n乙\n丙\n", "书", None, None).unwrap();
        let off = b2.chapters[0].body.find("乙").unwrap();
        b2.split_at(0, off).unwrap();
        assert_eq!(b2.chapters.len(), 2);
        assert_eq!(b2.chapters[1].title, "第1章（续）");
        assert_eq!(b2.chapters[1].heading, None);
        assert_eq!(b2.chapters[1].body, "乙\n丙\n");
        assert_eq!(b2.to_text(), "第1章\n甲\n乙\n丙\n");
        b2.rename(1, "第2章 新名").unwrap();
        assert!(b2.chapters[1].body.starts_with("乙\n"));
        assert_eq!(b2.to_text(), "第1章\n甲\n第2章 新名\n乙\n丙\n");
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

    #[test]
    fn length_split_modes_preserve_text_and_respect_boundaries() {
        use LengthSplitMode::*;
        let text = "甲乙丙。\n丁戊己。\n\n庚辛壬。\n癸子丑。\n";
        for mode in [Lines, Paragraphs, Sentences, Strict] {
            let b = OwnedBook::split_by_length_with_mode(text, "书", None, 8, mode).unwrap();
            assert_eq!(b.to_text(), text, "{mode:?} 丢字");
            assert!(b.chapters.len() >= 2, "{mode:?} 未切分");
        }
        // 段落模式：单个超长段落保持完整，不在段内强切。
        let para = "第一句。第二句。第三句。\n\n短段。\n";
        let b = OwnedBook::split_by_length_with_mode(para, "书", None, 5, Paragraphs).unwrap();
        assert_eq!(b.chapters[0].body, "第一句。第二句。第三句。\n\n");
        // 严格模式按字符数硬切。
        let b = OwnedBook::split_by_length_with_mode("甲乙丙丁戊己庚辛", "书", None, 3, Strict)
            .unwrap();
        assert_eq!(b.chapters[0].body, "甲乙丙");
        assert_eq!(b.chapters.len(), 3);
        // 单条超长物理行：行边界模式切不开，严格模式可以。
        let long = "字".repeat(100);
        let b = OwnedBook::split_by_length_with_mode(&long, "书", None, 30, Strict).unwrap();
        assert_eq!(b.chapters.len(), 4);
        let b = OwnedBook::split_by_length_with_mode(&long, "书", None, 30, Lines).unwrap();
        assert_eq!(b.chapters.len(), 1);
    }

    /// NG-111：分章不得切断图片引用与成对强调标签——句界与严格字数切点
    /// 避让结构锁（模式 × 字数矩阵），全部文本仍逐字保留。
    #[test]
    fn split_by_length_never_cuts_image_ref() {
        use LengthSplitMode::*;
        let text = "甲。![乙！](b.png)丙。\n丁。<em>戊。</em>己。庚。\n";
        for mode in [Lines, Paragraphs, Sentences, Strict] {
            for max_chars in [2usize, 3, 5, 7, 11] {
                let b = OwnedBook::split_by_length_with_mode(text, "书", None, max_chars, mode)
                    .unwrap();
                assert_eq!(
                    b.to_text(),
                    text,
                    "{mode:?}/{max_chars}：全部文本须逐字保留"
                );
                for probe in ["![乙！](b.png)", "<em>戊。</em>"] {
                    let whole = b.chapters.iter().filter(|c| c.body.contains(probe)).count();
                    assert_eq!(
                        whole, 1,
                        "{mode:?}/{max_chars}：结构不得被切到两章：{probe}"
                    );
                }
            }
        }
    }

    /// NG-111：alt 含全角感叹号的图片引用不会被句界分章切断。
    #[test]
    fn split_sentences_alt_punctuation_keeps_ref_intact() {
        let text = "第一句。![好看！](图.png)第二句。第三句。";
        let b =
            OwnedBook::split_by_length_with_mode(text, "书", None, 4, LengthSplitMode::Sentences)
                .unwrap();
        for c in &b.chapters {
            assert!(
                !c.body.contains("](图") || c.body.contains("![好看！](图.png)"),
                "不得只留引用残片：{}",
                c.body
            );
        }
        let whole = b
            .chapters
            .iter()
            .filter(|c| c.body.contains("![好看！](图.png)"))
            .count();
        assert_eq!(whole, 1, "引用必须完整落在同一章");
    }

    /// NG-111：光标切分点落在图片引用/成对标签内部时拒绝，结构边界上可切。
    #[test]
    fn split_at_cursor_inside_structure_rejected() {
        let mut b = OwnedBook::from_text("第1章\n![图](p.png)乙\n", "书", None, None).unwrap();
        let mid = "![图](p".len();
        assert!(b.split_at_cursor(0, mid).is_err(), "锁内部切分须拒绝");
        let end = "![图](p.png)".len();
        b.split_at_cursor(0, end).unwrap();
        assert_eq!(b.chapters[0].body, "![图](p.png)");
        assert_eq!(b.chapters[1].body, "乙\n");
    }

    #[test]
    fn split_at_cursor_allows_mid_line_and_preserves_text() {
        let mut b = OwnedBook::from_text("第1章\n甲乙丙丁\n", "书", None, None).unwrap();
        let off = "甲乙".len();
        b.split_at_cursor(0, off).unwrap();
        assert_eq!(b.chapters[0].body, "甲乙");
        assert_eq!(b.chapters[1].body, "丙丁\n");
        assert_eq!(b.chapters[1].heading, None);
        assert_eq!(b.to_text(), "第1章\n甲乙丙丁\n");
        b.rename(1, "第2章 新").unwrap();
        assert_eq!(b.chapters[1].body, "丙丁\n");
        // 行首拆分入口仍拒绝行中切点。
        let mut b2 = OwnedBook::from_text("第1章\n甲乙丙丁\n", "书", None, None).unwrap();
        assert!(b2.split_at(0, "甲乙".len()).is_err());
    }

    #[test]
    fn move_subtree_keeps_children_and_ids_stable() {
        let text = "第一卷\n第1章\n甲\n第1节\n乙\n第2节\n丙\n第2章\n丁\n第二卷\n戊\n";
        let mut b = OwnedBook::from_text(text, "书", None, None).unwrap();
        // 结构：卷0 章1 节2 节3 章4 卷5 章6（默认分章按标题层级）
        let ids: Vec<u64> = b.chapters.iter().map(|c| c.id).collect();
        assert!(ids.iter().all(|&id| id != 0));
        assert!(ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len());
        // 找到「第1章」下标，把整棵子树（章+两节）移到「第二卷」之后。
        let from = b.chapters.iter().position(|c| c.title == "第1章").unwrap();
        let to = b.chapters.len() - 1;
        b.move_subtree(from, to).unwrap();
        let titles: Vec<&str> = b.chapters.iter().map(|c| c.title.as_str()).collect();
        // 子树整体移动：第1章/第1节/第2节 保持相邻且顺序不变。
        let p1 = titles.iter().position(|t| *t == "第1章").unwrap();
        assert_eq!(titles[p1 + 1], "第1节");
        assert_eq!(titles[p1 + 2], "第2节");
        // ID 随章节移动，不因下标变化而改变。
        let moved = b.chapters.iter().find(|c| c.title == "第1章").unwrap();
        assert_eq!(moved.id, ids[from]);
        // 结构校验通过；孤儿节被拒绝。
        b.validate_structure().unwrap();
        let mut orphan = OwnedBook::from_text("第1节\n甲\n", "书", None, None).unwrap();
        orphan.chapters[0].level = 2;
        assert!(orphan.validate_structure().is_err());
    }

    /// 拖放落点是移除前行号：拖到自身子树内无操作；拖到他章之前正确换算，
    /// 无关章节不因此错挂（审查 repro：A章/A节/B章/B节）。
    #[test]
    fn move_subtree_to_row_converts_pre_removal_target() {
        let mut b = OwnedBook::from_text(
            "第1章\n甲\n第1节\n乙\n第2章\n丙\n第2节\n丁\n",
            "书",
            None,
            None,
        )
        .unwrap();
        let titles: Vec<&str> = b.chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["第1章", "第1节", "第2章", "第2节"]);
        // 把第1章拖到自己的第1节（落点行1，在自身子树内）→ 无操作，结构不变。
        b.move_subtree_to_row(0, 1).unwrap();
        let titles: Vec<&str> = b.chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            ["第1章", "第1节", "第2章", "第2节"],
            "拖到自身子节须无操作"
        );
        b.validate_structure().unwrap();
        // 把第2章拖到第1章之前（落点行0）→ 第2章整棵子树移到最前，第2节仍属第2章。
        b.move_subtree_to_row(2, 0).unwrap();
        let titles: Vec<&str> = b.chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["第2章", "第2节", "第1章", "第1节"]);
        b.validate_structure().unwrap();
    }

    /// R11：拖章到另一章的节上，目标子树不被拆散——无关章节不因此错挂。
    #[test]
    fn move_subtree_to_row_preserves_target_subtree() {
        let mut b = OwnedBook::from_text(
            "第1章\n甲\n第1节\n乙\n第2章\n丙\n第2节\n丁\n",
            "书",
            None,
            None,
        )
        .unwrap();
        // 第1章(0) 第1节(1) 第2章(2) 第2节(3)。把第1章拖到第2节（行3）上：
        // 须落到第2章整棵子树之后，第2节仍属第2章，而非插进第2章/第2节中间。
        b.move_subtree_to_row(0, 3).unwrap();
        let titles: Vec<&str> = b.chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            ["第2章", "第2节", "第1章", "第1节"],
            "目标子树须保持完整：{titles:?}"
        );
        b.validate_structure().unwrap();
        // 第2节层级仍紧跟第2章（同属一棵子树）。
        let pos2 = titles.iter().position(|t| *t == "第2章").unwrap();
        assert_eq!(b.chapters[pos2 + 1].title, "第2节");
        assert!(b.chapters[pos2 + 1].level > b.chapters[pos2].level);
    }

    #[test]
    fn ensure_ids_fills_legacy_zero_ids() {
        let mut b = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
        b.chapters[0].id = 0;
        b.ensure_ids();
        assert_ne!(b.chapters[0].id, 0);
        let existing = b.chapters[0].id;
        b.ensure_ids();
        assert_eq!(b.chapters[0].id, existing);
    }

    /// P0-03 回归：存档带既有 ID 重新加载后，拆分/插入不得再分配冲突 ID。
    #[test]
    fn ensure_ids_repairs_duplicates_and_reserves_counter() {
        let mut b =
            OwnedBook::from_text("第1章\n甲\n第2章\n乙\n第3章\n丙\n", "书", None, None).unwrap();
        // 模拟旧版存档：进程重启后计数器归 1，与存档 ID 冲突。
        b.chapters[0].id = 1;
        b.chapters[1].id = 1;
        b.chapters[2].id = 2;
        let fixed = b.ensure_ids();
        assert_eq!(fixed, 1); // 重复的第二个 1 被重新分配
        assert_eq!(b.chapters[0].id, 1);
        let ids: std::collections::HashSet<u64> = b.chapters.iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), 3);
        b.split_at_cursor(0, "甲".len()).unwrap();
        let ids: Vec<u64> = b.chapters.iter().map(|c| c.id).collect();
        let set: std::collections::HashSet<u64> = ids.iter().copied().collect();
        assert_eq!(ids.len(), set.len(), "拆分后 ID 仍须唯一：{ids:?}");
        b.validate_structure().unwrap();
    }

    /// P1-02 回归：行内光标拆分后统一补边界，再改名不会粘连到上一章正文。
    #[test]
    fn protect_boundaries_prevents_title_adhesion_after_cursor_split() {
        let mut b = OwnedBook::from_text("第1章\n甲乙丙丁\n", "书", None, None).unwrap();
        b.split_at_cursor(0, "甲乙".len()).unwrap();
        assert_eq!(b.chapters[0].body, "甲乙"); // 模型层保持原文往返
        b.protect_boundaries();
        b.rename(1, "第2章 新名").unwrap();
        assert_eq!(b.chapters[0].body, "甲乙\n");
        assert!(b.to_text().contains("甲乙\n第2章 新名\n"));
        assert!(!b.to_text().contains("甲乙第2章"));
    }

    #[test]
    fn validate_structure_rejects_duplicate_ids() {
        let mut b = OwnedBook::from_text("第1章\n甲\n第2章\n乙\n", "书", None, None).unwrap();
        b.chapters[1].id = b.chapters[0].id;
        assert!(b.validate_structure().is_err());
    }

    #[test]
    fn split_at_defaults_to_preserving_the_cut_line_beyond_rename() {
        let original = "第1章\n甲\r\n普通切点\r\n末行";
        let mut b = OwnedBook::from_text(original, "书", None, None).unwrap();
        b.chapters[0].level = 2;
        let offset = "甲\r\n".len();

        b.split_at(0, offset).unwrap();

        assert_eq!(b.chapters.len(), 2);
        assert_eq!(b.chapters[1].title, "第1章（续）");
        assert_eq!(b.chapters[1].heading, None);
        assert_eq!(b.chapters[1].body, "普通切点\r\n末行");
        assert_eq!(b.chapters[1].level, 2);
        assert_eq!(b.to_text(), original);
        b.rename(1, "第2章 新名").unwrap();
        assert_eq!(b.chapters[1].level, 2);
        assert_eq!(b.chapters[1].heading.as_deref(), Some("第2章 新名\r\n"));
        assert_eq!(b.chapters[1].body, "普通切点\r\n末行");
    }

    #[test]
    fn split_at_explicitly_uses_the_cut_line_as_a_title() {
        let original = "第1章\n甲\n第2章 新界\n乙\n";
        let mut b = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
        b.chapters[0].body = "甲\n第2章 新界\n乙\n".into();
        let offset = b.chapters[0].body.find("第2章").unwrap();

        b.split_at_with_mode(0, offset, SplitMode::UseLineAsTitle)
            .unwrap();

        assert_eq!(b.chapters.len(), 2);
        assert_eq!(b.chapters[1].title, "第2章 新界");
        assert_eq!(b.chapters[1].heading.as_deref(), Some("第2章 新界\n"));
        assert_eq!(b.chapters[1].body, "乙\n");
        assert_eq!(b.to_text(), original);
        b.rename(1, "重写标题").unwrap();
        assert_eq!(b.to_text(), "第1章\n甲\n重写标题\n乙\n");
    }
}
