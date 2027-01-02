//! 桌面工作区：唯一已确认文档、只读预览与章内草稿互相隔离。
#![windows_subsystem = "windows"]

mod batch;
mod chapters;
mod dictionary;
mod editor;
mod export_panel;
mod field;
mod panels;
mod preview;
mod recovery;
mod review;
mod rules;
mod state;
mod storage;
mod wizard;
mod workflow;

#[cfg(test)]
mod interaction_tests;

use editor::MultiEditor;
use field::Field;
use gpui::{
    div, font, prelude::*, px, rgb, uniform_list, App, Bounds, ClipboardItem, Context, Entity,
    Focusable, FontWeight, MouseButton, MouseMoveEvent, Render, ScrollStrategy, TextRun,
    TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use novel_genius_core::{
    self as core,
    automation::Plan,
    convert::Variant,
    document::Document,
    epub::{Cover, EpubVersion, ExportOptions},
    epub_style::{StyleOptions, Theme},
    heading::{self, NumberStyle},
    kindle::KindleFormat,
    model::OwnedBook,
    preset::Punctuation,
    project::{self, Project, Recovery},
    publication,
    rulelib::RuleLibrary,
    text,
};
use preview::Preview;
use state::*;
use std::path::PathBuf;

const UI_FONT: &str = if cfg!(target_os = "macos") {
    "PingFang SC"
} else {
    "Microsoft YaHei"
};

const CANVAS: u32 = 0xf4f6f5;
const SURFACE: u32 = 0xffffff;
const TEXT: u32 = 0x202a26;
const MUTED: u32 = 0x5c6963;
const BORDER: u32 = 0xdce2de;
const ACCENT: u32 = 0x126b5b;
const ACCENT_HOVER: u32 = 0x0d5649;
const SELECTED: u32 = 0xe4f0eb;

/// 阅读区分页阈值：超过此行数的章节按页渲染，避免一次性创建全书 UI 元素。
pub(crate) const READING_PAGE_LINES: usize = 1000;

struct AppView {
    loaded: Option<Loaded>,
    selected: usize,
    /// 多选集合（Cmd 切换、Shift 范围）；用于「删除选中」。文档变化后清空。
    selected_set: std::collections::BTreeSet<usize>,
    /// 折叠的卷（level0）稳定章节 ID；其下属章/节在目录树中隐藏。
    /// 按 ID 而非下标：重排/移动后折叠状态不漂移。
    collapsed: std::collections::BTreeSet<u64>,
    panel: Panel,
    /// 通用任务状态（报告 §2.6），并发门控用 busy() 派生。
    task: TaskState,
    status: String,
    chapter_scroll: UniformListScrollHandle,
    content_scroll: gpui::ScrollHandle,
    /// 查找/审核跳转后待精确校正的阅读区子项下标（布局完成后按真实行边界定位，§6.1）。
    pending_search_scroll: Option<usize>,
    edit_mode: bool,
    /// 放弃未保存草稿需二次确认，防止误点丢失长时间编辑。
    discard_draft_confirm: bool,
    editor: Entity<MultiEditor>,
    draft: String,
    preview: Option<Preview>,
    show_original: bool,
    plan: Plan,
    rules: RuleLibrary,
    title_field: Entity<Field>,
    author_field: Entity<Field>,
    search_field: Entity<Field>,
    replace_field: Entity<Field>,
    use_regex: bool,
    /// 查找状态（失效/导航/分页自治）。
    search: SearchState,
    /// 目录搜索与告警过滤。
    chapter_filter: ChapterFilterState,
    /// 词典/拼音输入（定义与授权分离）。
    processing: ProcessingState,
    /// 审核修复只临时改写排版方案；预览确认、放弃或失败时恢复这里的快照。
    audit_plan_before: Option<Plan>,
    /// 简洁模式：只保留主要工作流（预设/预览/查找/结果/审核），隐藏专业参数。
    /// 默认开启（报告 §7.2：普通用户首次打开不应面对大量参数）。
    simple_mode: bool,
    /// 一键制作向导（报告 §10 第四轮）：分步引导 打开→方案→检查→输出→预览→制作。
    wizard_active: bool,
    wizard_step: usize,
    /// 向导分步确认（报告 §6.3）：已选方案 / 明确不整理 / 已确认最终导出内容。
    /// 返回前一步修改时相关确认自动失效。
    wizard_plan_chosen: bool,
    wizard_skip: bool,
    wizard_confirmed: bool,
    /// 导出配置（格式/样式/封面/字体/编码/制作前检查）。
    export: ExportState,
    /// 审核结果与白名单。
    audit: AuditState,
    sandbox_sample: Entity<Field>,
    sandbox_out: String,
    split_line: Entity<Field>,
    split_size: Entity<Field>,
    /// 字数均分边界：0=行 1=段落 2=句子 3=严格字数。
    split_size_mode: usize,
    rename_field: Entity<Field>,
    renumber_start: Entity<Field>,
    reset_volume: bool,
    chapter_pattern: Entity<Field>,
    chapter_additional: Entity<Field>,
    issues: Vec<heading::Issue>,
    chapter_chars: Vec<usize>,
    flagged: std::collections::BTreeSet<usize>,
    stats: String,
    /// 最近一次自动整理/成书的分项报告与输出目录（供结果面板）。
    /// 绑定提交时的文档修订：此后任何编辑都使「撤销整理」失效。
    last_result: Option<workflow::OrganizeResult>,
    /// 最近一次成功提交整理的配置快照；书稿仍处于该修订且配置未变时，
    /// 再次「自动整理/整理并导出」先征求确认，避免非幂等规则重复执行。
    last_organize: Option<workflow::OrganizeRecord>,
    /// 重复整理确认中的操作；工具区显示确认面板，确认前不执行。
    rerun_prompt: Option<workflow::Action>,
    /// 「整理并导出」先过制作前检查（P1-07）：检查通过后继续整理+出版的输出目录。
    pending_organize_export: Option<PathBuf>,
    /// NG-029：整理并导出已算出的候选书稿（对候选检查，确认后发布同一份）。
    export_candidate: Option<workflow::ExportCandidate>,
    /// 统计后台任务序号：每次 refresh 递增，过期任务回传时丢弃，避免阻塞 UI。
    stats_sequence: u64,
    issue_page: usize,
    rule_page: usize,
    literal_page: usize,
    /// 规则编辑与组织（编辑器/搜索/分组/冲突）。
    rule_editor: RuleEditorState,
    /// 项目与恢复生命周期。
    project: ProjectState,
    /// 批处理任务（进度/取消/结果）。
    batch: BatchState,
    /// 输入编码：仅下次打开 TXT 生效（一次性打开选项，不属于导出配置）。
    input_encoding: Option<text::Encoding>,
    /// 阅读区当前页（超大章分页渲染）；切章重置。
    reading_page: usize,
    /// 阅读区鼠标选取（报告 §4.3 / §6.1）：字符级锚点与选区，
    /// 位置为 (绝对逻辑行下标, 行内字节偏移)；支持拖选跨行/跨段。
    read_anchor: Option<(usize, usize)>,
    read_sel: Option<((usize, usize), (usize, usize))>,
    /// NG-121（二轮）：选区所属的视图版本（文档会话, 文档修订, 是否原书视图,
    /// 是否有预览）——无操作 refresh 不再吞选区；修订漂移、视图切换或**切换书籍**
    /// （会话递增，两书修订可以相同）才失效。
    read_sel_revision: Option<(u64, u64, bool, bool, u64)>,
    /// NG-151（四轮）：预览内容修订计数——预览内部「拒绝此处/恢复此处/跳过
    /// 本章」会改变预览正文但不改变文档修订与四个视图字段；选区版本键须含
    /// 该计数（预览正文变化即失效旧选区坐标）。
    preview_rev: u64,
    /// NG-121（二轮）：文档会话计数——每次打开（含换书）递增。选区版本键
    /// 的一部分：同一会话内的 revision 相同不等于同一本书。
    document_session: u64,
    /// 左键拖选进行中（松开即止）。
    read_selecting: bool,
    /// 审核/审阅命中定位高亮：(章下标, 正文绝对字节范围)；切章/改稿即清除。
    audit_focus: Option<(usize, std::ops::Range<usize>)>,
    /// 插图资源清单（引用, 可嵌入）；按需扫描，缺失标红。
    image_list: Vec<(String, bool)>,
    /// 平台「打开方式」(Finder Open With) 投递的文件 URL 队列；render 时排空打开。
    pending_open: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl AppView {
    fn new(cx: &mut Context<Self>) -> Self {
        let mut field = |value: &str, hint| cx.new(|cx| Field::new(value.to_owned(), hint, cx));
        // 先创建后加入的输入框，避免字段闭包与结构体内 cx.new 的可变借用冲突。
        let chapter_search = field("", "搜索章节标题 / 输入章号跳转");
        let rule_search = field("", "搜索规则名称 / 表达式");
        let rule_name = field("", "规则名称");
        let rule_pattern = field("", "匹配表达式（PCRE2 正则）");
        let rule_replacement = field("", "替换为（支持 $1 捕获组）");
        let rule_group = field("", "分组标签（可选，如：广告清理）");
        let rule_profile_name = field("", "规则方案名（如：网文清理）");
        let custom_size = field("100", "正文字号 %（100=阅读器默认）");
        let custom_line = field("160", "行高 %（160=1.6 倍）");
        let custom_margin = field("0", "页面顶部留白 px");
        let custom_indent = field("0", "首行缩进 em（如 2）");
        let custom_spacing = field("0.3", "段间距 em");
        let custom_font = field("", "自定义字体栈（可选，如 \"PingFang SC\", serif）");
        let term_input = field("", "新增审阅词（回车或点添加）");
        let pair_input = field("", "新增替换对：错=正");
        let pinyin_input = field("", "新增拼音词：dēng=灯");
        let mut view = Self {
            title_field: field("", "书名"),
            author_field: field("", "作者（可选）"),
            search_field: field("", "查找内容"),
            replace_field: field("", "替换为（留空为删除）"),
            sandbox_sample: field("甲你好乙", "沙盒样本"),
            split_line: field("2", "拆分行号"),
            split_size: field("3000", "每章字数"),
            split_size_mode: 0,
            rename_field: field("", "新章标题"),
            renumber_start: field("1", "起始章号"),
            chapter_pattern: field("", "自定义行首正则（可选）"),
            chapter_additional: field("", "附加分章正则（可选，如 ^\\s*(简介|后记)）"),
            editor: cx.new(|cx| MultiEditor::new(String::new(), cx)),
            draft: String::new(),
            edit_mode: false,
            discard_draft_confirm: false,
            loaded: None,
            selected: 0,
            selected_set: std::collections::BTreeSet::new(),
            collapsed: std::collections::BTreeSet::new(),
            panel: Panel::Proof,
            task: TaskState::Idle,
            status: "打开 TXT 或加载项目开始整理".into(),
            chapter_scroll: UniformListScrollHandle::new(),
            content_scroll: gpui::ScrollHandle::new(),
            pending_search_scroll: None,
            preview: None,
            show_original: false,
            plan: core::automation::auto_plan(),
            rules: RuleLibrary::with_builtin(),
            use_regex: false,
            search: SearchState::new(),
            chapter_filter: ChapterFilterState {
                search: chapter_search,
                flagged_only: false,
                text: String::new(),
            },
            processing: ProcessingState::new(term_input, pair_input, pinyin_input),
            audit_plan_before: None,
            simple_mode: true,
            wizard_active: false,
            wizard_step: 0,
            wizard_plan_chosen: false,
            wizard_skip: false,
            wizard_confirmed: false,
            export: ExportState {
                base: None,
                converter_field: cx
                    .new(|cx| Field::new(String::new(), "Calibre 转换器路径（可选）", cx)),
                format: Format::Epub,
                epub_version: EpubVersion::V2,
                theme: Theme::Simple,
                cover: Cover::Text,
                cover_label: "文字封面".into(),
                cover_thumb: None,
                embed_font: false,
                font_bytes: None,
                font_label: "未选择字体".into(),
                font_path: None,
                txt_encoding: 0,
                txt_newline: 0,
                check: None,
                custom_size,
                custom_line,
                custom_margin,
                custom_indent,
                custom_spacing,
                custom_font,
                sample_chapter: None,
                sample_width: 0,
                toc_collapsed: false,
                last_epub: None,
                resource_base: None,
            },
            audit: AuditState::new(),
            sandbox_out: String::new(),
            reset_volume: false,
            issues: Vec::new(),
            chapter_chars: Vec::new(),
            flagged: std::collections::BTreeSet::new(),
            stats: String::new(),
            last_result: None,
            last_organize: None,
            rerun_prompt: None,
            pending_organize_export: None,
            export_candidate: None,
            stats_sequence: 0,
            issue_page: 0,
            rule_page: 0,
            literal_page: 0,
            rule_editor: RuleEditorState {
                search: rule_search,
                search_text: String::new(),
                open: false,
                edit_id: None,
                edit_mode: 1,
                name: rule_name,
                pattern: rule_pattern,
                replacement: rule_replacement,
                group: rule_group,
                group_filter: String::new(),
                conflicts: std::collections::BTreeMap::new(),
                profile_name: rule_profile_name,
                profiles: core::rulelib::list_rule_profiles(),
            },
            project: ProjectState {
                label: String::new(),
                dirty: false,
                last_saved: None,
                recent: project::load_recent(),
                recoveries: project::recovery_infos(),
                delete_confirm: None,
                cleanup_confirm: false,
                keep: 5,
                keep_per_book: false,
                save_sequence: 0,
                recovery_pending: false,
                edit_timer: None,
                history: Vec::new(),
            },
            batch: BatchState {
                inputs: Vec::new(),
                out: None,
                reports: Vec::new(),
                recursive: false,
                cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                progress: std::sync::Arc::new(std::sync::Mutex::new((0, 0, String::new()))),
                retry_field: cx.new(|cx| Field::new("0".to_owned(), "失败重试次数", cx)),
                books_slot: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
                finished: true,
                confirm_run: false,
                resume_config: None,
                resume_books: Vec::new(),
                resume_audit: Vec::new(),
                resume_audit_pending: false,
                resume_audit_sequence: 0,
                session_save_failed: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                font_warning: None,
                expanded_preview: None,
            },
            input_encoding: None,
            pending_open: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            reading_page: 0,
            read_anchor: None,
            read_sel: None,
            read_sel_revision: None,
            document_session: 0,
            preview_rev: 0,
            read_selecting: false,
            audit_focus: None,
            image_list: Vec::new(),
        };
        // 恢复上次批处理会话（报告 §10 任务列表持久化）。
        if let Some(s) = core::batch::load_session() {
            view.batch.inputs = s.inputs;
            view.batch.out = Some(s.out_dir);
            view.batch.recursive = s.recursive;
            view.batch.reports = s.reports;
            *view.batch.books_slot.lock().unwrap() = s.books;
            view.batch.finished = s.finished;
        }
        // 编辑器光标、选区和输入法组字都会通知。只对已上屏的内容变化安排恢复存档。
        cx.observe(&view.editor, |this, editor, cx| {
            if !this.edit_mode {
                return;
            }
            let editor = editor.read(cx);
            if editor.composing() || editor.value() == this.draft {
                return;
            }
            this.draft = editor.value().to_owned();
            this.defer_save(cx);
        })
        .detach();
        // 每次仅处理发出通知的字段，另一字段可能还在 IME 组字。
        for (field, title) in [(&view.title_field, true), (&view.author_field, false)] {
            cx.observe(field, move |this, field, cx| {
                let Some(l) = &mut this.loaded else {
                    return;
                };
                let book = l.doc.book();
                let original = if title {
                    book.title.as_str()
                } else {
                    book.author.as_deref().unwrap_or_default()
                };
                let Some(value) = field.read(cx).committed_change(original) else {
                    return;
                };
                let changed = if title {
                    let author = book.author.clone();
                    l.doc.replace_metadata(value, author.as_deref())
                } else {
                    let name = book.title.clone();
                    l.doc
                        .replace_metadata(&name, (!value.is_empty()).then_some(value))
                };
                if changed {
                    this.settings_changed(cx);
                }
            })
            .detach();
        }
        // 自定义样式/转换器路径等导出配置：已上屏即标脏并纳入自动存档（P1-04）。
        for field in [
            &view.export.custom_size,
            &view.export.custom_line,
            &view.export.custom_margin,
            &view.export.custom_indent,
            &view.export.custom_spacing,
            &view.export.custom_font,
            &view.export.converter_field,
        ] {
            cx.observe(field, |this, field, cx| {
                if field.read(cx).composing() {
                    return;
                }
                this.settings_changed(cx);
            })
            .detach();
        }
        // 查找词变化（已上屏、非组字）立即作废旧命中数与命中清单，
        // 避免「张三 500 处」改成「李四」后仍显示旧结果。
        cx.observe(&view.search_field, |this, field, cx| {
            let f = field.read(cx);
            if f.composing() {
                return;
            }
            let value = f.value().trim().to_owned();
            if value != this.search.last_text {
                this.search.last_text = value;
                this.invalidate_search();
                cx.notify();
            }
        })
        .detach();
        cx.observe(&view.chapter_filter.search, |this, field, cx| {
            let f = field.read(cx);
            if f.composing() {
                return;
            }
            let value = f.value().trim().to_owned();
            if value != this.chapter_filter.text {
                this.chapter_filter.text = value;
                cx.notify();
            }
        })
        .detach();
        cx.observe(&view.rule_editor.search, |this, field, cx| {
            let f = field.read(cx);
            if f.composing() {
                return;
            }
            let value = f.value().trim().to_owned();
            if value != this.rule_editor.search_text {
                this.rule_editor.search_text = value;
                this.rule_page = 0;
                cx.notify();
            }
        })
        .detach();
        // macOS 的退出应用不保证先请求关闭窗口；退出回调已不可取消。
        cx.on_app_quit(|this, cx| {
            if let Err(e) = this.flush_recovery(cx) {
                eprintln!("退出时写入恢复存档失败：{e}");
            }
            std::future::ready(())
        })
        .detach();
        if !view.project.recoveries.is_empty() {
            view.status = "发现自动保存的项目，请在「项目」页选择恢复".into();
        }
        if let Some(path) = std::env::args_os().nth(1) {
            view.open(path.into(), cx);
        }
        view
    }
    /// 用户显式指定的转换器路径；留空时由核心自动探测。
    pub(crate) fn converter_path(&self, cx: &App) -> Option<PathBuf> {
        let raw = self.export.converter_field.read(cx).value().trim();
        (!raw.is_empty()).then(|| PathBuf::from(raw))
    }
    pub(crate) fn converter_status(&self, cx: &App) -> String {
        match self.converter_path(cx) {
            Some(p) => match core::kindle::calibre::locate(Some(&p)) {
                Some(found) => format!("已指定 Calibre：{}", found.display()),
                None => format!("指定的 Calibre 路径不存在：{}", p.display()),
            },
            None => match core::kindle::calibre::locate(None) {
                Some(found) => format!("自动找到 Calibre：{}", found.display()),
                None => "未找到 Calibre；MOBI/AZW3 需安装 Calibre 或点「选择程序」".into(),
            },
        }
    }
    /// 并发门控：由通用任务状态派生（报告 §2.6）。
    fn busy(&self) -> bool {
        self.task.is_busy()
    }
    /// 批处理运行中（含取消中）：由统一任务状态派生，不再单独维护标志。
    pub(crate) fn batch_running(&self) -> bool {
        matches!(
            self.task,
            TaskState::Running { batch: true, .. } | TaskState::Cancelling
        )
    }
    pub(crate) fn batch_cancelling(&self) -> bool {
        matches!(self.task, TaskState::Cancelling)
    }
    /// 批处理阶段表达（报告 §2.6）：空闲/运行中/取消中/已完成/部分成功/已中断。
    pub(crate) fn batch_phase(&self) -> &'static str {
        if self.batch_cancelling() {
            "取消中"
        } else if self.batch_running() {
            "运行中"
        } else if !self.batch.reports.is_empty() {
            if !self.batch.finished {
                "已中断"
            } else if self.batch.reports.iter().any(|r| !r.ok) {
                "部分成功"
            } else {
                "已完成"
            }
        } else {
            "空闲"
        }
    }
    /// 任务详情（报告 §2.6/§7.3）：标签/进度/当前文件/已耗时、取消中、
    /// 部分成功与失败原因，供状态栏展示。
    fn task_detail(&self) -> Option<String> {
        self.task.detail()
    }
    fn idle(&self) -> bool {
        !self.busy()
            && !self.edit_mode
            && self.preview.is_none()
            && self.rerun_prompt.is_none()
            && self.export.check.is_none()
    }
    fn active(&self) -> Option<&OwnedBook> {
        if let Some(p) = &self.preview {
            if !self.show_original {
                return Some(&p.next);
            }
        }
        self.loaded.as_ref().map(|l| l.doc.book())
    }
    /// 目录树可见项（书章节下标）：折叠的卷隐藏其下属章/节，直到下一个卷。
    /// 目录搜索/告警过滤激活时改为平铺命中项（不受折叠影响）。
    fn visible(&self) -> Vec<usize> {
        let Some(book) = self.active() else {
            return Vec::new();
        };
        if !self.chapter_filter.text.is_empty() || self.chapter_filter.flagged_only {
            let q = self.chapter_filter.text.to_lowercase();
            let num = self.chapter_filter.text.parse::<usize>().ok();
            return book
                .chapters
                .iter()
                .enumerate()
                .filter(|(i, c)| {
                    let text_ok =
                        q.is_empty() || c.title.to_lowercase().contains(&q) || num == Some(i + 1);
                    let flag_ok = !self.chapter_filter.flagged_only || self.flagged.contains(i);
                    text_ok && flag_ok
                })
                .map(|(i, _)| i)
                .collect();
        }
        let mut out = Vec::new();
        let mut hiding = false;
        for (i, c) in book.chapters.iter().enumerate() {
            if c.level == 0 {
                hiding = self.collapsed.contains(&c.id);
                out.push(i);
            } else if !hiding {
                out.push(i);
            }
        }
        out
    }
    /// 编辑态切章/保存前提交当前章草稿（一次正文事务，可撤销）。
    /// 组字中或提交失败返回 false；正文有变化时作废旧查找结果（NG-002）。
    fn commit_draft(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.edit_mode {
            return true;
        }
        if self.editor.read(cx).composing() {
            self.report("请先确认输入法组字", cx);
            return false;
        }
        let body = text::normalize_to_lf(self.editor.read(cx).value());
        let chapter_title = self
            .active()
            .and_then(|b| b.chapters.get(self.selected))
            .map(|c| c.title.clone())
            .unwrap_or_default();
        let chapter_no = self.selected + 1;
        let Some(l) = &mut self.loaded else {
            return false;
        };
        match l.doc.replace_body(self.selected, &body) {
            Ok(changed) => {
                self.edit_mode = false;
                self.discard_draft_confirm = false;
                self.draft.clear();
                self.project.dirty = true;
                if changed {
                    self.invalidate_search();
                    // NG-042：正文位置相关的分析结果一并失效（审核/审阅词命中/
                    // 字符坐标），避免编辑后沿用旧坐标误改正文。
                    self.audit.clear_results();
                    self.audit_focus = None;
                    self.processing.term_hits.clear();
                    self.processing.term_hit_page = 0;
                    // NG-153（四轮）：审阅命中计数一并失效——与完整 refresh 路径
                    // 同口径（旧实现只清列表不清计数，规则面板仍显示旧命中数）。
                    self.processing.review_count = None;
                    // NG-121（二轮）：阅读选区/锚点同样绑定旧坐标——正文缩短后
                    // 行内偏移可能越界（GPUI 高亮断言崩溃路径），提交时一并清理。
                    self.read_anchor = None;
                    self.read_sel = None;
                    self.read_sel_revision = None;
                    self.read_selecting = false;
                    // NG-137（三轮）：正文提交后统计/告警/目录过滤同步刷新——
                    // 字数、空章告警不得沿用旧值（快照保存/切章提交同一入口）。
                    self.refresh_stats(cx);
                    // 手工编辑入处理历史（Phase 2：完整记录手工编辑）。
                    self.record_processing(
                        "手工编辑",
                        &format!("第 {chapter_no} 章「{chapter_title}」正文修改"),
                    );
                }
                self.save_recovery(cx);
                true
            }
            Err(e) => {
                self.report(e.to_string(), cx);
                false
            }
        }
    }
    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.edit_mode {
            // 切章自动保存当前章草稿（一次正文事务，可撤销）；组字中拒绝切章。
            if !self.commit_draft(cx) {
                return;
            }
            self.report("已自动保存草稿并切章", cx);
        }
        let n = self.active().map_or(0, |b| b.chapters.len());
        let target = i.min(n.saturating_sub(1));
        // 同章重选（含 refresh 回选）保留阅读位置与滚动（P1-04）。
        let keep_view = target == self.selected;
        self.selected = target;
        if !keep_view {
            self.reading_page = 0;
            self.read_anchor = None;
            self.read_sel = None;
            self.read_selecting = false;
            self.content_scroll = gpui::ScrollHandle::new();
            self.pending_search_scroll = None;
            self.audit_focus = None;
            // 「仅当前章」的命中绑定旧章：切章即作废，与查询范围同步（报告 §6.1）。
            if self.search.current_only && !self.search.matches.is_empty() {
                self.invalidate_search();
            }
        }
        // 单选导航（含告警跳转）同步多选集合，避免「删除选中」仍指向旧章节。
        self.selected_set = std::iter::once(self.selected).collect();
        // 选中项若被折叠的卷隐藏（如告警跳转），展开其所属卷（按稳定 ID）。
        let expand_vol = self.active().and_then(|book| {
            if book
                .chapters
                .get(self.selected)
                .is_some_and(|c| c.level > 0)
            {
                (0..self.selected)
                    .rev()
                    .find(|&j| book.chapters[j].level == 0)
                    .map(|j| book.chapters[j].id)
            } else {
                None
            }
        });
        if let Some(id) = expand_vol {
            self.collapsed.remove(&id);
        }
        let visible = self.visible();
        if let Some(pos) = visible.iter().position(|&x| x == self.selected) {
            self.chapter_scroll
                .scroll_to_item(pos, ScrollStrategy::Center);
        }
        cx.notify();
    }
    /// 阅读区跳到第 line 行（0 基逻辑行）：先按行高近似落地，渲染后再按真实
    /// 行边界精确校正（软换行长段落不再估偏，报告 §6.1 查找精准滚动）。
    pub(crate) fn scroll_reading_to_line(&mut self, line: usize) {
        self.reading_page = line / READING_PAGE_LINES;
        let in_page = line % READING_PAGE_LINES;
        // 负 offset 表示向下滚动；留 120px 上文。
        let y = px(64. + 28. * in_page as f32 - 120.).max(px(0.));
        self.content_scroll.set_offset(gpui::point(px(0.), -y));
        let total_lines = self
            .active()
            .and_then(|b| b.chapters.get(self.selected))
            .map_or(0, |c| c.body.split_inclusive('\n').count());
        let pages = total_lines.div_ceil(READING_PAGE_LINES);
        // 直接子项：0=章标题栏，其后可能有分页器，再后是逐行元素。
        self.pending_search_scroll = Some(1 + usize::from(pages > 1) + in_page);
    }
    /// 窗口坐标 → 阅读区 (绝对逻辑行, 行内字节偏移)；按真实行边界与软换行
    ///  shaping 命中，支持任意字符选取（报告 §6.1）。越界时钳到首/末行。
    /// NG-121（二轮）：登记当前阅读选区所属的视图版本
    /// （文档会话, 文档修订, 原书视图, 预览存在）。refresh 据此判断选区是否
    /// 仍有效——无操作刷新不再吞选区；换书/修订漂移/视图切换即失效。
    /// NG-150（四轮）：高亮端点分段消解（纯函数，可单测）——把所有区间端点
    /// 排序去重形成小区间，每个小区间取覆盖它的最高优先级样式。与按起点
    /// 贪心裁剪的区别：阅读选区落在查找范围内时，选区段保留自己的样式，
    /// 查找范围被切分为前后两段（0..3 查找、3..6 选区、6..12 查找）。
    /// NG-165（五轮）：扫描线消解，O(n log n)（区间已按起点有序时接近 O(n)）。
    /// 事件（位置, 起点/终点, 优先级, 样式索引）按位置排序；维护当前活动区间的
    /// 最高优先级样式，逐小区间输出。替代端点分段×全表扫描的 O(n²)——
    /// 单行 8,000 个查找命中时旧实现单次消解 88 ms（超过完整帧预算）。
    pub(crate) fn resolve_highlights(
        tagged: Vec<(std::ops::Range<usize>, u8, gpui::HighlightStyle)>,
    ) -> Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> {
        if tagged.len() <= 1 {
            // 快速路径：0/1 个区间直接返回。
            return tagged.into_iter().map(|(r, _, s)| (r, s)).collect();
        }
        // 事件表：(位置, 是否起点, 优先级, 区间序)。区间样式按序存表。
        let styles: Vec<gpui::HighlightStyle> = tagged.iter().map(|(_, _, s)| *s).collect();
        let mut events: Vec<(usize, bool, u8, usize)> = Vec::with_capacity(tagged.len() * 2);
        for (idx, (r, p, _)) in tagged.iter().enumerate() {
            events.push((r.start, true, *p, idx));
            events.push((r.end, false, *p, idx));
        }
        // 排序键：位置 → 起点事件先于终点事件（零长区间不产生独立段；
        // 同位置的终点先处理可让紧邻区间正确衔接）。
        events.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut out: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> = Vec::new();
        // 活动区间：优先级 → 计数（多重），最高优先级样式索引。
        let mut active: std::collections::BTreeMap<u8, (usize, usize)> =
            std::collections::BTreeMap::new(); // (计数, 样式表索引)
        let mut pos = events[0].0;
        let mut last_style: Option<(u8, usize)> = None;
        for (e, is_start, p, idx) in events {
            if e > pos {
                // 输出 [pos, e) 段的当前最高优先级样式（与上段相同则延长）。
                if let Some((&top, _)) = active.iter().next_back() {
                    let style_idx = active[&top].1;
                    match &last_style {
                        Some((lp, lidx)) if *lp == top && *lidx == style_idx => {
                            // 与上一段同样式同来源：延长上一段。
                            if let Some(last) = out.last_mut() {
                                last.0.end = e;
                            }
                        }
                        _ => {
                            out.push((pos..e, styles[style_idx]));
                            last_style = Some((top, style_idx));
                        }
                    }
                } else {
                    last_style = None;
                }
                pos = e;
            }
            let entry = active.entry(p).or_insert((0, idx));
            if is_start {
                entry.0 += 1;
                // 同优先级多个区间：保留首个样式（先注册）。
                if entry.0 == 1 {
                    entry.1 = idx;
                }
            } else {
                entry.0 -= 1;
                if entry.0 == 0 {
                    active.remove(&p);
                }
            }
        }
        out
    }

    fn stamp_read_selection(&mut self) {
        self.read_sel_revision = self.loaded.as_ref().map(|l| {
            (
                self.document_session,
                l.doc.revision(),
                self.show_original,
                self.preview.is_some(),
                // NG-151（四轮）：预览正文修订计入版本键。
                self.preview_rev,
            )
        });
    }

    /// NG-121（二轮）：阅读选区是否仍属于当前视图版本
    /// （会话/修订漂移/视图切换即失效）。
    fn read_selection_current(&self) -> bool {
        let view = self.loaded.as_ref().map(|l| {
            (
                self.document_session,
                l.doc.revision(),
                self.show_original,
                self.preview.is_some(),
                // NG-151（四轮）：预览正文修订计入版本键。
                self.preview_rev,
            )
        });
        self.read_sel.is_some() && self.read_sel_revision == view
    }

    fn read_position_at(
        &self,
        pos: gpui::Point<gpui::Pixels>,
        window: &mut Window,
    ) -> Option<(usize, usize)> {
        let c = self.active()?.chapters.get(self.selected)?;
        let total_lines = c.body.split_inclusive('\n').count();
        let pages = total_lines.div_ceil(READING_PAGE_LINES);
        let skip = self.reading_page.min(pages.saturating_sub(1)) * READING_PAGE_LINES;
        let header = 1 + usize::from(pages > 1);
        let offset = self.content_scroll.offset();
        let lines: Vec<&str> = c
            .body
            .split_inclusive('\n')
            .skip(skip)
            .take(READING_PAGE_LINES)
            .collect();
        let mut found = None;
        for (li, _) in lines.iter().enumerate() {
            let b = self.content_scroll.bounds_for_item(header + li)?;
            if pos.y < b.bottom() + offset.y || li == lines.len() - 1 {
                found = Some((li, b));
                break;
            }
        }
        let (li, b) = found?;
        let line = lines[li].trim_end_matches('\n');
        if line.is_empty() {
            return Some((skip + li, 0));
        }
        let local = gpui::point(
            pos.x - b.left() - offset.x,
            (pos.y - b.top() - offset.y).max(px(0.)),
        );
        let run = TextRun {
            len: line.len(),
            font: font(UI_FONT),
            color: rgb(0x29332f).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_text(line.into(), px(15.), &[run], Some(b.size.width), None)
            .ok()?;
        let wl = shaped.first()?;
        let byte = wl
            .closest_index_for_position(local, px(28.))
            .unwrap_or_else(|e| e);
        Some((skip + li, byte.min(line.len())))
    }
    fn report(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.status = msg.into();
        cx.notify();
    }
    /// 目录点击：单击单选；Cmd/Ctrl（按平台）切换多选成员；Shift 按可见顺序选范围。
    fn select_with(&mut self, i: usize, mods: gpui::Modifiers, cx: &mut Context<Self>) {
        // 编辑态也允许目录导航：select 会先自动提交草稿（NG-011）。
        let anchor = self.selected;
        if mods.shift {
            let visible = self.visible();
            let a = visible.iter().position(|&x| x == anchor);
            let b = visible.iter().position(|&x| x == i);
            let set = match (a, b) {
                (Some(a), Some(b)) => {
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    visible[lo..=hi].iter().copied().collect()
                }
                _ => std::iter::once(i).collect(),
            };
            self.select(i, cx);
            self.selected_set = set;
        } else if multi_select_mod(mods) {
            // 在既有多选集合上切换成员；select 的单选重置不影响其余成员。
            let mut set = std::mem::take(&mut self.selected_set);
            self.select(i, cx);
            if !set.remove(&i) {
                set.insert(i);
            }
            self.selected_set = set;
        } else {
            self.select(i, cx);
        }
        cx.notify();
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        // 只同步已提交的元数据。预览的简繁转换不能反向写入正式文档。
        if let Some(l) = &self.loaded {
            let doc = l.doc.book();
            self.title_field
                .update(cx, |f, cx| f.sync_value(&doc.title, cx));
            self.author_field.update(cx, |f, cx| {
                f.sync_value(doc.author.as_deref().unwrap_or_default(), cx)
            });
        }
        self.issue_page = 0;
        self.invalidate_search();
        self.processing.review_count = None;
        self.processing.term_hits.clear();
        self.processing.term_hit_page = 0;
        self.audit.clear_results();
        self.audit_focus = None;
        // 文档变化后章节下标可能位移，清空多选避免误删；阅读区选区绑定视图
        // 版本（NG-121）：无操作 refresh（统计/分页刷新）不再吞选区，
        // 换书（会话变化）、修订漂移或原书/预览视图切换才失效。
        self.selected_set.clear();
        let read_sel_view = self.loaded.as_ref().map(|l| {
            (
                self.document_session,
                l.doc.revision(),
                self.show_original,
                self.preview.is_some(),
                // NG-151（四轮）：预览正文修订计入版本键。
                self.preview_rev,
            )
        });
        if self.read_sel_revision != read_sel_view {
            self.read_anchor = None;
            self.read_sel = None;
            self.read_sel_revision = None;
        }
        // 全书统计扫描移入后台：序号守卫丢弃过期结果，不置 busy，
        // 导航/编辑不被 O(全书字符) 的统计阻塞。标题/作者字段已在上面同步。
        // NG-137（三轮）：统计刷新抽为 refresh_stats——refresh 与 commit_draft
        // 共用（正文提交后字数/告警/目录过滤同步更新）。
        self.refresh_stats(cx);
        self.select(self.selected, cx);
    }

    /// NG-137（三轮）：全书统计后台刷新（序号守卫丢弃过期结果）。
    fn refresh_stats(&mut self, cx: &mut Context<Self>) {
        // 先取共享快照（已确认书稿为 O(1) Arc；预览书稿才克隆）。
        let snapshot: std::sync::Arc<OwnedBook> = match &self.preview {
            Some(p) if !self.show_original => p.next.clone(),
            _ => match &self.loaded {
                Some(l) => l.doc.snapshot(),
                None => return,
            },
        };
        self.stats_sequence += 1;
        let seq = self.stats_sequence;
        let task = cx
            .background_executor()
            .spawn(async move { workflow::compute_stats(&snapshot) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |v, cx| {
                if v.stats_sequence == seq {
                    v.issues = result.issues;
                    v.chapter_chars = result.chapter_chars;
                    v.flagged = result.flagged;
                    v.stats = result.stats;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 所有长操作在后台执行。工作期间隐藏可变操作，保持调用快照和原文的对应关系。
    fn work<T: Send + 'static>(
        &mut self,
        label: &str,
        cx: &mut Context<Self>,
        job: impl FnOnce() -> core::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.busy() {
            return;
        }
        self.task = TaskState::running(label, None, false);
        self.report(label, cx);
        let task = cx.background_executor().spawn(async move { job() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(value) => {
                        this.task = TaskState::Completed;
                        done(this, value, cx);
                    }
                    Err(e) => {
                        this.task = TaskState::Failed(e.to_string());
                        // 失败也入处理历史（报告 Phase 2：完整记录失败）。
                        this.record_processing("任务失败", &e.to_string());
                        this.restore_audit_plan(cx);
                        this.report(e.to_string(), cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// 把平台「打开方式」投递的 URL/路径转成本地路径：剥离 file://  scheme 与主机，
/// 百分号解码；非 URL 直接当路径。仅接受 .txt/.ngproj 由调用方校验。
fn url_to_path(raw: &str) -> Option<PathBuf> {
    let s = raw.trim();
    let path_str = if let Some(rest) = s.strip_prefix("file://") {
        // file:///path 或 file://localhost/path
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        rest.to_owned()
    } else if s.contains("://") {
        return None; // 非 file scheme 不支持
    } else {
        s.to_owned()
    };
    let decoded = percent_decode(&path_str);
    if decoded.is_empty() {
        None
    } else {
        Some(PathBuf::from(decoded))
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn action(
    cx: &Context<AppView>,
    label: &'static str,
    enabled: bool,
    f: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> impl IntoElement {
    let f = std::sync::Arc::new(f);
    let key_f = f.clone();
    let b = div()
        .id(label)
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded_md()
        .border_2()
        .border_color(rgb(if enabled { ACCENT } else { 0xb8c2bd }))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(0xffffff))
        .bg(rgb(if enabled { ACCENT } else { 0x82938c }))
        .child(label);
    if enabled {
        b.cursor_pointer()
            .hover(|s| s.bg(rgb(ACCENT_HOVER)).border_color(rgb(ACCENT_HOVER)))
            .focusable()
            .focus_visible(|s| s.border_color(rgb(0x8a5a14)))
            .on_key_down(cx.listener(move |v, event, _, cx| {
                if activates(event) {
                    key_f(v, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |v, _, _, cx| f(v, cx)))
    } else {
        b
    }
}

fn secondary_action(
    cx: &Context<AppView>,
    label: &'static str,
    enabled: bool,
    f: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> impl IntoElement {
    let f = std::sync::Arc::new(f);
    let key_f = f.clone();
    let b = div()
        .id(label)
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded_md()
        .border_2()
        .border_color(rgb(if enabled { BORDER } else { 0xe9eeeb }))
        .bg(rgb(if enabled { SURFACE } else { CANVAS }))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if enabled { TEXT } else { 0x84908a }))
        .child(label);
    if enabled {
        b.cursor_pointer()
            .hover(|s| s.bg(rgb(0xf0f4f2)).border_color(rgb(0xb9c9c2)))
            .focusable()
            .focus_visible(|s| s.border_color(rgb(0x8a5a14)))
            .on_key_down(cx.listener(move |v, event, _, cx| {
                if activates(event) {
                    key_f(v, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |v, _, _, cx| f(v, cx)))
    } else {
        b
    }
}

fn brand_mark(size: f32) -> gpui::Img {
    static IMAGE: std::sync::OnceLock<std::sync::Arc<gpui::RenderImage>> =
        std::sync::OnceLock::new();
    let image = IMAGE
        .get_or_init(|| {
            gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../resources/novel-genius-ui.png").to_vec(),
            )
            .to_image_data(gpui::SvgRenderer::new(std::sync::Arc::new(())))
            .expect("embedded brand mark must be a valid PNG")
        })
        .clone();
    gpui::img(image).w(px(size)).h(px(size)).flex_shrink_0()
}

fn activates(event: &gpui::KeyDownEvent) -> bool {
    !event.is_held
        && !event.keystroke.modifiers.modified()
        && matches!(event.keystroke.key.as_str(), "enter" | "space")
}

/// 章节多选的切换修饰键：macOS 用 Cmd（platform），Windows/Linux 用 Ctrl。
fn multi_select_mod(mods: gpui::Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        mods.platform
    } else {
        mods.control
    }
}

/// 多选提示文案随平台切换。
fn multi_select_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd 点击切换多选，Shift 点击选范围"
    } else {
        "Ctrl 点击切换多选，Shift 点击选范围"
    }
}

#[cfg(test)]
mod ui_tests {
    #[test]
    fn activation_keys_require_an_unmodified_initial_key_press() {
        let event = |source: &'static str, is_held| gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(source).expect("valid keystroke"),
            is_held,
            prefer_character_input: false,
        };
        for source in ["enter", "space"] {
            assert!(super::activates(&event(source, false)));
            assert!(!super::activates(&event(source, true)));
        }
        for source in ["a", "shift-enter", "ctrl-enter", "alt-space"] {
            assert!(!super::activates(&event(source, false)));
        }
    }

    #[test]
    fn task_state_reports_busy_and_detail() {
        use super::TaskState;
        assert!(TaskState::Idle.detail().is_none());
        assert!(TaskState::Completed.detail().is_none());
        assert!(!TaskState::Idle.is_busy());
        assert!(!TaskState::Completed.is_busy());
        let running = TaskState::running("按当前方案整理中…", None, false);
        assert!(running.is_busy());
        assert!(running.detail().unwrap().starts_with("按当前方案整理中…"));
        let with_progress = TaskState::running("批处理", Some((2, 5)), true);
        assert!(with_progress.detail().unwrap().starts_with("批处理 · 2/5"));
        // 当前文件与已耗时随状态栏文本展示（报告 §7.3）。
        let mut with_file = TaskState::running("批处理", Some((2, 5)), true);
        if let TaskState::Running { file, .. } = &mut with_file {
            *file = "a.txt".into();
        }
        let d = with_file.detail().unwrap();
        assert!(d.contains("a.txt") && d.contains("已耗时"), "{d}");
        // 取消中与失败都应阻止并发启动，并给出可读状态。
        let cancelling = TaskState::Cancelling;
        assert!(cancelling.is_busy());
        assert_eq!(cancelling.detail().as_deref(), Some("取消中…"));
        let partial = TaskState::PartialSuccess("3 本失败".into());
        assert!(!partial.is_busy());
        assert_eq!(partial.detail().as_deref(), Some("部分成功：3 本失败"));
        let failed = TaskState::Failed("磁盘已满".into());
        assert!(!failed.is_busy());
        assert_eq!(failed.detail().as_deref(), Some("失败：磁盘已满"));
    }
}

impl AppView {
    fn set_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.panel = panel;
        cx.notify();
        cx.stop_propagation();
    }

    fn key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        let command = if cfg!(target_os = "macos") {
            modifiers.platform && !modifiers.control
        } else {
            modifiers.control && !modifiers.platform
        };
        let key = event.keystroke.key.as_str();
        if event.is_held || modifiers.function {
            return;
        }
        // 无修饰键（或仅 Shift）的全局快捷键。
        if !command && !modifiers.alt {
            let search_focused = self
                .search_field
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
            // NG-164（五轮）：Escape 让路判断覆盖**实际聚焦的查找/替换框**——
            // 旧实现只查查找框：替换框聚焦且有选区/组字时全局 Escape 仍抢先
            // 清除查找结果，输入框选区未收起（组字/选区 > 工作区全局操作）。
            let replace_focused = self
                .replace_field
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
            let field_holds_escape = (search_focused || replace_focused)
                && ((search_focused
                    && (self.search_field.read(cx).composing()
                        || self.search_field.read(cx).has_selection()))
                    || (replace_focused
                        && (self.replace_field.read(cx).composing()
                            || self.replace_field.read(cx).has_selection())));
            let handled = match (key, modifiers.shift) {
                ("f3", false) if self.edit_mode || !self.search.matches.is_empty() => {
                    // NG-032：编辑中按 F3 先提交草稿再重新查找定位（find 内部
                    // 经 select 落草稿并按最新正文重查）；非编辑态循环下一处。
                    if self.edit_mode {
                        self.find(cx);
                    } else {
                        self.next_match(cx);
                    }
                    true
                }
                ("f3", true) if self.edit_mode || !self.search.matches.is_empty() => {
                    if self.edit_mode {
                        self.find(cx);
                    } else {
                        self.prev_match(cx);
                    }
                    true
                }
                // NG-138（三轮）：输入法组字优先——Escape 先交给聚焦输入框取消
                // 组字，不清除查找结果/确认状态（组字中不处理全局 Escape）。
                // NG-149（四轮）：聚焦查找框**有实际选区**时同样让路——第一
                // 次 Escape 收起选区（Field 冒泡处理），第二次才清除查找/确认。
                ("escape", _) if !field_holds_escape && self.rerun_prompt.is_some() => {
                    self.cancel_rerun(cx);
                    true
                }
                ("escape", _)
                    if !field_holds_escape
                        && !self.search.matches.is_empty()
                        && !self.edit_mode =>
                {
                    self.invalidate_search();
                    cx.notify();
                    true
                }
                // 查找框内 Enter 执行查找（组字中 Enter 交给输入法）。
                ("enter", false)
                    if search_focused
                        && self.idle()
                        && self.loaded.is_some()
                        && !self.search_field.read(cx).composing() =>
                {
                    self.find(cx);
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
            }
            return;
        }
        // Alt+↑/↓：上一章 / 下一章。编辑态同样可用（先自动提交草稿，NG-011）。
        if modifiers.alt && !command {
            let nav_ok = (self.idle() || (self.edit_mode && !self.busy())) && self.loaded.is_some();
            let handled = match key {
                "up" if nav_ok => {
                    self.select(self.selected.saturating_sub(1), cx);
                    true
                }
                "down" if nav_ok => {
                    let n = self.active().map_or(0, |b| b.chapters.len());
                    self.select((self.selected + 1).min(n.saturating_sub(1)), cx);
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
            }
            return;
        }
        if !command || modifiers.alt {
            return;
        }
        let handled = match (key, modifiers.shift) {
            ("o", false) if self.idle() => {
                self.open_dialog(cx);
                true
            }
            // Cmd/Ctrl+C 复制阅读区选区（非编辑态且有选取时）。
            ("c", false) if !self.edit_mode && self.read_sel.is_some_and(|(s, e)| s != e) => {
                self.copy_read_selection(cx);
                true
            }
            // 编辑态 Cmd+S：先提交当前章草稿再保存项目（NG-011）。
            ("s", false)
                if (self.idle() || (self.edit_mode && !self.busy())) && self.loaded.is_some() =>
            {
                if self.commit_draft(cx) {
                    self.save_project(cx);
                }
                true
            }
            ("s", true)
                if (self.idle() || (self.edit_mode && !self.busy())) && self.loaded.is_some() =>
            {
                if self.commit_draft(cx) {
                    self.save_project_as(cx);
                }
                true
            }
            // 工作区撤销/重做（非编辑态）：编辑态 Cmd+Z 归章内编辑器，
            // 输入框聚焦时归 Field 本地撤销，三层互不冲突（报告 §6.1）。
            ("z", false) if !self.edit_mode && self.idle() && self.loaded.is_some() => {
                self.undo_edit(cx);
                true
            }
            ("z", true) if !self.edit_mode && self.idle() && self.loaded.is_some() => {
                self.redo_edit(cx);
                true
            }
            ("f", false) if self.loaded.is_some() && self.idle() => {
                self.panel = Panel::Proof;
                window.focus(&self.search_field.read(cx).focus_handle(cx), cx);
                cx.notify();
                true
            }
            ("g", false) if self.loaded.is_some() && self.idle() => {
                // 简洁模式下目录页不可达：退出简洁模式并说明原因（NG-011）。
                if self.simple_mode {
                    self.simple_mode = false;
                    self.report("已切换到完整模式以使用目录跳转", cx);
                }
                self.panel = Panel::Chapters;
                window.focus(&self.chapter_filter.search.read(cx).focus_handle(cx), cx);
                cx.notify();
                true
            }
            // Cmd/Ctrl+Shift+H 聚焦替换框（macOS 的 Cmd+H 被系统「隐藏」占用）。
            ("h", true) if self.loaded.is_some() && self.idle() => {
                self.panel = Panel::Proof;
                window.focus(&self.replace_field.read(cx).focus_handle(cx), cx);
                cx.notify();
                true
            }
            ("enter", false) if self.idle() && self.loaded.is_some() => {
                self.auto_organize(cx);
                true
            }
            ("enter", true) if self.idle() && self.loaded.is_some() => {
                self.auto_export(cx);
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    fn tools(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let base = div()
            .w(px(340.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .gap_3()
            .p_4()
            .bg(rgb(0xffffff))
            .border_l_1()
            .border_color(rgb(BORDER))
            .text_size(px(13.));
        if self.busy() {
            if self.batch_running() {
                return base.child(self.batch_panel(cx));
            }
            return base
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("正在处理"),
                )
                .child(div().text_color(rgb(MUTED)).child("请稍候…"));
        }
        if self.edit_mode {
            return base
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("章内编辑"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(MUTED))
                        .child("章内撤销仅操作草稿，完成后全章记为一次修改。"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(action(cx, "完成编辑", true, Self::finish_edit))
                        .child(secondary_action(
                            cx,
                            "替换选区",
                            true,
                            Self::replace_selection,
                        ))
                        .child(secondary_action(
                            cx,
                            "在光标处拆章",
                            true,
                            Self::split_at_caret,
                        ))
                        .child(secondary_action(
                            cx,
                            if self.discard_draft_confirm {
                                "确认放弃"
                            } else {
                                "放弃草稿"
                            },
                            true,
                            Self::cancel_edit,
                        )),
                );
        }
        if self.rerun_prompt.is_some() {
            return base.child(self.rerun_panel(cx));
        }
        if let Some(check) = &self.export.check {
            return base.child(self.export_check_panel(check, cx));
        }
        if self.preview.is_some() {
            return base.child(self.preview_panel(cx));
        }
        if self.wizard_active {
            return base.child(self.wizard_panel(cx));
        }
        // 简洁模式下专业面板不可达，标签高亮回落到校对页。
        let panel = if self.simple_mode
            && !matches!(
                self.panel,
                Panel::Proof | Panel::Book | Panel::Export | Panel::Project
            ) {
            Panel::Proof
        } else {
            self.panel
        };
        base.child(
            div()
                .flex_shrink_0()
                .pb_3()
                .border_b_1()
                .border_color(rgb(BORDER))
                .child(
                    div().grid().grid_cols(4).gap_2().children(
                        Panel::ALL
                            .into_iter()
                            .filter(|p| {
                                !self.simple_mode
                                    || matches!(
                                        p,
                                        Panel::Proof | Panel::Book | Panel::Export | Panel::Project
                                    )
                            })
                            .map(|p| {
                                let active = p == panel;
                                div()
                                    .id(p.label())
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(if active { 0xbad2c8 } else { 0xe5eae7 }))
                                    .bg(rgb(if active { SELECTED } else { SURFACE }))
                                    .text_size(px(12.))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(if active { ACCENT } else { MUTED }))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(0xf0f4f2)))
                                    .focusable()
                                    .focus_visible(|s| s.border_color(rgb(0x8a5a14)))
                                    .on_key_down(cx.listener(move |v, event, _, cx| {
                                        if activates(event) {
                                            v.set_panel(p, cx);
                                        }
                                    }))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.set_panel(p, cx);
                                    }))
                                    .child(p.label())
                            }),
                    ),
                ),
        )
        .child(self.render_panel(cx))
    }
    fn chapters(&self, cx: &mut Context<Self>) -> gpui::Div {
        let total = self.active().map_or(0, |b| b.chapters.len());
        let count = self.visible().len();
        div()
            .w(px(232.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(rgb(0xffffff))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .h(px(60.))
                    .px_4()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("章节目录"),
                    )
                    .child(
                        div()
                            .min_w(px(28.))
                            .h(px(22.))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(rgb(CANVAS))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(total.to_string()),
                    ),
            )
            .child(
                uniform_list(
                    "chapters",
                    count,
                    cx.processor(|view, range: std::ops::Range<usize>, _, cx| {
                        let mut rows = Vec::new();
                        let visible = view.visible();
                        if let Some(book) = view.active() {
                            for r in range {
                                let Some(&i) = visible.get(r) else {
                                    continue;
                                };
                                let Some(c) = book.chapters.get(i) else {
                                    continue;
                                };
                                let changed =
                                    view.preview.as_ref().is_some_and(|p| p.changed_at(i));
                                let flagged = view.flagged.contains(&i);
                                let chars = view.chapter_chars.get(i).copied().unwrap_or(0);
                                // 编辑态仍可点击切章（自动提交草稿）；
                                // 拖拽重排等结构操作在编辑态锁定（NG-011）。
                                let locked = view.busy();
                                let edit_locked = view.edit_mode || locked;
                                let mut row = div()
                                    .id(("chapter", i))
                                    .h(px(30.))
                                    .w_full()
                                    .px_2()
                                    .pl(px(7. + 12. * f32::from(c.level)))
                                    .pr_2()
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(if i == view.selected {
                                        SELECTED
                                    } else if view.selected_set.contains(&i) {
                                        0xf0f5f2
                                    } else {
                                        SURFACE
                                    }))
                                    .text_color(rgb(if changed { 0x8d5416 } else { TEXT }))
                                    .text_size(px(13.));
                                // 卷行带折叠标记；点击标记折叠/展开下属章/节（阻止冒泡到选中）。
                                if c.level == 0 && !locked {
                                    let collapsed = view.collapsed.contains(&c.id);
                                    let cid = c.id;
                                    row = row.child(
                                        div()
                                            .id(("collapse", i))
                                            .flex_shrink_0()
                                            .mr_1()
                                            .cursor_pointer()
                                            .child(if collapsed { "▸" } else { "▾" })
                                            .on_click(cx.listener(move |v, _, _, cx| {
                                                if !v.collapsed.remove(&cid) {
                                                    v.collapsed.insert(cid);
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            })),
                                    );
                                }
                                row = row
                                    .child(div().truncate().flex_1().min_w_0().child(format!(
                                        "{}{}{}",
                                        if changed { "● " } else { "" },
                                        if flagged { "⚑ " } else { "" },
                                        c.title
                                    )))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .pl_2()
                                            .text_size(px(11.))
                                            .text_color(rgb(0x6a7871))
                                            .child(format!("{chars}")),
                                    );
                                rows.push(if locked {
                                    row
                                } else {
                                    let mut clickable = row.cursor_pointer().on_click(cx.listener(
                                        move |v, ev: &gpui::ClickEvent, _, cx| {
                                            v.select_with(i, ev.modifiers(), cx)
                                        },
                                    ));
                                    // 仅章/节（level≥1）可拖拽重排；卷不动。落点生成结构预览。
                                    if c.level >= 1 && !edit_locked {
                                        let title = c.title.clone();
                                        clickable = clickable
                                            .on_drag(ChapterDrag(i), move |_, _, _, cx| {
                                                cx.new(|_| DragGhost {
                                                    label: title.clone(),
                                                })
                                            })
                                            .on_drop(cx.listener(
                                                move |v, drag: &ChapterDrag, _, cx| {
                                                    let from = drag.0;
                                                    if from != i {
                                                        // 整棵子树移动：节/子节随章一起走。
                                                        // 落点 i 是移除前行号，由核心换算为
                                                        // 移除后插入下标，避免无关章节错挂。
                                                        v.chapter_op(
                                                            move |b| b.move_subtree_to_row(from, i),
                                                            cx,
                                                        );
                                                    }
                                                },
                                            ));
                                    }
                                    clickable
                                });
                            }
                        }
                        rows
                    }),
                )
                .track_scroll(&self.chapter_scroll)
                .flex_1(),
            )
    }
}
/// 拖拽重排的章节载荷（源下标）。
struct ChapterDrag(usize);

/// 拖拽时跟随指针的幽灵标签。
struct DragGhost {
    label: String,
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(0x167769))
            .text_color(rgb(0xffffff))
            .text_size(px(13.))
            .child(self.label.clone())
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 排空平台「打开方式」投递的文件（Finder Open With），延迟到下一 tick 打开，
        // 避免在渲染期间改动文档状态。
        let pending: Vec<String> = self.pending_open.lock().unwrap().drain(..).collect();
        if let Some(path) = pending.first().and_then(|u| url_to_path(u)) {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |v, cx| v.drop_open(path, cx));
            })
            .detach();
        }
        let width = (window.bounds().size.width - px(636.)).max(px(140.));
        let idle = self.idle();
        let chapter = self.active().and_then(|b| b.chapters.get(self.selected));
        let current_file = self
            .loaded
            .as_ref()
            .and_then(|loaded| loaded.source.as_ref())
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .or_else(|| (!self.project.label.is_empty()).then(|| self.project.label.clone()))
            .unwrap_or_else(|| "未打开小说".into());
        // 未正式保存标记：自动恢复存档不等于正式保存。
        let current_file = if self.project.dirty {
            format!("{current_file} ●")
        } else {
            current_file
        };
        let mut center = div().id("content").flex_1().min_w_0().px_8().py_5().bg(rgb(
            if self.preview.is_some() && !self.show_original {
                0xfffcf5
            } else {
                SURFACE
            },
        ));
        if self.edit_mode {
            self.editor.update(cx, |e, _| e.wrap_width = width);
            center = center.child(self.editor.clone());
        } else if let Some(c) = chapter {
            // 查找命中高亮：仅已确认书稿（预览/编辑时不叠加旧坐标）。
            let highlights: Vec<(std::ops::Range<usize>, bool)> = if self.preview.is_none() {
                self.search
                    .matches
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.chapter == self.selected)
                    .map(|(i, m)| (m.range.clone(), i == self.search.index))
                    .collect()
            } else {
                Vec::new()
            };
            // 审核/审阅命中定位高亮（报告 §6.2）：仅已确认书稿叠加，预览时不画旧坐标。
            let focus = self
                .audit_focus
                .as_ref()
                .filter(|(ch, _)| *ch == self.selected && self.preview.is_none())
                .map(|(_, r)| r.clone());
            // 超大章分页渲染：只创建当前页的行元素，避免全书 UI 一次性构建。
            let total_lines = c.body.split_inclusive('\n').count();
            let pages = total_lines.div_ceil(READING_PAGE_LINES);
            let page = self.reading_page.min(pages.saturating_sub(1));
            let skip = page * READING_PAGE_LINES;
            // NG-121（二轮）：渲染守卫——过期选区（版本不符）不进入高亮构建；
            // 坐标级防线在行内钳制（见下方 sel_range）。
            let read_sel = self
                .read_selection_current()
                .then_some(self.read_sel)
                .flatten();
            let mut offset: usize = c.body.split_inclusive('\n').take(skip).map(str::len).sum();
            let pager = (pages > 1).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(secondary_action(cx, "上一页", page > 0, move |v, cx| {
                        v.reading_page = page.saturating_sub(1);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(format!(
                                "第 {}/{pages} 页 · 每页 {READING_PAGE_LINES} 行",
                                page + 1
                            )),
                    )
                    .child(secondary_action(
                        cx,
                        "下一页",
                        page + 1 < pages,
                        move |v, cx| {
                            v.reading_page = page + 1;
                            cx.notify();
                        },
                    ))
            });
            // 行元素直接作为滚动容器子项：bounds_for_item 可按真实布局定位（§6.1）。
            center = center
                .flex()
                .flex_col()
                .w_full()
                .gap_2()
                .overflow_y_scroll()
                .track_scroll(&self.content_scroll)
                // 拖选跟随：按住左键划过任意行按字符扩展选区；松开结束。
                .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, window, cx| {
                    if !v.read_selecting {
                        return;
                    }
                    if e.pressed_button == Some(MouseButton::Left) {
                        if let Some(p) = v.read_position_at(e.position, window) {
                            if let Some(a) = v.read_anchor {
                                v.read_sel = Some((a.min(p), a.max(p)));
                                // NG-115：拖选扩展保持视图版本登记。
                                v.stamp_read_selection();
                                cx.notify();
                            }
                        }
                    } else {
                        v.read_selecting = false;
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|v, _, _, _| {
                        v.read_selecting = false;
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .pb_3()
                        .mb_2()
                        .border_b_1()
                        .border_color(rgb(0xe8ece9))
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT))
                                .child(c.title.clone()),
                        )
                        .child(secondary_action(
                            cx,
                            "复制选区",
                            read_sel.is_some_and(|(s, e)| s != e),
                            Self::copy_read_selection,
                        ))
                        .child(secondary_action(cx, "复制本章", true, |v, cx| {
                            if let Some(c) = v.active().and_then(|b| b.chapters.get(v.selected)) {
                                cx.write_to_clipboard(ClipboardItem::new_string(c.body.clone()));
                                v.report("已复制本章正文", cx);
                            }
                        })),
                )
                .children(pager)
                .children(
                    c.body
                        .split_inclusive('\n')
                        .skip(skip)
                        .take(READING_PAGE_LINES)
                        .enumerate()
                        .map(|(li, raw)| {
                            let idx = skip + li;
                            let line = raw.trim_end_matches('\n');
                            let line_start = offset;
                            offset += raw.len();
                            // 字符级选区在本行的字节范围（报告 §6.1）。
                            // NG-121（二轮）：坐标级防线——过期选区可能超出
                            // 当前行长度或落在多字节字符中间（审查实测触发
                            // GPUI text.rs is_char_boundary 断言）；钳制到
                            // 行内字符边界，绝不把越界区间交给高亮构建。
                            let sel_range = read_sel.and_then(|(s, e)| {
                                if s == e || idx < s.0 || idx > e.0 {
                                    return None;
                                }
                                let floor_boundary = |mut p: usize| {
                                    p = p.min(line.len());
                                    while p > 0 && !line.is_char_boundary(p) {
                                        p -= 1;
                                    }
                                    p
                                };
                                let a = floor_boundary(if idx == s.0 { s.1 } else { 0 });
                                let b = floor_boundary(
                                    if idx == e.0 { e.1 } else { line.len() }.max(a),
                                );
                                (a < b).then_some((a, b))
                            });
                            // NG-140（三轮）：多种高亮（阅读选区/审核定位/查找
                            // 命中）统一排序并消解重叠——GPUI 文本 run 构造依赖
                            // 区间有序且互不重叠；重叠时按确定优先级裁剪：
                            // 阅读选区 > 审核定位 > 查找命中。
                            let mut tagged: Vec<(
                                std::ops::Range<usize>,
                                u8,
                                gpui::HighlightStyle,
                            )> = Vec::new();
                            if let Some((a, b)) = sel_range {
                                tagged.push((
                                    a..b,
                                    3,
                                    gpui::HighlightStyle {
                                        background_color: Some(rgb(0xd6e9e3).into()),
                                        ..Default::default()
                                    },
                                ));
                            }
                            if let Some(r) = &focus {
                                let s = r.start.max(line_start);
                                let e = r.end.min(line_start + line.len());
                                if s < e {
                                    tagged.push((
                                        s - line_start..e - line_start,
                                        2,
                                        gpui::HighlightStyle {
                                            background_color: Some(rgb(0xf0a8a0).into()),
                                            ..Default::default()
                                        },
                                    ));
                                }
                            }
                            for (range, current) in &highlights {
                                let s = range.start.max(line_start);
                                let e = range.end.min(line_start + line.len());
                                if s < e {
                                    tagged.push((
                                        s - line_start..e - line_start,
                                        1,
                                        gpui::HighlightStyle {
                                            background_color: Some(
                                                rgb(if *current { 0xf0b45c } else { 0xf5e0b0 })
                                                    .into(),
                                            ),
                                            ..Default::default()
                                        },
                                    ));
                                }
                            }
                            tagged.sort_by_key(|(r, p, _)| (r.start, std::cmp::Reverse(*p)));
                            // NG-150（四轮）：端点分段消解——对每个小区间选取
                            // 覆盖它的**最高优先级**样式（旧实现按起点贪心裁剪，
                            // 阅读选区落在查找范围内时被整段丢弃，与声明的
                            // 优先级不符）。
                            let hs = Self::resolve_highlights(tagged);
                            let base = div()
                                .id(("line", line_start))
                                .flex_shrink_0()
                                .min_h(px(28.))
                                .line_height(px(28.))
                                .text_size(px(15.))
                                .text_color(rgb(0x29332f))
                                .bg(rgb(0xffffff))
                                // 鼠标拖选：按下设字符锚点，拖动按字符扩展（可跨行），
                                // Shift+单击扩展选区，双击复制本段（报告 §4.3 / §6.1）。
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |v, ev: &gpui::MouseDownEvent, window, cx| {
                                        if let Some(p) = v.read_position_at(ev.position, window) {
                                            if ev.modifiers.shift {
                                                if let Some(a) = v.read_anchor {
                                                    v.read_sel = Some((a.min(p), a.max(p)));
                                                } else {
                                                    v.read_anchor = Some(p);
                                                    v.read_sel = Some((p, p));
                                                }
                                            } else {
                                                v.read_anchor = Some(p);
                                                v.read_sel = Some((p, p));
                                            }
                                            // NG-115：选区登记所属视图版本。
                                            v.stamp_read_selection();
                                            v.read_selecting = true;
                                            cx.notify();
                                        }
                                    }),
                                )
                                .on_click(cx.listener({
                                    let line = line.to_owned();
                                    move |v, ev: &gpui::ClickEvent, _, cx| {
                                        if ev.click_count() == 2 {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                line.clone(),
                                            ));
                                            v.report("已复制本段（双击）", cx);
                                        }
                                    }
                                }));
                            if hs.is_empty() {
                                base.child(line.to_owned())
                            } else {
                                base.child(
                                    gpui::StyledText::new(line.to_owned()).with_highlights(hs),
                                )
                            }
                        }),
                );
            // 本帧布局完成后，按命中行的真实边界精确校正滚动（软换行不再估偏）。
            if let Some(ix) = self.pending_search_scroll.take() {
                let handle = self.content_scroll.clone();
                let entity = cx.entity();
                let (sel, page) = (self.selected, self.reading_page);
                window.on_next_frame(move |_, cx| {
                    let v = entity.read(cx);
                    // 切章/换页/进入编辑后旧校正作废。
                    if v.selected != sel || v.reading_page != page || v.edit_mode {
                        return;
                    }
                    if let Some(b) = handle.bounds_for_item(ix) {
                        let y = (handle.bounds().top() - b.top() + px(120.)).min(px(0.));
                        handle.set_offset(gpui::point(px(0.), y));
                        cx.notify(entity.entity_id());
                    }
                });
            }
        } else {
            center = center.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(brand_mark(64.))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("打开小说，开始整理"),
                    )
                    .child(secondary_action(cx, "选择小说", idle, Self::open_dialog)),
            );
        }
        div()
            .id("root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .text_color(rgb(TEXT))
            .font_family(UI_FONT)
            .capture_key_down(cx.listener(Self::key_down))
            .on_drop(cx.listener(|v, paths: &gpui::ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    v.drop_open(path.clone(), cx);
                }
            }))
            .child(
                div()
                    .h(px(64.))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .bg(rgb(SURFACE))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(brand_mark(32.))
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Novel Genius"),
                    )
                    .child(div().w(px(1.)).h(px(22.)).bg(rgb(BORDER)).mx_1())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(current_file),
                    )
                    .child(secondary_action(
                        cx,
                        if self.simple_mode {
                            "专业模式"
                        } else {
                            "简洁模式"
                        },
                        true,
                        |v, cx| {
                            v.simple_mode = !v.simple_mode;
                            cx.notify();
                        },
                    ))
                    .child(secondary_action(cx, "制作向导", idle, Self::start_wizard))
                    .child(secondary_action(cx, "打开小说", idle, Self::open_dialog))
                    .child(action(
                        cx,
                        "自动整理",
                        idle && self.loaded.is_some(),
                        Self::auto_organize,
                    ))
                    .child(secondary_action(
                        cx,
                        "整理并导出",
                        idle && self.loaded.is_some(),
                        Self::auto_export,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .overflow_hidden()
                    .child(self.chapters(cx))
                    .child(center)
                    .child(self.tools(cx)),
            )
            .child(
                div()
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .flex_shrink_0()
                    .bg(rgb(SURFACE))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .w(px(6.))
                            .h(px(6.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(if self.busy() { 0xb07824 } else { ACCENT })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(match self.task_detail() {
                                Some(d) => format!("{} · {d}", self.status),
                                None => self.status.clone(),
                            }),
                    ),
            )
    }
}
fn main() {
    // macOS「打开方式」/Finder 投递文件 URL：入共享队列，由视图 render 排空打开。
    let open_queue: std::sync::Arc<std::sync::Mutex<Vec<String>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let app = application();
    let queue = open_queue.clone();
    app.on_open_urls(move |urls| {
        if let Ok(mut q) = queue.lock() {
            q.extend(urls);
        }
    });
    app.run(move |cx: &mut App| {
        field::bind_keys(cx);
        editor::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1280.), px(820.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(1040.), px(720.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Novel Genius".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                focus: true,
                show: true,
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(AppView::new);
                let weak = view.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    weak.update(cx, AppView::prepare_to_close).unwrap_or(true)
                });
                // 注入平台「打开方式」共享队列（在 App 层注册回调）。
                view.update(cx, |v, _| v.pending_open = open_queue.clone());
                view
            },
        )
        .expect("打开窗口失败");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::{percent_decode, url_to_path};
    use std::path::PathBuf;

    #[test]
    fn url_to_path_handles_file_urls_and_plain_paths() {
        assert_eq!(
            url_to_path("file:///Users/a/书.txt"),
            Some(PathBuf::from("/Users/a/书.txt"))
        );
        assert_eq!(
            url_to_path("file://localhost/Users/a/b.txt"),
            Some(PathBuf::from("/Users/a/b.txt"))
        );
        // 百分号编码（空格 %20）。
        assert_eq!(
            url_to_path("file:///Users/a/my%20book.txt"),
            Some(PathBuf::from("/Users/a/my book.txt"))
        );
        assert_eq!(
            url_to_path("/ plain /书.txt"),
            Some(PathBuf::from("/ plain /书.txt"))
        );
        // 非 file scheme 不支持。
        assert_eq!(url_to_path("https://example.com/x.txt"), None);
        assert_eq!(url_to_path("file://"), None);
    }

    #[test]
    fn percent_decode_keeps_invalid_sequences() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }
}
