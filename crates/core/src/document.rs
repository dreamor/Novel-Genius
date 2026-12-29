//! 已确认的章节是唯一文档状态。全文字节坐标只在应用某一阶段时有效，绝不据此重新分章。

use crate::{
    diff::Edit,
    model::{OwnedBook, OwnedChapter},
    Error, Result,
};
use std::{borrow::Cow, collections::VecDeque, mem};

const MAX_STEPS: usize = 100;
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// 每个补丁只持有另一侧的数据；与当前书交换后就能反向应用。
/// 同一事务内各补丁互不相交，变长的章节区间只会有一个。
#[derive(Debug)]
enum Patch {
    BookInfo(String, Option<String>),
    ChapterInfo(usize, String, Option<String>, u8, u64),
    Body(usize, Edit),
    Chapters {
        start: usize,
        len: usize,
        other: Vec<OwnedChapter>,
    },
}

impl Patch {
    fn swap(&mut self, book: &mut OwnedBook) {
        match self {
            Self::BookInfo(title, author) => {
                mem::swap(title, &mut book.title);
                mem::swap(author, &mut book.author);
            }
            Self::ChapterInfo(index, title, heading, level, id) => {
                let c = &mut book.chapters[*index];
                mem::swap(title, &mut c.title);
                mem::swap(heading, &mut c.heading);
                mem::swap(level, &mut c.level);
                mem::swap(id, &mut c.id);
            }
            Self::Body(index, edit) => {
                let body = &mut book.chapters[*index].body;
                let range = edit.start..edit.end;
                let old = body[range.clone()].to_owned();
                body.replace_range(range, &edit.new);
                edit.end = edit.start + edit.new.len();
                edit.new = old;
            }
            Self::Chapters { start, len, other } => {
                let range = *start..*start + *len;
                *len = other.len();
                *other = book.chapters.splice(range, mem::take(other)).collect();
            }
        }
    }

    fn bytes(&self) -> usize {
        mem::size_of::<Self>()
            + match self {
                Self::BookInfo(t, a) | Self::ChapterInfo(_, t, a, _, _) => {
                    t.capacity() + a.as_ref().map_or(0, String::capacity)
                }
                Self::Body(_, edit) => edit.new.capacity(),
                Self::Chapters { other, .. } => other
                    .iter()
                    .map(|c| {
                        mem::size_of::<OwnedChapter>()
                            + c.title.capacity()
                            + c.heading.as_ref().map_or(0, String::capacity)
                            + c.body.capacity()
                    })
                    .sum(),
            }
    }
}

