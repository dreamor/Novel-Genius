//! 桌面工作区：唯一已确认文档、只读预览与章内草稿互相隔离。
#![windows_subsystem = "windows"]

mod editor;
mod field;
mod panels;
mod storage;
mod workflow;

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
use std::path::PathBuf;
use workflow::Preview;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Epub,
    Mobi,
    Azw3,
    All,
}
impl Format {
    fn label(self) -> &'static str {
        match self {
            Self::Epub => "EPUB",
            Self::Mobi => "MOBI 双格式",
            Self::Azw3 => "AZW3",
            Self::All => "全部",
        }
    }
    fn kinds(self) -> &'static [KindleFormat] {
        match self {
            Self::Epub => &[],
            Self::Mobi => &[KindleFormat::Dual],
            Self::Azw3 => &[KindleFormat::Kf8],
            Self::All => &[KindleFormat::Dual, KindleFormat::Mobi7, KindleFormat::Kf8],
        }
    }
    /// 核心格式列表 → 界面枚举（[`Self::kinds`] 的逆；未知组合归入「全部」）。
    fn from_kinds(kinds: &[KindleFormat]) -> Self {
        match kinds {
            [] => Self::Epub,
            [KindleFormat::Dual] => Self::Mobi,
            [KindleFormat::Kf8] => Self::Azw3,
            _ => Self::All,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Proof,
    Rules,
    Chapters,
    Book,
    Export,
    Project,
    Batch,
}
impl Panel {
    const ALL: [Panel; 7] = [
        Self::Proof,
        Self::Rules,
        Self::Chapters,
        Self::Book,
        Self::Export,
        Self::Project,
        Self::Batch,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Proof => "校对",
            Self::Rules => "规则",
            Self::Chapters => "章节",
            Self::Book => "书籍",
            Self::Export => "导出",
            Self::Project => "项目",
            Self::Batch => "批处理",
        }
    }
}

/// 通用任务状态（报告 §2.6）：表达 空闲/运行(带标签与进度)/取消中/完成/失败，
/// 取代裸 busy 布尔，供状态栏与并发门控共用。
#[derive(Clone)]
pub(crate) enum TaskState {
    Idle,
    Running {
        label: String,
        progress: Option<(usize, usize)>,
        /// 是否批处理任务：批处理阶段/面板由统一任务状态派生（报告 §2.6）。
        batch: bool,
        /// 任务开始时刻：状态栏显示已耗时（报告 §7.3）。
        started: std::time::Instant,
        /// 当前处理文件（批处理进度回调写入）。
        file: String,
    },
    /// 取消中（仅批处理支持协作取消）。
    Cancelling,
    Completed,
    /// 部分成功（批处理部分书失败，可续跑重试；报告 §7.3）。
    PartialSuccess(String),
    Failed(String),
}

impl TaskState {
    /// 并发门控：运行中/取消中视为忙。
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Running { .. } | Self::Cancelling)
    }
    /// 统一构造运行态：记录开始时刻，当前文件随后由进度回调填充。
    pub(crate) fn running(
        label: impl Into<String>,
        progress: Option<(usize, usize)>,
        batch: bool,
    ) -> Self {
        Self::Running {
            label: label.into(),
            progress,
            batch,
            started: std::time::Instant::now(),
            file: String::new(),
        }
    }
}

struct Loaded {
    doc: Document,
    source: Option<PathBuf>,
    from_project: bool,
    meta: text::EncodingMeta,
    newline: text::Newline,
    recovery: Recovery,
}
/// 查找状态（SearchState）：查询失效、命中导航与分页自治。
pub(crate) struct SearchState {
    pub match_count: Option<usize>,
    pub matches: Vec<core::search::SearchMatch>,
    pub index: usize,
    pub page: usize,
    pub current_only: bool,
    /// 最近一次已生效的查找词（trim 后），查询变化时作废旧结果。
    pub last_text: String,
    /// 命中结果所属的文档修订号；正文变动后禁止按旧偏移跳转/替换（NG-002）。
    pub revision: Option<u64>,
}

