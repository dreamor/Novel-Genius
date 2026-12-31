//! 用户词典维护：审阅词/替换对/拼音词的导入、新增、原位编辑、删除与导出
//! （报告 §6.2 / §7.1 模块拆分）。词表内容变化即收回执行授权（P0-04）。
use super::*;
use std::fs;
use std::path::{Path, PathBuf};

/// 删除第 i 条后修正原位编辑下标：被删条目取消编辑（返回 true），其后条目下标前移。
fn shift_edit_index(edit: &mut Option<usize>, removed: usize) -> bool {
    match *edit {
        Some(e) if e == removed => {
            *edit = None;
            true
        }
        Some(e) if e > removed => {
            *edit = Some(e - 1);
            false
        }
        _ => false,
    }
}

impl AppView {
    pub(super) fn import_review_pairs(&mut self, cx: &mut Context<Self>) {
        self.import(
            "txt",
            |v, s| {
                v.processing.pairs_enabled = false;
                v.processing.pair_edit = None;
                v.processing.review_pairs = core::review::parse_pairs(s);
                Ok(format!(
                    "导入 {} 对错字/敏感词替换",
                    v.processing.review_pairs.len()
                ))
            },
            cx,
        );
    }
    /// 导入用户确认的拼音→汉字词表（无内置词典）；默认停用，须预览确认。
    pub(super) fn import_pinyin(&mut self, cx: &mut Context<Self>) {
        self.import(
            "txt",
            |v, s| {
                v.processing.pinyin_enabled = false;
                v.processing.pinyin_edit = None;
                v.processing.pinyin_pairs = core::review::parse_pairs(s);
                Ok(format!(
                    "导入 {} 对拼音还原词（仅用户确认）",
                    v.processing.pinyin_pairs.len()
                ))
            },
            cx,
        );
    }
    /// 手工新增/原位编辑单个审阅词（报告 §4.4 / §6.2 词典维护）。
    pub(super) fn add_review_term(&mut self, cx: &mut Context<Self>) {
        let t = self
            .processing
            .term_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if t.is_empty() {
            self.report("请输入要新增的审阅词", cx);
            return;
        }
        let edit = self.processing.term_edit;
        if self
            .processing
            .review_terms
            .iter()
            .enumerate()
            .any(|(j, x)| x == &t && Some(j) != edit)
        {
            self.report("词典中已有该审阅词", cx);
            return;
        }
        match edit {
            Some(i) if i < self.processing.review_terms.len() => {
                self.processing.review_terms[i] = t.clone();
            }
            _ => self.processing.review_terms.push(t.clone()),
        }
        self.processing.review_count = None;
        self.processing.term_hits.clear();
        self.processing.term_hit_page = 0;
        self.processing.term_edit = None;
        self.settings_changed(cx);
        self.processing
            .term_input
            .update(cx, |f, cx| f.set_value(String::new(), cx));
        self.report(
            if edit.is_some() {
                format!("已更新审阅词「{t}」")
            } else {
                format!("已添加审阅词「{t}」")
            },
            cx,
        );
    }
    pub(super) fn delete_review_term(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.processing.review_terms.len() {
            self.processing.review_terms.remove(i);
            self.processing.review_count = None;
            self.processing.term_hits.clear();
            self.processing.term_hit_page = 0;
            self.processing.term_page = self
                .processing
                .term_page
                .min(self.processing.review_terms.len().saturating_sub(1) / 8);
            if shift_edit_index(&mut self.processing.term_edit, i) {
                self.processing
                    .term_input
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
            }
            self.settings_changed(cx);
        }
    }
    /// 进入原位编辑：把第 i 条载入输入框，保存时覆盖（报告 §6.2）。
    pub(super) fn edit_review_term(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(t) = self.processing.review_terms.get(i).cloned() else {
            return;
        };
        self.processing.term_edit = Some(i);
        self.processing
            .term_input
            .update(cx, |f, cx| f.set_value(t, cx));
        cx.notify();
    }
    /// 手工新增/原位编辑替换对（错=正），解析同导入格式。
    pub(super) fn add_review_pair(&mut self, cx: &mut Context<Self>) {
        let s = self.processing.pair_input.read(cx).value().to_owned();
        let pairs = core::review::parse_pairs(&s);
        if pairs.is_empty() {
            self.report("请按「错=正」格式输入替换对", cx);
            return;
        }
        let edit = self.processing.pair_edit;
        if let Some(i) = edit {
            // 原位编辑只接受一对，且不得与其他条目重键。
            if pairs.len() != 1 {
                self.report("编辑时请输入一对「错=正」", cx);
                return;
            }
            let (a, b) = pairs.into_iter().next().expect("已检查 len==1");
            if self
                .processing
                .review_pairs
                .iter()
                .enumerate()
                .any(|(j, (x, _))| *x == a && j != i)
            {
                self.report("已有同错词的替换对", cx);
                return;
            }
            if i < self.processing.review_pairs.len() {
                self.processing.review_pairs[i] = (a, b);
            }
            self.processing.pair_edit = None;
            self.processing.pairs_enabled = false;
            self.processing
                .pair_input
                .update(cx, |f, cx| f.set_value(String::new(), cx));
            self.settings_changed(cx);
            self.report("已更新替换对（授权已重置，须重新启用）", cx);
            return;
        }
        let mut n = 0;
        for (a, b) in pairs {
            if !self.processing.review_pairs.iter().any(|(x, _)| *x == a) {
                self.processing.review_pairs.push((a, b));
                n += 1;
            }
        }
        // P0-04：词表内容变化即收回整表授权。
        if n > 0 {
            self.processing.pairs_enabled = false;
        }
        self.processing
            .pair_input
            .update(cx, |f, cx| f.set_value(String::new(), cx));
        self.settings_changed(cx);
        self.report(format!("已添加 {n} 对替换（授权已重置，须重新启用）"), cx);
    }
    pub(super) fn delete_review_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.processing.review_pairs.len() {
            self.processing.review_pairs.remove(i);
            self.processing.pairs_enabled = false;
            self.processing.pair_page = self
                .processing
                .pair_page
                .min(self.processing.review_pairs.len().saturating_sub(1) / 8);
            if shift_edit_index(&mut self.processing.pair_edit, i) {
                self.processing
                    .pair_input
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
            }
            self.settings_changed(cx);
        }
    }
    /// 进入原位编辑：把第 i 对载入输入框（制表符分隔，导入格式兼容）。
    pub(super) fn edit_review_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((a, b)) = self.processing.review_pairs.get(i).cloned() else {
            return;
        };
        self.processing.pair_edit = Some(i);
        self.processing
            .pair_input
            .update(cx, |f, cx| f.set_value(format!("{a}\t{b}"), cx));
        cx.notify();
    }
    /// 手工新增/原位编辑拼音词（拼音=汉字）。
    pub(super) fn add_pinyin_pair(&mut self, cx: &mut Context<Self>) {
        let s = self.processing.pinyin_input.read(cx).value().to_owned();
        let pairs = core::review::parse_pairs(&s);
        if pairs.is_empty() {
            self.report("请按「dēng=灯」格式输入拼音词", cx);
            return;
        }
        let edit = self.processing.pinyin_edit;
        if let Some(i) = edit {
            if pairs.len() != 1 {
                self.report("编辑时请输入一对「拼音=汉字」", cx);
                return;
            }
            let (a, b) = pairs.into_iter().next().expect("已检查 len==1");
            if self
                .processing
                .pinyin_pairs
                .iter()
                .enumerate()
                .any(|(j, (x, _))| *x == a && j != i)
            {
                self.report("已有同拼音的词条", cx);
                return;
            }
            if i < self.processing.pinyin_pairs.len() {
                self.processing.pinyin_pairs[i] = (a, b);
            }
            self.processing.pinyin_edit = None;
            self.processing.pinyin_enabled = false;
            self.processing
                .pinyin_input
                .update(cx, |f, cx| f.set_value(String::new(), cx));
            self.settings_changed(cx);
            self.report("已更新拼音词（授权已重置，须重新启用）", cx);
            return;
        }
        let mut n = 0;
        for (a, b) in pairs {
            if !self.processing.pinyin_pairs.iter().any(|(x, _)| *x == a) {
                self.processing.pinyin_pairs.push((a, b));
                n += 1;
            }
        }
        // P0-04：词表内容变化即收回整表授权。
        if n > 0 {
            self.processing.pinyin_enabled = false;
        }
        self.processing
            .pinyin_input
            .update(cx, |f, cx| f.set_value(String::new(), cx));
        self.settings_changed(cx);
        self.report(format!("已添加 {n} 对拼音词（授权已重置，须重新启用）"), cx);
    }
    pub(super) fn delete_pinyin_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.processing.pinyin_pairs.len() {
            self.processing.pinyin_pairs.remove(i);
            self.processing.pinyin_enabled = false;
            self.processing.pinyin_page = self
                .processing
                .pinyin_page
                .min(self.processing.pinyin_pairs.len().saturating_sub(1) / 8);
            if shift_edit_index(&mut self.processing.pinyin_edit, i) {
                self.processing
                    .pinyin_input
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
            }
            self.settings_changed(cx);
        }
    }
    /// 进入原位编辑：把第 i 对拼音词载入输入框。
    pub(super) fn edit_pinyin_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((a, b)) = self.processing.pinyin_pairs.get(i).cloned() else {
            return;
        };
        self.processing.pinyin_edit = Some(i);
        self.processing
            .pinyin_input
            .update(cx, |f, cx| f.set_value(format!("{a}\t{b}"), cx));
        cx.notify();
    }
    /// 取消全部词典原位编辑并清空输入框。
    pub(super) fn cancel_dict_edit(&mut self, cx: &mut Context<Self>) {
        self.processing.term_edit = None;
        self.processing.pair_edit = None;
        self.processing.pinyin_edit = None;
        for f in [
            &self.processing.term_input,
            &self.processing.pair_input,
            &self.processing.pinyin_input,
        ] {
            f.update(cx, |f, cx| f.set_value(String::new(), cx));
        }
        cx.notify();
    }
    /// 导出词表到所选路径（源稿只读承诺）：拒绝覆盖当前加载的源 TXT 或项目文件，
    /// 避免误选正在编辑的小说并确认系统覆盖提示后，磁盘小说被词表替换而界面仍显示原稿。
    pub(super) fn write_dict_export(&self, path: &Path, content: &str) -> core::Result<()> {
        // 目标可能尚不存在：规范化「父目录 + 文件名」以便与已存在的源文件比较。
        let norm = |p: &Path| -> PathBuf {
            if let Ok(c) = fs::canonicalize(p) {
                return c;
            }
            match (p.parent(), p.file_name()) {
                (Some(par), Some(name)) => fs::canonicalize(par)
                    .map(|c| c.join(name))
                    .unwrap_or_else(|_| p.to_path_buf()),
                _ => p.to_path_buf(),
            }
        };
        let target = norm(path);
        let hits = |p: &Path| norm(p) == target;
        if let Some(src) = self.loaded.as_ref().and_then(|l| l.source.as_deref()) {
            // 项目记录的相对 source_path 以**项目目录**解释（非进程 CWD），
            // 否则项目目录与 CWD 不同时真正的源稿未被识别。
            let project_dir = Path::new(&self.project.label)
                .parent()
                .filter(|p| !p.as_os_str().is_empty());
            let resolved = if src.is_absolute() {
                src.to_path_buf()
            } else {
                project_dir
                    .map(|d| d.join(src))
                    .unwrap_or_else(|| src.to_path_buf())
            };
            if hits(&resolved) {
                return Err(core::Error::Book(
                    "拒绝覆盖当前源 TXT（源稿只读）；请另选导出路径".into(),
                ));
            }
        }
        if !self.project.label.is_empty() && hits(Path::new(&self.project.label)) {
            return Err(core::Error::Book(
                "拒绝覆盖当前项目文件；请另选导出路径".into(),
            ));
        }
        // 源稿只读：统一用 write_new（persist_noclobber）拒绝覆盖**任何**已有文件。
        // 路径比较无法识别硬链接/别名指向同一底层文件，原子拒覆盖才是可靠保证。
        core::workflow::write_new(path, content.as_bytes())
            .map_err(|e| core::Error::Book(format!("导出失败（目标已存在，不覆盖）：{e}")))
    }

    /// 导出审阅词典（每行一词，可直接再导入；报告 §6.2 词典可迁移）。
    pub(super) fn export_review_terms(&mut self, cx: &mut Context<Self>) {
        let terms = self.processing.review_terms.clone();
        if terms.is_empty() {
            self.report("审阅词典为空，无可导出内容", cx);
            return;
        }
        let n = terms.len();
        let content = terms.join("\n") + "\n";
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .set_file_name("review-terms.txt"),
            true,
            cx,
            move |v, path, cx| match v.write_dict_export(&path, &content) {
                Ok(()) => v.report(format!("已导出 {n} 条审阅词"), cx),
                Err(e) => v.report(format!("导出失败：{e}"), cx),
            },
        );
    }
    /// 导出替换对（制表符分隔，parse_pairs 可直接读回）。
    pub(super) fn export_review_pairs(&mut self, cx: &mut Context<Self>) {
        let pairs = self.processing.review_pairs.clone();
        if pairs.is_empty() {
            self.report("替换对为空，无可导出内容", cx);
            return;
        }
        let n = pairs.len();
        let content = pairs
            .iter()
            .map(|(a, b)| format!("{a}\t{b}"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .set_file_name("review-pairs.txt"),
            true,
            cx,
            move |v, path, cx| match v.write_dict_export(&path, &content) {
                Ok(()) => v.report(format!("已导出 {n} 对替换"), cx),
                Err(e) => v.report(format!("导出失败：{e}"), cx),
            },
        );
    }
    /// 导出拼音词表（制表符分隔，parse_pairs 可直接读回）。
    pub(super) fn export_pinyin_pairs(&mut self, cx: &mut Context<Self>) {
        let pairs = self.processing.pinyin_pairs.clone();
        if pairs.is_empty() {
            self.report("拼音词表为空，无可导出内容", cx);
            return;
        }
        let n = pairs.len();
        let content = pairs
            .iter()
            .map(|(a, b)| format!("{a}\t{b}"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        self.choose(
            rfd::AsyncFileDialog::new()
                .add_filter("文本", &["txt"])
                .set_file_name("pinyin-pairs.txt"),
            true,
            cx,
            move |v, path, cx| match v.write_dict_export(&path, &content) {
                Ok(()) => v.report(format!("已导出 {n} 对拼音词"), cx),
                Err(e) => v.report(format!("导出失败：{e}"), cx),
            },
        );
    }
}