/// 去掉公共前后缀；即使全书仅一章，单字输入也只保留改动片段。
fn body_patch(index: usize, before: &str, after: &str) -> Patch {
    let mut start = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(start) {
        start -= 1;
    }
    let mut tail = before[start..]
        .bytes()
        .rev()
        .zip(after[start..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - tail) {
        tail -= 1;
    }
    Patch::Body(
        index,
        Edit::new(
            start,
            before.len() - tail,
            &after[start..after.len() - tail],
        ),
    )
}

#[derive(Debug)]
struct Transaction {
    patches: Vec<Patch>,
    bytes: usize,
}

impl Transaction {
    fn swap(&mut self, book: &mut OwnedBook) {
        for patch in &mut self.patches {
            patch.swap(book);
        }
    }
}

#[derive(Debug)]
pub struct Document {
    /// 写时复制：快照（`snapshot`）为 O(1) Arc 克隆；仅在确有快照存活时
    /// 下一次修改才复制全书，避免 UI 主线程为后台任务承担大书克隆。
    book: std::sync::Arc<OwnedBook>,
    revision: u64,
    history: VecDeque<Transaction>,
    cursor: usize,
}

impl Document {
    /// 空文档也提供一个可编辑的正文槽位。
    pub fn new(mut book: OwnedBook) -> Self {
        if book.chapters.is_empty() {
            book.chapters.push(OwnedChapter {
                id: crate::model::fresh_chapter_id(),
                title: "正文".into(),
                heading: None,
                body: String::new(),
                level: 1,
            });
        }
        Self {
            book: std::sync::Arc::new(book),
            revision: 0,
            history: VecDeque::new(),
            cursor: 0,
        }
    }

    pub fn book(&self) -> &OwnedBook {
        &self.book
    }

    /// O(1) 共享快照：后台整理/预览/自动保存持有它，不阻塞 UI 线程。
    pub fn snapshot(&self) -> std::sync::Arc<OwnedBook> {
        self.book.clone()
    }

    /// 取出独占书稿（§7.4）：无其他快照持有者时零拷贝，避免恢复快照二次克隆。
    pub fn into_book(self) -> OwnedBook {
        std::sync::Arc::try_unwrap(self.book).unwrap_or_else(|arc| (*arc).clone())
    }

    /// 写时复制的可变访问：有快照存活时此处才复制全书。
    fn book_mut(&mut self) -> &mut OwnedBook {
        std::sync::Arc::make_mut(&mut self.book)
    }

    /// 撤销/重做也会推进版本，不能复用旧预览坐标。
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// 提交显式结构操作或已映射的全文编辑，不重新推断标题或分章。
    /// 统一兜底：非末章补齐边界换行（P1-02），重复稳定 ID 拒绝提交（P0-03）。
    pub fn commit(&mut self, expected: u64, mut next: OwnedBook) -> Result<bool> {
        if expected != self.revision {
            return Err(Error::Edit("文档已变化，请重新预览".into()));
        }
        if next.chapters.is_empty() {
            return Err(Error::Book("至少保留一个章节".into()));
        }
        let mut ids = std::collections::HashSet::new();
        if next.chapters.iter().any(|c| c.id != 0 && !ids.insert(c.id)) {
            return Err(Error::Book("章节稳定 ID 重复，请重新加载项目修复".into()));
        }
        next.protect_boundaries();
        let mut patches = Vec::new();
        if self.book.title != next.title || self.book.author != next.author {
            patches.push(Patch::BookInfo(next.title, next.author));
        }
        let old = &self.book.chapters;
        let mut new = next.chapters;
        if old.len() == new.len() {
            for (i, (a, b)) in old.iter().zip(new).enumerate() {
                if a.title != b.title
                    || a.heading != b.heading
                    || a.level != b.level
                    || a.id != b.id
                {
                    patches.push(Patch::ChapterInfo(i, b.title, b.heading, b.level, b.id));
                }
                if a.body != b.body {
                    patches.push(body_patch(i, &a.body, &b.body));
                }
            }
        } else {
            let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            let tail = old[start..]
                .iter()
                .rev()
                .zip(new[start..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            patches.push(Patch::Chapters {
                start,
                len: old.len() - start - tail,
                other: new.drain(start..new.len() - tail).collect(),
            });
        }
        Ok(self.record(patches))
    }

    /// 元数据输入只交换书名和作者，不复制、扫描正文；与正文操作共用同一份历史。
    pub fn replace_metadata(&mut self, title: &str, author: Option<&str>) -> bool {
        if self.book.title == title && self.book.author.as_deref() == author {
            return false;
        }
        self.record(vec![Patch::BookInfo(
            title.into(),
            author.map(str::to_owned),
        )])
    }

    /// 仅访问当前章。非末章的非空正文必须与后章隔行；空正文不额外造空行。
    pub fn replace_body(&mut self, index: usize, value: &str) -> Result<bool> {
        let chapter = self
            .book
            .chapters
            .get(index)
            .ok_or_else(|| Error::Book("章节索引越界".into()))?;
        let mut before = chapter.body.as_str();
        let mut body = Cow::Borrowed(value);
        if index + 1 < self.book.chapters.len() && !value.is_empty() && !value.ends_with('\n') {
            // 编辑器可能不带结构性换行。复用原有行尾，避免为补一个 LF 复制整章。
            if let Some(prefix) = before
                .strip_suffix("\r\n")
                .or_else(|| before.strip_suffix('\n'))
            {
                before = prefix;
            } else {
                let crlf = chapter
                    .heading
                    .as_deref()
                    .is_some_and(|h| h.ends_with("\r\n"));
                body.to_mut().push_str(if crlf { "\r\n" } else { "\n" });
            }
        }
        let mut patches = Vec::new();
        // 文件可能止于没有 LF 的标题；第一次写正文时先补标题分隔符。
        if let Some(h) = &chapter.heading {
            if !h.ends_with('\n') && (!body.is_empty() || index + 1 < self.book.chapters.len()) {
                patches.push(Patch::ChapterInfo(
                    index,
                    chapter.title.clone(),
                    Some(format!("{h}\n")),
                    chapter.level,
                    chapter.id,
                ));
            }
        }
        if before != body {
            patches.push(body_patch(index, before, &body));
        }
        Ok(self.record(patches))
    }

    fn record(&mut self, patches: Vec<Patch>) -> bool {
        if patches.is_empty() {
            return false;
        }
        self.history.truncate(self.cursor);
        // 两侧都计入预算，避免撤销后大段新增文本无上限地进入重做栈。
        let bytes = patches.iter().map(Patch::bytes).sum();
        let mut tx = Transaction { patches, bytes };
        tx.swap(self.book_mut());
        tx.bytes += tx.patches.iter().map(Patch::bytes).sum::<usize>();
        self.history.push_back(tx);
        let mut total: usize = self.history.iter().map(|tx| tx.bytes).sum();
        // 单次大批处理即便超预算，仍允许完整撤销最近一次操作。
        while self.history.len() > 1 && (self.history.len() > MAX_STEPS || total > MAX_BYTES) {
            total -= self.history.pop_front().unwrap().bytes;
        }
        self.cursor = self.history.len();
        self.revision += 1;
        true
    }

    pub fn can_undo(&self) -> bool {
        self.cursor != 0
    }
    pub fn can_redo(&self) -> bool {
        self.cursor < self.history.len()
    }

    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        self.cursor -= 1;
        let Self {
            history,
            book,
            cursor,
            ..
        } = self;
        history[*cursor].swap(std::sync::Arc::make_mut(book));
        self.revision += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.can_redo() {
            return false;
        }
        let Self {
            history,
            book,
            cursor,
            ..
        } = self;
        history[*cursor].swap(std::sync::Arc::make_mut(book));
        *cursor += 1;
        self.revision += 1;
        true
    }
}

/// 单次顺序扫描一个阶段。offset 按阶段输入的字节数推进，不受替换长度影响。
struct Stage<'a> {
    edits: &'a [Edit],
    offset: usize,
}

impl Stage<'_> {
    /// 相邻字段分界处插入归右侧，跳过零长度字段；EOF 归末章。
    fn field(&mut self, text: &str, eof: bool) -> Result<Option<String>> {
        let base = self.offset;
        self.offset += text.len();
        let mut out = None;
        let mut cursor = 0;
        while let Some(e) = self.edits.first() {
            if e.start > self.offset || (e.start == self.offset && !eof) {
                break;
            }
            if e.start < base + cursor || e.end < e.start {
                return Err(Error::Edit("编辑区间乱序、重叠或反向".into()));
            }
            if e.end > self.offset {
                return Err(Error::Edit(
                    "编辑跨越标题、正文或章节边界，或超出全文".into(),
                ));
            }
            let (start, end) = (e.start - base, e.end - base);
            if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                return Err(Error::Edit("编辑区间不在字符边界".into()));
            }
            let s = out.get_or_insert_with(|| String::with_capacity(text.len()));
            s.push_str(&text[cursor..start]);
            s.push_str(&e.new);
            cursor = end;
            self.edits = &self.edits[1..];
        }
        if let Some(s) = &mut out {
            s.push_str(&text[cursor..]);
            if text.ends_with('\n') && !s.ends_with('\n') {
                return Err(Error::Edit("编辑会删除标题或正文末尾换行".into()));
            }
        }
        Ok(out)
    }
}