impl SearchState {
    fn new() -> Self {
        Self {
            match_count: None,
            matches: Vec::new(),
            index: 0,
            page: 0,
            current_only: false,
            last_text: String::new(),
            revision: None,
        }
    }
    /// 查询/正则开关变化、文档修订后调用：旧命中立即失效。
    pub fn invalidate(&mut self) {
        self.match_count = None;
        self.matches.clear();
        self.index = 0;
        self.page = 0;
        self.revision = None;
    }
}

/// 目录搜索与告警过滤状态（ChapterState 的导航部分）。
pub(crate) struct ChapterFilterState {
    pub search: Entity<Field>,
    pub flagged_only: bool,
    /// 搜索词快照（trim 后）；observe 输入框更新，visible() 无窗口依赖。
    pub text: String,
}

/// 词典/拼音输入状态（ProcessingProfile 的词表部分）：定义与执行授权分离。
pub(crate) struct ProcessingState {
    pub review_terms: Vec<String>,
    pub review_count: Option<usize>,
    pub review_pairs: Vec<(String, String)>,
    pub pairs_enabled: bool,
    /// 用户导入的拼音→汉字确认词表（无内置词典）；默认停用，预览确认后提交。
    pub pinyin_pairs: Vec<(String, String)>,
    pub pinyin_enabled: bool,
    /// 词典维护：手工新增输入框与列表分页（报告 §4.4/§8 用户词典管理）。
    pub term_input: Entity<Field>,
    pub pair_input: Entity<Field>,
    pub pinyin_input: Entity<Field>,
    pub term_page: usize,
    pub pair_page: usize,
    pub pinyin_page: usize,
    /// 审阅词命中位置清单（报告 §6.2：不只报总数，可逐条跳转）。
    pub term_hits: Vec<core::review::TermHit>,
    pub term_hit_page: usize,
    /// 词典原位编辑：Some(i)=输入框内容保存时覆盖第 i 条；None=新增。
    pub term_edit: Option<usize>,
    pub pair_edit: Option<usize>,
    pub pinyin_edit: Option<usize>,
}

impl ProcessingState {
    fn new(
        term_input: Entity<Field>,
        pair_input: Entity<Field>,
        pinyin_input: Entity<Field>,
    ) -> Self {
        Self {
            review_terms: Vec::new(),
            review_count: None,
            review_pairs: Vec::new(),
            pairs_enabled: false,
            pinyin_pairs: Vec::new(),
            pinyin_enabled: false,
            term_input,
            pair_input,
            pinyin_input,
            term_page: 0,
            pair_page: 0,
            pinyin_page: 0,
            term_hits: Vec::new(),
            term_hit_page: 0,
            term_edit: None,
            pair_edit: None,
            pinyin_edit: None,
        }
    }
    /// 「全关/全部停用」统一入口：不删除已导入内容，只收回执行授权。
    pub fn disable_inputs(&mut self) {
        self.pairs_enabled = false;
        self.pinyin_enabled = false;
    }
}

/// 审核状态（ReviewState）：结果、修复建议、可定位清单与白名单。
pub(crate) struct AuditState {
    pub findings: Vec<(String, usize, Vec<String>)>,
    pub fixes: Vec<core::review::AuditFix>,
    pub hits: Vec<core::review::AuditHit>,
    pub hit_page: usize,
    /// 白名单（命中行文本）：扫描时过滤，随项目存档（忽略本书）。
    pub whitelist: Vec<String>,
    /// 长期白名单：跨项目共用，存用户配置目录，启动时加载（报告 §6.2 忽略粒度）。
    pub global_whitelist: Vec<String>,
}

impl AuditState {
    fn new() -> Self {
        Self {
            findings: Vec::new(),
            fixes: Vec::new(),
            hits: Vec::new(),
            hit_page: 0,
            whitelist: Vec::new(),
            global_whitelist: storage::load_global_whitelist(),
        }
    }
    pub fn clear_results(&mut self) {
        self.findings.clear();
        self.fixes.clear();
        self.hits.clear();
        self.hit_page = 0;
    }
}

