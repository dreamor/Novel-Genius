//! 界面状态结构（报告 §7.1 workspace/state.rs）：任务状态、查找/目录过滤、
//! 词表授权、审核、规则编辑、导出、项目与批处理状态。
//! 业务操作在各职责模块（workflow/review/rules/batch/storage 等），这里只放数据。
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Format {
    Epub,
    Mobi,
    Mobi7,
    Azw3,
    All,
}
impl Format {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Epub => "EPUB",
            Self::Mobi => "MOBI 双格式",
            Self::Mobi7 => "MOBI7",
            Self::Azw3 => "AZW3",
            Self::All => "全部",
        }
    }
    pub(crate) fn kinds(self) -> &'static [KindleFormat] {
        match self {
            Self::Epub => &[],
            Self::Mobi => &[KindleFormat::Dual],
            Self::Mobi7 => &[KindleFormat::Mobi7],
            Self::Azw3 => &[KindleFormat::Kf8],
            Self::All => &[KindleFormat::Dual, KindleFormat::Mobi7, KindleFormat::Kf8],
        }
    }
    /// 核心格式列表 → 界面枚举（[`Self::kinds`] 的逆；未知组合归入「全部」）。
    /// MOBI7 单格式须精确映射，不得归入「全部」再保存写回错误选择。
    pub(crate) fn from_kinds(kinds: &[KindleFormat]) -> Self {
        match kinds {
            [] => Self::Epub,
            [KindleFormat::Dual] => Self::Mobi,
            [KindleFormat::Mobi7] => Self::Mobi7,
            [KindleFormat::Kf8] => Self::Azw3,
            _ => Self::All,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Proof,
    Rules,
    Chapters,
    Book,
    Export,
    Project,
    Batch,
}
impl Panel {
    pub(crate) const ALL: [Panel; 7] = [
        Self::Proof,
        Self::Rules,
        Self::Chapters,
        Self::Book,
        Self::Export,
        Self::Project,
        Self::Batch,
    ];
    pub(crate) fn label(self) -> &'static str {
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
    /// 状态栏展示文本（报告 §2.6/§7.3）：运行标签/进度/当前文件/已耗时、
    /// 取消中、部分成功与失败原因；空闲/完成无附加文本。
    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Running {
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
            Self::Cancelling => Some("取消中…".into()),
            Self::PartialSuccess(s) => Some(format!("部分成功：{s}")),
            Self::Failed(e) => Some(format!("失败：{e}")),
            Self::Idle | Self::Completed => None,
        }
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

/// 打开来源（NG-108）：保存与资源行为按来源决定，不靠文件名前缀猜测。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentOrigin {
    /// TXT 导入：尚无项目存档，Cmd/Ctrl+S 走「另存项目」。
    ImportedText,
    /// 正式项目（含可移植 .ngproj）：Cmd/Ctrl+S 直接覆盖保存原项目。
    FormalProject,
    /// 自动恢复存档（recovery.ngproj / recovery-*.ngproj）：不是正式保存，
    /// Cmd/Ctrl+S 走「另存为正式项目」，绝不覆盖恢复副本。
    RecoverySnapshot,
}

pub(crate) struct Loaded {
    pub(crate) doc: Document,
    pub(crate) source: Option<PathBuf>,
    pub(crate) origin: DocumentOrigin,
    /// NG-147（四轮）：打开来源为恢复存档时记录其路径——该文件可能是用户
    /// 唯一可用的书稿版本，未正式另存前受删除/清理保护。
    pub(crate) recovery_source: Option<PathBuf>,
    pub(crate) meta: text::EncodingMeta,
    pub(crate) newline: text::Newline,
    pub(crate) recovery: Recovery,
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
    /// 最近一次逐处替换实际插入的文本区间（章下标, 起始字节, 结束字节）。
    /// 当前命中落在该插入区间内（替换重新引入查询词的末处）时停止替换，避免对刚
    /// 插入的内容反复展开（NG-102）；区间之前的真实命中仍可正常替换。
    /// 重新查找/失效时清空。
    pub replace_frontier: Option<(usize, usize, usize)>,
    /// NG-148（四轮）：查找会话已穷尽——锚点之后无合法命中（含全部为幻影
    /// 命中）时置位；「替换当前」在穷尽态拒绝（防止回绕历史命中重复插入）。
    /// 用户导航（F3/上一处/下一处/命中列表）或重新查找时重建定位。
    pub exhausted: bool,
    /// NG-123（二轮）：当前命中是否由用户手动定位（命中列表点击/上下处导航）。
    /// 用户定位的命中不得被自动续查改道——「替换当前」只修改用户选中的目标；
    /// 仅程序自动定位（查找/替换后的续查）允许跳过幻影命中继续替换（NG-116）。
    pub user_focus: bool,
}

impl SearchState {
    pub(crate) fn new() -> Self {
        Self {
            match_count: None,
            matches: Vec::new(),
            index: 0,
            page: 0,
            current_only: false,
            last_text: String::new(),
            revision: None,
            replace_frontier: None,
            user_focus: false,
            exhausted: false,
        }
    }
    /// 查询/正则开关变化、文档修订后调用：旧命中立即失效。
    /// 查找失效、位置锚与上一次替换插入区间（NG-102/NG-085）。
    pub fn invalidate(&mut self) {
        self.match_count = None;
        self.matches.clear();
        self.index = 0;
        self.page = 0;
        self.revision = None;
        self.replace_frontier = None;
        // NG-123（二轮）：新查找自动定位，非用户手动选中的命中。
        self.user_focus = false;
        // NG-148（四轮）：失效即重建会话（穷尽态复位）。
        self.exhausted = false;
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
    pub(crate) fn new(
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
    /// NG-050：已忽略（白名单过滤 + 手动忽略）数量，供统计与清单一致展示。
    pub ignored: usize,
    /// NG-070：超出每类加载上限尚未加载的命中数（非用户忽略）。
    pub not_loaded: usize,
    /// NG-087：结构保护（图片标记/路径/URL/HTML）排除的命中数。
    pub protected: usize,
    /// NG-103/104：本次扫描展开的命中总数（含受保护排除），与命中清单同一口径。
    /// 恒等于 待处理 + 已忽略 + 结构保护排除 + 尚未加载，供统计与面板同源展示。
    pub total: usize,
    /// 白名单（命中行文本）：扫描时过滤，随项目存档（忽略本书）。
    pub whitelist: Vec<String>,
    /// 长期白名单：跨项目共用，存用户配置目录，启动时加载（报告 §6.2 忽略粒度）。
    pub global_whitelist: Vec<String>,
}

impl AuditState {
    pub(crate) fn new() -> Self {
        Self {
            findings: Vec::new(),
            fixes: Vec::new(),
            hits: Vec::new(),
            hit_page: 0,
            ignored: 0,
            not_loaded: 0,
            protected: 0,
            total: 0,
            whitelist: Vec::new(),
            global_whitelist: storage::load_global_whitelist(),
        }
    }
    pub fn clear_results(&mut self) {
        self.findings.clear();
        self.fixes.clear();
        self.hits.clear();
        self.hit_page = 0;
        self.ignored = 0;
        self.not_loaded = 0;
        self.protected = 0;
        self.total = 0;
    }
}

/// 规则编辑与组织状态：编辑器、搜索、分组过滤、冲突结果。
pub(crate) struct RuleEditorState {
    pub search: Entity<Field>,
    pub search_text: String,
    pub open: bool,
    /// NG-107：正在编辑的规则（Some=编辑该 ID 的规则；None=新建）。按稳定 ID
    /// 定位编辑目标——移动/删除/复制规则不再使会话指向别的规则；整库替换
    /// （导入/切换方案/打开项目）时由调用方置 None 失效会话。
    pub edit_id: Option<u64>,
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
    /// NG-106：续跑目录归属预检结果——确认面板展示拒收原因，拒收条目在运行前
    /// 重置为新目录；核心运行时门禁仍是最终强制（双保险）。
    pub resume_audit: Vec<core::batch::ResumeDirAudit>,
    /// NG-106（二轮）：预检进行中标志——确认面板的运行按钮在预检完成前
    /// 不可用，消除「预检未返回、用户已开跑」的时间窗口。
    pub resume_audit_pending: bool,
    /// NG-130（三轮）：预检请求序号——取消/重新发起/切换批次时递增，旧回调
    /// 的结果直接丢弃（防止预检 A 迟到把 pending 置 false 而 B 仍在运行）。
    pub resume_audit_sequence: u64,
    /// NG-058：会话保存失败标志（后台钩子置位），面板持续警告续跑可能不可用。
    pub session_save_failed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// R11：字体内嵌启用但读取失败的告警（面板持续展示，不被运行状态覆盖）。
    pub font_warning: Option<String>,
    /// NG-059：运行前目录展开预览——完整展开后的输入文件清单供核对（None=未预览；
    /// 输入/递归/输出变化时清除，避免展示过期展开）。
    pub expanded_preview: Option<Vec<PathBuf>>,
}