/// 每阶段以此前输出的 `OwnedBook::to_text()` 为坐标系。只复制一次输入书，
/// 不拼接或重切全文；任一阶段出错，丢弃临时结果。结构性修改请走显式章节操作。
pub fn apply_stages(book: &OwnedBook, stages: &[Vec<Edit>]) -> Result<OwnedBook> {
    if book.chapters.is_empty() {
        return Err(Error::Book("至少保留一个章节".into()));
    }
    let mut next = book.clone();
    let last = next.chapters.len() - 1;
    for edits in stages.iter().filter(|v| !v.is_empty()) {
        let mut stage = Stage { edits, offset: 0 };
        for (index, chapter) in next.chapters.iter_mut().enumerate() {
            if let Some(h) = &mut chapter.heading {
                let at_eof = index == last && chapter.body.is_empty() && !h.ends_with('\n');
                if let Some(new) = stage.field(h, at_eof)? {
                    if new.trim().is_empty()
                        || new
                            .strip_suffix("\r\n")
                            .or_else(|| new.strip_suffix('\n'))
                            .unwrap_or(&new)
                            .contains(['\n', '\r'])
                    {
                        return Err(Error::Edit(format!(
                            "第 {} 章标题不能清空或拆行",
                            index + 1
                        )));
                    }
                    // 只同步与原始行一致的展示名；手工名称及目录级别不可由全文反推。
                    if chapter.title == h.trim() {
                        chapter.title = new.trim().to_owned();
                    }
                    *h = new;
                }
            }
            if let Some(new) = stage.field(&chapter.body, index == last)? {
                chapter.body = new;
            }
        }
        if !stage.edits.is_empty() {
            return Err(Error::Edit("编辑区间超出全文".into()));
        }
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::apply_edits;

    fn book(text: &str) -> OwnedBook {
        OwnedBook::from_text(text, "原书", Some("作者"), None).unwrap()
    }

    #[test]
    fn metadata_uses_one_patch_and_invalidates_preview_without_touching_body() {
        let original = book("正文");
        let mut doc = Document::new(original.clone());
        let body = doc.book().chapters[0].body.as_ptr();
        let old = doc.revision();
        assert!(doc.replace_metadata("新书名", None));
        assert!(!doc.replace_metadata("新书名", None));
        assert_eq!(doc.revision(), old + 1);
        assert!(matches!(
            doc.history[0].patches.as_slice(),
            [Patch::BookInfo(..)]
        ));
        assert!(doc.commit(old, original.clone()).is_err());
        assert!(doc.undo());
        assert_eq!(doc.book(), &original);
        assert!(doc.redo());
        assert_eq!(doc.book().title, "新书名");
        assert!(doc.book().author.is_none());
        assert_eq!(doc.book().chapters[0].body.as_ptr(), body);
    }

    #[test]
    fn repeated_editor_notifications_never_resplit_or_overwrite_next_chapter() {
        let original = book("第1章\n甲\n第2章\n乙");
        let mut doc = Document::new(original.clone());
        let next_body = doc.book().chapters[1].body.as_ptr();
        assert!(doc.replace_body(0, "新正文").unwrap());
        assert!(!doc.replace_body(0, "新正文").unwrap());
        assert_eq!(doc.revision(), 1);
        assert_eq!(doc.book().to_text(), "第1章\n新正文\n第2章\n乙");
        assert!(doc.replace_body(0, "新正文\n第3章\n续").unwrap());
        assert_eq!(doc.book().chapters.len(), 2);
        assert_eq!(doc.book().chapters[1], original.chapters[1]);
        assert_eq!(doc.book().chapters[1].body.as_ptr(), next_body);
        assert!(doc.replace_body(0, "").unwrap());
        assert_eq!(doc.book().to_text(), "第1章\n第2章\n乙");
        assert!(doc.replace_body(1, "末行").unwrap());
        assert_eq!(doc.book().chapters[1].body, "末行");
        for _ in 0..4 {
            assert!(doc.undo());
        }
        assert_eq!(doc.book(), &original);
        assert!(!doc.undo());
    }

    #[test]
    fn write_after_unterminated_final_heading_is_one_transaction() {
        let original = book("第1章\n第2章");
        let mut doc = Document::new(original.clone());
        assert!(!doc.replace_body(1, "").unwrap());
        doc.replace_body(1, "正文").unwrap();
        assert_eq!(doc.book().to_text(), "第1章\n第2章\n正文");
        assert!(doc.undo());
        assert_eq!(doc.book(), &original);
        assert!(doc.redo());
        assert_eq!(doc.book().chapters[1].heading.as_deref(), Some("第2章\n"));
    }

    #[test]
    fn preview_and_typing_share_revisions_and_reject_stale_commits() {
        let mut doc = Document::new(book("abc"));
        let preview = apply_stages(doc.book(), &[vec![Edit::new(1, 2, "X")]]).unwrap();
        let expected = doc.revision();
        assert!(doc.commit(expected, preview.clone()).unwrap());
        assert!(doc.replace_body(0, "zaXc").unwrap());
        assert!(doc.undo());
        assert_eq!(doc.book(), &preview);
        assert!(doc.commit(expected, preview.clone()).is_err());
        assert!(!doc.commit(doc.revision(), preview).unwrap());
        assert!(doc.undo());
        assert_eq!(doc.book().to_text(), "abc");
        assert!(doc.redo());
        assert!(doc.redo());
        assert!(!doc.redo());
        assert_eq!(doc.book().to_text(), "zaXc");
        assert_eq!(doc.revision(), expected + 6);
        assert!(doc.undo());
        assert!(doc.replace_body(0, "其他").unwrap());
        assert!(!doc.can_redo());
    }

    #[test]
    fn invalid_and_empty_operations_preserve_history() {
        let mut empty = book("abc");
        empty.chapters.clear();
        let mut doc = Document::new(empty.clone());
        assert_eq!(doc.book().chapters.len(), 1);
        doc.replace_body(0, "改").unwrap();
        doc.undo();
        let rev = doc.revision();
        assert!(doc.commit(rev, empty).is_err());
        assert!(doc.replace_body(usize::MAX, "越界").is_err());
        assert!(!doc.replace_body(0, "").unwrap());
        assert_eq!(doc.revision(), rev);
        assert!(doc.redo());
        assert_eq!(doc.book().to_text(), "改");
    }

    #[test]
    fn same_text_structure_and_metadata_are_undoable() {
        let original = book("序\n第1章\n甲\n第2章\n乙\n第3章\n丙");
        let mut doc = Document::new(original.clone());
        let mut merged = original.clone();
        merged.merge_with_next(1).unwrap();
        assert_eq!(merged.to_text(), original.to_text());
        assert!(doc.commit(doc.revision(), merged.clone()).unwrap());
        let mut changed = merged.clone();
        changed.title = "新书".into();
        changed.author = None;
        changed.rename(1, "第一卷 目录名").unwrap();
        changed.move_chapter(0, 1).unwrap();
        assert!(doc.commit(doc.revision(), changed.clone()).unwrap());
        assert!(doc.undo());
        assert_eq!(doc.book(), &merged);
        assert!(doc.undo());
        assert_eq!(doc.book(), &original);
        assert!(doc.redo() && doc.redo());
        assert_eq!(doc.book(), &changed);
    }

    #[test]
    fn stages_follow_shifted_coordinates_without_reparsing_manual_structure() {
        let mut b = book("序\n第1章\n甲\n第2章\n乙\n第3章\n丙");
        b.merge_with_next(1).unwrap();
        b.chapters[1].title = "手工名".into();
        b.chapters[1].level = 0;
        let text = b.to_text();
        let a = text.find('1').unwrap();
        let x = text.find('甲').unwrap();
        let first = vec![Edit::new(a, a + 1, "十二"), Edit::new(x, x + 3, "甲甲甲")];
        let mid = apply_edits(&text, &first).unwrap();
        let y = mid.find('2').unwrap();
        let z = mid.find('3').unwrap();
        let second = vec![
            Edit::new(y, y + 1, "九"),
            Edit::new(z, z + 1, "十"),
            Edit::new(mid.len(), mid.len(), "！"),
        ];
        let expected = apply_edits(&mid, &second).unwrap();
        let out = apply_stages(&b, &[first, vec![], second]).unwrap();
        assert_eq!(out.to_text(), expected);
        assert_eq!(out.chapters.len(), 3);
        assert_eq!(out.chapters[0], b.chapters[0]);
        assert_eq!(out.chapters[1].title, "手工名");
        assert_eq!(out.chapters[1].level, 0);
        assert_eq!(out.chapters[1].body, "甲甲甲\n第九章\n乙\n");
        assert_eq!(out.chapters[2].title, "第十章");
        assert_eq!(out.chapters[2].body, "丙！");
        assert_eq!(b.to_text(), text);
    }

    #[test]
    fn insertion_boundaries_skip_empty_fields_and_preserve_length_splits() {
        let mut b = OwnedBook::split_by_length("甲\n乙\n丙", "书", None, 2).unwrap();
        b.chapters[1].body.clear();
        let at = b.chapters[0].body.len();
        let out = apply_stages(
            &b,
            &[vec![Edit::new(at, at, "丁"), Edit::new(at, at, "戊")]],
        )
        .unwrap();
        assert_eq!(&out.chapters[..2], &b.chapters[..2]);
        assert_eq!(out.chapters[2].body, "丁戊丙");
        assert_eq!(out.chapters[2].title, "第3段");
        assert!(apply_stages(&b, &[vec![Edit::new(0, at + 3, "替换")]]).is_err());

        let b = book("第1章\n第2章\n");
        let at = "第1章\n".len();
        let end = b.to_text().len();
        let out = apply_stages(
            &b,
            &[vec![
                Edit::new(at, at, "　"),
                Edit::new(end, end, "末章正文"),
            ]],
        )
        .unwrap();
        assert_eq!(out.chapters[0], b.chapters[0]);
        assert_eq!(out.chapters[1].heading.as_deref(), Some("　第2章\n"));
        assert_eq!(out.chapters[1].body, "末章正文");
    }

    #[test]
    fn ordinary_line_split_and_crlf_survive_both_edit_paths() {
        let original = book("第一行\r\n普通切点\r\n末行");
        let mut split = original.clone();
        split.split_at(0, "第一行\r\n".len()).unwrap();
        let mut doc = Document::new(original.clone());
        assert!(doc.commit(doc.revision(), split.clone()).unwrap());
        assert!(doc.replace_body(0, "序").unwrap());
        assert!(!doc.replace_body(0, "序").unwrap());
        let at = "序\r\n".len();
        let body = at + "普通切点\r\n".len();
        let out = apply_stages(
            doc.book(),
            &[vec![
                Edit::new(at, at + 6, "手工"),
                Edit::new(body, body, "新"),
            ]],
        )
        .unwrap();
        assert_eq!(out.to_text(), "序\r\n手工切点\r\n新末行");
        // 默认拆分保留切点行在新章正文中（P0-01），编辑映射到同一章。
        assert_eq!(out.chapters[1].body, "手工切点\r\n新末行");
        assert!(doc.undo() && doc.undo());
        assert_eq!(doc.book(), &original);
        assert!(doc.redo());
        assert_eq!(doc.book(), &split);
    }

    #[test]
    fn unsafe_or_malformed_later_stage_never_commits_partial_edits() {
        let original = book("第1章\n甲\n第2章\n乙\n");
        let text = original.to_text();
        let body = text.find('甲').unwrap();
        let next = text.find("第2章").unwrap();
        let end = text.len();
        for bad in [
            vec![Edit::new(body - 1, body, "")],
            vec![Edit::new(0, body, " \n")],
            vec![Edit::new(0, body, "标题\n正文\n")],
            vec![Edit::new(0, body + 3, "新标题\n正文")],
            vec![Edit::new(next - 1, next, "")],
            vec![Edit::new(body, next + 3, "替换")],
            vec![Edit::new(end - 1, end, "")],
            vec![Edit::new(1, 1, "!")],
            vec![Edit::new(end + 1, end + 1, "!")],
            vec![Edit::new(body, 0, "")],
            vec![Edit::new(0, 4, "a"), Edit::new(3, 4, "b")],
            vec![Edit::new(body, body, "a"), Edit::new(0, 0, "b")],
        ] {
            let first = vec![Edit::new(body, body + 3, "新")];
            assert!(apply_stages(&original, &[first, bad]).is_err());
            assert_eq!(original.to_text(), text);
        }
    }

    #[test]
    fn merge_split_undo_redo_round_trip() {
        let original = book("第1章\n甲\n第2章\n乙\n");
        let mut doc = Document::new(original.clone());
        // 合并第1、2章。
        let mut merged = doc.book().clone();
        merged.merge_with_next(0).unwrap();
        assert!(doc.commit(doc.revision(), merged).unwrap());
        assert_eq!(doc.book().to_text(), original.to_text());
        // 在「乙」前拆分（默认保留切点行正文）。
        let mut split = doc.book().clone();
        let off = split.chapters[0].body.find("乙").unwrap();
        split.split_at(0, off).unwrap();
        assert!(doc.commit(doc.revision(), split).unwrap());
        assert_eq!(doc.book().to_text(), original.to_text());
        // 撤销两步回到原文，重做两步恢复。
        assert!(doc.undo());
        assert!(doc.undo());
        assert_eq!(doc.book(), &original);
        assert!(doc.redo());
        assert!(doc.redo());
        assert_eq!(doc.book().to_text(), original.to_text());
    }

    #[test]
    fn history_keeps_utf8_fragments_and_evicts_oldest_steps() {
        let tail = "文".repeat(10_000);
        let mut doc = Document::new(book(&format!("甲一{tail}")));
        doc.replace_body(0, &format!("甲丁{tail}")).unwrap();
        let Patch::Body(_, edit) = &doc.history[0].patches[0] else {
            panic!("应只记录正文差异")
        };
        assert_eq!(edit.new, "一");
        assert!(doc.undo());
        assert_eq!(doc.book().chapters[0].body, format!("甲一{tail}"));
        for i in 0..=MAX_STEPS {
            doc.replace_body(0, &i.to_string()).unwrap();
        }
        for _ in 0..MAX_STEPS {
            assert!(doc.undo());
        }
        assert!(!doc.undo());
        assert_eq!(doc.book().to_text(), "0");
    }
}