/// 规则编辑与组织状态：编辑器、搜索、分组过滤、冲突结果。
pub(crate) struct RuleEditorState {
    pub search: Entity<Field>,
    pub search_text: String,
    pub open: bool,
    /// Some(i)=编辑第 i 条；None=新建。
    pub edit_index: Option<usize>,
    /// 0=仅审阅 1=替换 2=删除。
    pub edit_mode: u8,
    pub name: Entity<Field>,
    pub pattern: Entity<Field>,
    pub replacement: Entity<Field>,
    pub group: Entity<Field>,
    /// 分组过滤（空=全部）。
    pub group_filter: String,
    /// 冲突检查：规则下标 -> 优先于它的规则下标。
    pub conflicts: std::collections::BTreeMap<usize, Vec<usize>>,
    /// 规则方案名输入框与已保存方案列表（报告 4.5 多套方案切换）。
    pub profile_name: Entity<Field>,
    pub profiles: Vec<String>,
}

/// 导出配置状态（ExportState）：格式/样式/封面/字体/编码与制作前检查。
pub(crate) struct ExportState {
    pub base: Option<PathBuf>,
    /// 用户指定的 Calibre ebook-convert 路径；留空时自动探测。
    pub converter_field: Entity<Field>,
    pub format: Format,
    pub epub_version: EpubVersion,
    pub theme: Theme,
    pub cover: Cover,
    pub cover_label: String,
    /// 封面缩略图（解码缓存，避免每帧重解码）。
    pub cover_thumb: Option<std::sync::Arc<gpui::RenderImage>>,
    pub embed_font: bool,
    pub font_bytes: Option<Vec<u8>>,
    pub font_label: String,
    /// 字体源文件路径（项目存档轻量引用；打开时存在才加载）。
    pub font_path: Option<String>,
    pub txt_encoding: usize,
    pub txt_newline: usize,
    /// 制作前检查：0=通过 1=风险需确认 2=阻断。
    pub check: Option<workflow::ExportCheck>,
    /// 自定义样式参数输入框（Theme::Custom 时生效，报告 §8）。
    pub custom_size: Entity<Field>,
    pub custom_line: Entity<Field>,
    pub custom_margin: Entity<Field>,
    pub custom_indent: Entity<Field>,
    pub custom_spacing: Entity<Field>,
    pub custom_font: Entity<Field>,
    /// 样章预览（报告 §6.4）：None=跟随当前章；可独立切换预览章节。
    pub sample_chapter: Option<usize>,
    /// 阅读宽度模拟：0=手机 1=平板 2=Kindle 3=桌面。
    pub sample_width: usize,
    /// 目录折叠：只显示前 40 项，避免大书全量渲染。
    pub toc_collapsed: bool,
    /// 最近一次制作生成的 EPUB（供系统阅读器打开）。
    pub last_epub: Option<PathBuf>,
    /// 手动重新定位的资源基准目录（随项目存档；None=自动定位）。
    pub resource_base: Option<PathBuf>,
}

/// 项目与恢复生命周期状态（ProjectState/RecoveryState）。
pub(crate) struct ProjectState {
    pub label: String,
    /// 有尚未正式保存的修改；标题栏显示 ●，正式保存后清除。
    pub dirty: bool,
    /// 上次正式保存时间（自动恢复存档不算正式保存）。
    pub last_saved: Option<std::time::SystemTime>,
    pub recent: Vec<String>,
    pub recoveries: Vec<project::RecoveryInfo>,
    /// 待确认删除的恢复存档；再次点击才真正删除。
    pub delete_confirm: Option<PathBuf>,
    pub cleanup_confirm: bool,
    /// 清理时保留最近 N 份。
    pub keep: usize,
    /// 按书籍分组保留：每本书各保留最近 N 份（报告 Phase 2）。
    pub keep_per_book: bool,
    pub save_sequence: u64,
    // 防抖中、写盘中或上次写入失败；只有最新快照真正落盘后才清除。
    pub recovery_pending: bool,
    pub edit_timer: Option<gpui::Task<()>>,
    /// 处理记录（报告 §2.5），新→旧，随存档持久化。
    pub history: Vec<project::ProcessingRecord>,
}

/// 批处理任务状态（BatchState/TaskState）：进度、取消、结果自治。
pub(crate) struct BatchState {
    pub inputs: Vec<PathBuf>,
    pub out: Option<PathBuf>,
    pub reports: Vec<core::batch::BatchReport>,
    pub recursive: bool,
    /// 协作取消标志：置 true 后不再开始新文件。
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 进度（已完成索引, 总数, 当前文件）：后台写入，UI 定时刷新。
    pub progress: std::sync::Arc<std::sync::Mutex<(usize, usize, String)>>,
    pub retry_field: Entity<Field>,
    /// 最近一批的逐书进度（P1-05）：后台钩子实时写入，面板展示与续跑用。
    pub books_slot: std::sync::Arc<std::sync::Mutex<Vec<core::batch::BookProgress>>>,
    /// 整批是否已正常结束（false=中断/取消，可续跑）。
    pub finished: bool,
    /// 运行前确认（Phase 2）：展示输入/输出/规则摘要，确认后才执行。
    pub confirm_run: bool,
    /// 续跑专用：会话保存的执行配置（优先于当前界面配置）。
    pub resume_config: Option<core::batch::BatchConfig>,
    /// 续跑专用：会话保存的逐书进度（Done 跳过，其余沿用同一输出目录续跑）。
    pub resume_books: Vec<core::batch::BookProgress>,
}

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
            stats_sequence: 0,
            issue_page: 0,
            rule_page: 0,
            literal_page: 0,
            rule_editor: RuleEditorState {
                search: rule_search,
                search_text: String::new(),
                open: false,
                edit_index: None,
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
            },
            input_encoding: None,
            pending_open: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            reading_page: 0,
            read_anchor: None,
            read_sel: None,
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
        match &self.task {
            TaskState::Running {
                label,
                progress,
                started,
                file,
                ..
            } => {
                let mut s = match progress {
                    Some((done, total)) => format!("{label} · {done}/{total}"),
                    None => label.clone(),
                };
                if !file.is_empty() {
                    s.push_str(&format!(" · {file}"));
                }
                s.push_str(&format!(" · 已耗时 {}s", started.elapsed().as_secs()));
                Some(s)
            }
            TaskState::Cancelling => Some("取消中…".into()),
            TaskState::PartialSuccess(s) => Some(format!("部分成功：{s}")),
            TaskState::Failed(e) => Some(format!("失败：{e}")),
            _ => None,
        }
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
        // 先取共享快照（已确认书稿为 O(1) Arc；预览书稿才克隆），
        // 结束对 self 的借用，再重置计数并后台计算。
        let snapshot: std::sync::Arc<OwnedBook> = match &self.preview {
            Some(p) if !self.show_original => std::sync::Arc::new(p.next.clone()),
            _ => match &self.loaded {
                Some(l) => l.doc.snapshot(),
                None => return,
            },
        };
        self.issue_page = 0;
        self.invalidate_search();
        self.processing.review_count = None;
        self.processing.term_hits.clear();
        self.processing.term_hit_page = 0;
        self.audit.clear_results();
        self.audit_focus = None;
        // 文档变化后章节下标可能位移，清空多选避免误删。
        self.selected_set.clear();
        // 全书统计扫描移入后台：序号守卫丢弃过期结果，不置 busy，
        // 导航/编辑不被 O(全书字符) 的统计阻塞。标题/作者字段已在上面同步。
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
        self.select(self.selected, cx);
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
            let handled = match (key, modifiers.shift) {
                ("f3", false) if !self.search.matches.is_empty() => {
                    self.next_match(cx);
                    true
                }
                ("f3", true) if !self.search.matches.is_empty() => {
                    self.prev_match(cx);
                    true
                }
                ("escape", _) if self.rerun_prompt.is_some() => {
                    self.cancel_rerun(cx);
                    true
                }
                ("escape", _) if !self.search.matches.is_empty() && !self.edit_mode => {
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
                                                        v.chapter_op(
                                                            move |b| b.move_subtree(from, i),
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
            let read_sel = self.read_sel;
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
                            let sel_range = read_sel.and_then(|(s, e)| {
                                if s == e || idx < s.0 || idx > e.0 {
                                    return None;
                                }
                                let a = if idx == s.0 { s.1 } else { 0 };
                                let b = if idx == e.0 { e.1 } else { line.len() };
                                (a < b).then_some((a, b))
                            });
                            let mut hs = Vec::new();
                            if let Some((a, b)) = sel_range {
                                hs.push((
                                    a..b,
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
                                    hs.push((
                                        s - line_start..e - line_start,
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
                                    hs.push((
                                        s - line_start..e - line_start,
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
