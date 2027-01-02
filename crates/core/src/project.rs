//! `.ngproj` 项目存档：把书籍模型、规则库、整理方案与源文件元数据（编码、换行、路径）
//! 序列化为单个 JSON 文件，供桌面与 CLI 共享。
//!
//! 保存采用同目录临时文件 + 原子改名：允许覆盖项目文件本身，但中途失败
//! 不会留下写了一半的存档。内部文本一律 LF 规范换行；源换行风格单独记录，
//! 可用 [`Project::source_text`] 还原。视图状态为可选自由 JSON，核心不解释。

use crate::{
    automation::Plan,
    model::OwnedBook,
    rulelib::RuleLibrary,
    text::{self, Encoding, EncodingMeta, Newline},
    Error, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

/// 当前存档格式版本。V2 在 V1 兼容基础上增加处理记录与更完整视图状态；
/// 读取高于此版本的文件会报错，不做向前兼容猜测。
pub const PROJECT_VERSION: u32 = 2;

/// 一次处理记录（报告 §2.5 ProcessingHistory）：何时做了什么、结果摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessingRecord {
    /// Unix  epoch 秒。
    pub at: u64,
    /// 操作类型（自动整理/应用预览/导出等）。
    pub action: String,
    /// 结果摘要。
    pub detail: String,
}

/// 处理记录保留上限（新→旧）。
pub const MAX_HISTORY: usize = 50;

/// 追加一条处理记录（置顶，超过 [`MAX_HISTORY`] 截断）。
pub fn push_history(history: &mut Vec<ProcessingRecord>, action: &str, detail: &str) {
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    history.insert(
        0,
        ProcessingRecord {
            at,
            action: action.to_owned(),
            detail: detail.to_owned(),
        },
    );
    history.truncate(MAX_HISTORY);
}

/// 附加工作现场（V1 兼容扩展字段，旧存档加载时全部缺省）。
/// 只保存定义与素材，不保存执行授权：词对/拼音恢复后仍默认停用，
/// 与规则库「保存定义、恢复须重新授权」的约定一致。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectExtras {
    /// 审阅词典（用户词表，仅提示不改正文；P1-04：保存/恢复不丢失）。
    pub review_terms: Vec<String>,
    /// 错字/敏感词替换对定义（恢复后默认停用）。
    pub review_pairs: Vec<(String, String)>,
    /// 拼音→汉字确认词表定义（恢复后默认停用）。
    pub pinyin_pairs: Vec<(String, String)>,
    /// 嵌入字体开关（P1-04：None=旧存档，按是否已选字体推断）。
    pub embed_font: Option<bool>,
    /// 图片封面（打包进存档，跨目录不丢失）。
    pub cover: Option<ProjectCover>,
    /// 字体文件路径（轻量引用：打开时存在才加载，缺失明确提示）。
    pub font_path: Option<String>,
    /// 电子书主题：simple | webnovel | classic。
    pub theme: Option<String>,
    /// EPUB 版本：2 | 3。
    pub epub_version: Option<u8>,
    /// 输出格式：epub | mobi | azw3 | all。
    pub kindle_format: Option<String>,
    /// 审核问题白名单（按命中行文本精确匹配，扫描时过滤）。
    pub audit_whitelist: Vec<String>,
    /// 自定义电子书样式参数（Theme::Custom 时使用，报告 §8）。
    pub custom_style: Option<crate::epub_style::StyleOptions>,
    /// 处理记录（报告 §2.5 ProcessingHistory），新→旧。
    pub history: Vec<ProcessingRecord>,
    /// 最近一次成功整理的有效配置指纹（P1-08：跨重启的重复执行防护）。
    pub last_organize: Option<OrganizeStamp>,
    /// 用户手动重新定位的资源基准目录（报告 Phase 2：项目迁移后插图仍可解析）。
    /// 存在且为目录时优先于源 TXT 目录/项目目录；None=自动定位。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_base: Option<String>,
}

/// 一次成功整理的配置指纹与时间。指纹只覆盖**实际执行**的配置
/// （已启用规则/已授权词对），改动未启用规则不会使防护失效。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizeStamp {
    pub fingerprint: String,
    /// Unix epoch 秒。
    pub at: u64,
    /// 结果摘要（供界面展示）。
    pub detail: String,
}

impl ProjectExtras {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// 主题标签 → 枚举（缺失/未知回退 Simple）。GUI 与 CLI 共用，避免各自解析。
    pub fn theme(&self) -> crate::epub_style::Theme {
        match self.theme.as_deref() {
            Some("webnovel") => crate::epub_style::Theme::Webnovel,
            Some("classic") => crate::epub_style::Theme::Classic,
            Some("custom") => crate::epub_style::Theme::Custom,
            _ => crate::epub_style::Theme::Simple,
        }
    }

    /// 电子书样式：预设主题用预设；custom 用 custom_style（缺失回退默认参数）。
    pub fn style_options(&self) -> crate::epub_style::StyleOptions {
        use crate::epub_style::{StyleOptions, Theme};
        let mut style = match self.theme() {
            Theme::Webnovel => StyleOptions::webnovel(),
            Theme::Classic => StyleOptions::classic(),
            Theme::Custom => self.custom_style.clone().unwrap_or_default(),
            Theme::Simple => StyleOptions::simple(),
        };
        style.theme = self.theme();
        style
    }

    /// EPUB 版本（缺失/非 3 一律 V2）。
    pub fn version(&self) -> crate::epub::EpubVersion {
        if self.epub_version == Some(3) {
            crate::epub::EpubVersion::V3
        } else {
            crate::epub::EpubVersion::V2
        }
    }

    /// 封面（缺失回退文字封面）。
    pub fn cover(&self) -> crate::epub::Cover {
        match &self.cover {
            Some(c) => crate::epub::Cover::Image {
                bytes: c.bytes.clone(),
                mime: c.mime.clone(),
            },
            None => crate::epub::Cover::Text,
        }
    }

    /// 输出格式列表。None=存档未记录（或标签未知），由入口自选默认
    /// （桌面默认仅 EPUB，CLI 默认 MOBI 双格式）；其余按标签精确解析。
    pub fn kindle_formats(&self) -> Option<&'static [crate::kindle::KindleFormat]> {
        use crate::kindle::KindleFormat;
        match self.kindle_format.as_deref() {
            Some("epub") => Some(&[]),
            Some("mobi") => Some(&[KindleFormat::Dual]),
            Some("mobi7") => Some(&[KindleFormat::Mobi7]),
            Some("azw3") => Some(&[KindleFormat::Kf8]),
            Some("all") => Some(&[KindleFormat::Dual, KindleFormat::Mobi7, KindleFormat::Kf8]),
            _ => None,
        }
    }
}

/// 主题 → 存档标签（写入侧统一入口）。
pub fn theme_label(theme: crate::epub_style::Theme) -> &'static str {
    use crate::epub_style::Theme;
    match theme {
        Theme::Webnovel => "webnovel",
        Theme::Classic => "classic",
        Theme::Custom => "custom",
        Theme::Simple => "simple",
    }
}

/// 格式列表 → 存档标签（写入侧统一入口）。与 [`ProjectExtras::kindle_formats`]
/// 互为往返：`mobi7` 单独成标签，不再被误存为 `all`。
pub fn kindle_format_label(formats: &[crate::kindle::KindleFormat]) -> &'static str {
    use crate::kindle::KindleFormat;
    match formats {
        [] => "epub",
        [KindleFormat::Dual] => "mobi",
        [KindleFormat::Mobi7] => "mobi7",
        [KindleFormat::Kf8] => "azw3",
        _ => "all",
    }
}

/// 存档内的图片封面：MIME + 原始字节。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCover {
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// 项目存档。`encoding`/`newline` 用小写标签字符串保存（见 [`encoding_label`]），
/// 便于人工查看与跨版本演进。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    /// 源 txt 的路径（仅记录，加载时不读取源文件）。
    #[serde(default)]
    pub source_path: Option<String>,
    /// 源编码标签，如 `utf-8`、`utf-8-bom`、`utf-16le`、`gb18030`、`big5`。
    pub encoding: String,
    /// 源换行标签：`lf`、`crlf`、`cr`。
    pub newline: String,
    pub book: OwnedBook,
    #[serde(default)]
    pub rules: RuleLibrary,
    /// 旧项目缺少此字段时不启用任何整理步骤。
    #[serde(default)]
    pub plan: Plan,
    /// 可选视图状态（光标/选区/滚动等），由 UI 层自定义结构，核心只透传。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_state: Option<serde_json::Value>,
    /// 附加工作现场（词对/拼音定义、封面、字体引用、导出配置）。
    #[serde(default, skip_serializing_if = "ProjectExtras::is_empty")]
    pub extras: ProjectExtras,
}

/// 词法规范化路径：去掉 `.`、就地消解 `..`（不触碰文件系统、不解符号链接），
/// 使相对资源基准与项目目录拼接后得到稳定可比较的路径。
/// 词法归一（不触碰文件系统、不解析符号链接）：拼 `.`、消 `..`。
/// NG-162（五轮）：公开供桌面恢复保护统一文件身份比较（相对/绝对/别名）。
pub fn lexical_clean(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 资源基准目录的统一解析（桌面、CLI、批处理共用，NG-098）：
/// 1. 手动重新定位优先——相对路径以**项目文件所在目录**解析（绝不依赖进程 CWD），
///    目录仍存在才生效，失效回退自动定位；
/// 2. 否则用存档记录的源 TXT 所在目录（相对源路径同样按项目目录解析，仍存在时）；
/// 3. 否则退回项目文件所在目录。
///
/// [`Project::resource_base`] 与桌面 `image_base` 均委托本函数，避免同一项目在
/// 不同入口因相对路径基准不同而得到不同插图结果。
pub fn resolve_resource_base(
    project_path: &Path,
    manual: Option<&Path>,
    source: Option<&Path>,
) -> PathBuf {
    let project_dir = project_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    if let Some(dir) = manual {
        let dir = if dir.is_absolute() {
            dir.to_path_buf()
        } else {
            lexical_clean(&project_dir.join(dir))
        };
        if dir.is_dir() {
            return dir;
        }
    }
    if let Some(src) = source {
        let src = if src.is_absolute() {
            src.to_path_buf()
        } else {
            project_dir.join(src)
        };
        if let Some(dir) = src.parent().filter(|p| !p.as_os_str().is_empty()) {
            if dir.is_dir() {
                return dir.to_path_buf();
            }
        }
    }
    project_dir
}

/// 首次创建项目时把相对源路径解析为基于调用时工作目录的绝对路径（NG-017）。
/// 用户输入的相对 TXT 路径相对于进程 CWD，而非目标存档目录；解析为绝对后
/// 落盘，resource_base() 再按绝对源路径定位插图，跨目录另存不漂移、不误嵌同名图。
/// 绝对路径与带根路径原样保留；无法取得 CWD 时退回原值。
fn absolute_source_path(p: &Path) -> PathBuf {
    if p.is_absolute() || p.has_root() {
        return p.to_path_buf();
    }
    match std::env::current_dir() {
        Ok(cwd) => lexical_clean(&cwd.join(p)),
        Err(_) => p.to_path_buf(),
    }
}

/// 解析项目内记录的相对资源路径（字体等）：相对路径以项目目录为基准，
/// 绝对路径原样返回（NG-028：CLI 与桌面同一语义，不依赖进程 CWD）。
pub fn resolve_project_path(path: &str, project_dir: Option<&Path>) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        project_dir
            .map(|d| d.join(p))
            .unwrap_or_else(|| p.to_path_buf())
    }
}

/// 把项目内记录的资源路径（字体/源稿）**真正绝对化**（R14/NG-065/086）：
/// 相对路径以项目目录为基准拼接（[`resolve_project_path`]）后，存在的资源
/// canonicalize（解析符号链接/Windows 短名）；不存在或项目目录本身相对（相对
/// 参数启动）时按进程 CWD 补全为绝对。避免另存/恢复时相对资源漂移到新目录或
/// 配置目录。CLI 与桌面共用同一语义。
/// NG-154（五轮）：**词法绝对化**——只拼接项目目录并消 `.`/`..`，**不解析
/// 符号链接**。用于源路径/资源基准等「逻辑路径」的归一：用户打开
/// bundle/a.txt（符号链接 → original/a.txt）时，资源解释基准是 bundle/
/// （用户所见目录），物理路径仅供文件身份判断（canonicalize）。与
/// [`absolutize_resource`]（解析链接的物理归一）区分使用。
pub fn lexical_absolutize(path: &str, project_dir: Option<&Path>) -> PathBuf {
    let joined = resolve_project_path(path, project_dir);
    if joined.is_absolute() {
        lexical_clean(&joined)
    } else {
        match std::env::current_dir() {
            Ok(cwd) => lexical_clean(&cwd.join(&joined)),
            Err(_) => joined,
        }
    }
}

pub fn absolutize_resource(path: &str, project_dir: Option<&Path>) -> PathBuf {
    let joined = resolve_project_path(path, project_dir);
    if let Ok(c) = fs::canonicalize(&joined) {
        return c;
    }
    if joined.is_absolute() {
        joined
    } else {
        match std::env::current_dir() {
            Ok(cwd) => lexical_clean(&cwd.join(&joined)),
            Err(_) => joined,
        }
    }
}

/// 编码 + BOM 状态对应的存档标签。
pub fn encoding_label(meta: EncodingMeta) -> &'static str {
    match meta.encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => {
            if meta.has_bom {
                "utf-8-bom"
            } else {
                "utf-8"
            }
        }
        Encoding::Utf16Le => {
            if meta.has_bom {
                "utf-16le-bom"
            } else {
                "utf-16le"
            }
        }
        Encoding::Utf16Be => {
            if meta.has_bom {
                "utf-16be-bom"
            } else {
                "utf-16be"
            }
        }
        Encoding::Gb18030 => "gb18030",
        Encoding::Big5 => "big5",
    }
}

/// 存档标签解析回编码元数据；未知标签报错。
pub fn parse_encoding_label(label: &str) -> Result<EncodingMeta> {
    let (encoding, has_bom) = match label {
        "utf-8" => (Encoding::Utf8, false),
        "utf-8-bom" => (Encoding::Utf8Bom, true),
        "utf-16le" => (Encoding::Utf16Le, false),
        "utf-16le-bom" => (Encoding::Utf16Le, true),
        "utf-16be" => (Encoding::Utf16Be, false),
        "utf-16be-bom" => (Encoding::Utf16Be, true),
        "gb18030" => (Encoding::Gb18030, false),
        "big5" => (Encoding::Big5, false),
        other => {
            return Err(Error::Book(format!("未知的项目编码标签: {other}")));
        }
    };
    Ok(EncodingMeta { encoding, has_bom })
}

pub fn newline_label(nl: Newline) -> &'static str {
    match nl {
        Newline::Lf => "lf",
        Newline::CrLf => "crlf",
        Newline::Cr => "cr",
    }
}

impl Project {
    /// 从解码后的源文本（换行尚未归一化）与规则库构造项目。
    /// 先探测并记录源换行，再归一为 LF 分章；`meta` 来自严格解码。
    pub fn from_source_text(
        text: &str,
        title: &str,
        author: Option<&str>,
        rules: RuleLibrary,
        meta: EncodingMeta,
        source_path: Option<&Path>,
    ) -> Result<Self> {
        let newline = text::detect_newline(text);
        let normalized = text::normalize_to_lf(text);
        let book = OwnedBook::from_text(&normalized, title, author, None)?;
        Ok(Self::from_book(
            book,
            rules,
            Plan::default(),
            meta,
            newline,
            source_path,
        ))
    }

    /// 直接存入已确认的章节、目录名与层级，不拼接文本、不重新分章。
    pub fn from_book(
        book: OwnedBook,
        rules: RuleLibrary,
        plan: Plan,
        meta: EncodingMeta,
        newline: Newline,
        source_path: Option<&Path>,
    ) -> Self {
        Self {
            version: PROJECT_VERSION,
            source_path: source_path.map(|p| absolute_source_path(p).display().to_string()),
            encoding: encoding_label(meta).to_owned(),
            newline: newline_label(newline).to_owned(),
            book,
            rules,
            plan,
            view_state: None,
            extras: ProjectExtras::default(),
        }
    }

    fn validate(&self) -> Result<()> {
        // 方案是可编辑的草稿；保存或恢复正文不执行它。步骤冲突由 Plan::apply
        // 的前置校验拒绝，保留原值才能让用户在恢复后继续调整。
        validate_fields(
            self.version,
            self.book.chapters.len(),
            &self.encoding,
            &self.newline,
        )
    }

    fn write_temp(&self, path: &Path) -> Result<tempfile::NamedTempFile> {
        write_json_temp(&self.to_json()?, path)
    }

    /// 落盘前归一相对源路径（P0-05）；绝对路径不克隆。
    fn write_temp_normalized(&self, path: &Path) -> Result<tempfile::NamedTempFile> {
        if let Some(n) = normalize_source_path(self.source_path.as_deref(), path) {
            let mut p = self.clone();
            p.source_path = Some(n);
            return p.write_temp(path);
        }
        self.write_temp(path)
    }

    /// 原子保存：父目录自动创建；先写同目录临时文件再改名覆盖目标，
    /// 中途失败不损坏已有存档。允许覆盖项目文件本身。
    /// 相对源路径在落盘前归一为基于项目目录的绝对路径（P0-05），
    /// 避免换机器/换启动目录后资源解析漂移到进程 CWD。
    pub fn save(&self, path: &Path) -> Result<()> {
        self.write_temp_normalized(path)?
            .persist(path)
            .map_err(|e| e.error)?;
        Ok(())
    }

    /// 原子**新建**存档：绝不覆盖任何已有文件（persist_noclobber）。用于 CLI 另存
    /// 等禁止覆盖的新建场景——最终落盘时原子拒绝覆盖，而非依赖提前 try_exists
    /// 检查（检查与写入之间存在并发覆盖窗口）。目标已存在即失败。
    pub fn save_new(&self, path: &Path) -> Result<()> {
        self.write_temp_normalized(path)?
            .persist_noclobber(path)
            .map_err(|e| e.error)?;
        Ok(())
    }

    /// 只读指定的项目存档并校验，绝不打开其中记录的源文件。
    pub fn load(path: &Path) -> Result<Self> {
        Self::from_json(&fs::read_to_string(path)?)
    }

    /// 源编码元数据，可直接用于 [`crate::text::encode`] 回写。
    pub fn encoding_meta(&self) -> Result<EncodingMeta> {
        parse_encoding_label(&self.encoding)
    }

    /// 源换行风格。
    pub fn newline_kind(&self) -> Result<Newline> {
        match self.newline.as_str() {
            "lf" => Ok(Newline::Lf),
            "crlf" => Ok(Newline::CrLf),
            "cr" => Ok(Newline::Cr),
            other => Err(Error::Book(format!("未知的项目换行标签: {other}"))),
        }
    }

    /// 插图等资源的基准目录：优先使用存档记录的源 TXT 所在目录（仍存在时），
    /// 否则退回项目文件所在目录。项目另存到其他目录后，资源解析不随存档漂移。
    /// 相对源路径以项目文件所在目录解析，绝不依赖进程当前目录（P0-05）。
    /// 桌面、CLI 与批处理共用本方法，避免同一项目在不同入口得到不同插图结果。
    pub fn resource_base(&self, project_path: &Path) -> PathBuf {
        resolve_resource_base(
            project_path,
            self.extras.resource_base.as_deref().map(Path::new),
            self.source_path.as_deref().map(Path::new),
        )
    }

    /// 拼接书籍文本并按存档记录的源换行还原（LF 规范文本 → 源风格）。
    pub fn source_text(&self) -> Result<String> {
        Ok(text::restore_newline(
            &self.book.to_text(),
            self.newline_kind()?,
        ))
    }

    pub fn to_json(&self) -> Result<String> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(|e| Error::Book(format!("项目序列化失败: {e}")))
    }

    pub fn from_json(s: &str) -> Result<Self> {
        let mut project: Self =
            serde_json::from_str(s).map_err(|e| Error::Book(format!("项目 JSON 解析失败: {e}")))?;
        // 旧版本存档加载即迁移到当前版本（V1→V2：补齐章节 ID、默认 extras/plan），
        // 保存时统一写当前版本，避免旧版本号在往返中滞留；高于当前支持的版本仍拒绝。
        if project.version < PROJECT_VERSION {
            project.version = PROJECT_VERSION;
        }
        project.validate()?;
        // 旧存档无章节 ID：加载时补齐，折叠等跨修订引用才稳定。
        project.book.ensure_ids();
        // NG-107：旧存档规则库无稳定 ID：加载时补齐，规则编辑按 ID 定位目标。
        project.rules.ensure_rule_ids();
        Ok(project)
    }
}

/// 项目字段校验（拥有与借用视图共用）：版本、章节非空、编码/换行标签合法。
fn validate_fields(version: u32, chapters: usize, encoding: &str, newline: &str) -> Result<()> {
    if version > PROJECT_VERSION {
        return Err(Error::Book(format!(
            "项目版本 {version} 高于当前支持的 {PROJECT_VERSION}，请升级 Novel-Genius"
        )));
    }
    if chapters == 0 {
        return Err(Error::Book("项目至少须有一个章节".into()));
    }
    parse_encoding_label(encoding)?;
    match newline {
        "lf" | "crlf" | "cr" => Ok(()),
        other => Err(Error::Book(format!("未知的项目换行标签: {other}"))),
    }
}

/// 原子写临时文件（拥有与借用视图共用）：同目录临时文件，落盘后由调用方改名。
fn write_json_temp(json: &str, path: &Path) -> Result<tempfile::NamedTempFile> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(json.as_bytes())?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    Ok(temp)
}

/// 相对源路径归一为基于存档目录的绝对路径（P0-05）；绝对路径返回 None 不改写。
/// 带根路径（Unix `/tmp/…`、Windows `\tmp\…` 或盘符路径）一律视为绝对：
/// Windows 上 `is_relative()` 对无盘符的根路径返回 true，若误判为相对会把它
/// 拼到存档目录甚至当前盘符下（跨平台 CI 回归）。
/// 桌面另存后用它同步内存中的源路径与落盘存档一致（NG-113）。
pub fn normalize_source_path(source: Option<&str>, path: &Path) -> Option<String> {
    let s = source.filter(|s| {
        let p = Path::new(s);
        p.is_relative() && !p.has_root()
    })?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let joined = dir.join(s);
    Some(
        joined
            .canonicalize()
            .unwrap_or(joined)
            .display()
            .to_string(),
    )
}

/// 恢复快照的小型随行数据（报告 §7.4）：书稿以共享快照单独传递，
/// 自动保存只克隆配置，不再每次克隆整本书。
#[derive(Clone, Debug)]
pub struct RecoveryParts {
    pub source_path: Option<String>,
    pub encoding: String,
    pub newline: String,
    pub rules: RuleLibrary,
    pub plan: Plan,
    pub view_state: Option<serde_json::Value>,
    pub extras: ProjectExtras,
}

/// 借用项目视图（报告 §7.4）：字段名与序列化行为与 [`Project`] 完全一致，
/// 校验/原子写/源路径归一复用同一套规则，自动恢复存档不再克隆全书。
#[derive(Clone, Serialize)]
pub struct ProjectRef<'a> {
    pub version: u32,
    pub source_path: Option<String>,
    pub encoding: String,
    pub newline: String,
    pub book: &'a OwnedBook,
    pub rules: &'a RuleLibrary,
    pub plan: &'a Plan,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_state: Option<&'a serde_json::Value>,
    #[serde(skip_serializing_if = "ProjectExtras::is_empty")]
    pub extras: &'a ProjectExtras,
}

impl<'a> ProjectRef<'a> {
    pub fn new(book: &'a OwnedBook, parts: &'a RecoveryParts) -> Self {
        Self {
            version: PROJECT_VERSION,
            source_path: parts.source_path.clone(),
            encoding: parts.encoding.clone(),
            newline: parts.newline.clone(),
            book,
            rules: &parts.rules,
            plan: &parts.plan,
            view_state: parts.view_state.as_ref(),
            extras: &parts.extras,
        }
    }

    pub fn to_json(&self) -> Result<String> {
        validate_fields(
            self.version,
            self.book.chapters.len(),
            &self.encoding,
            &self.newline,
        )?;
        serde_json::to_string_pretty(self).map_err(|e| Error::Book(format!("项目序列化失败: {e}")))
    }

    fn write_temp(&self, path: &Path) -> Result<tempfile::NamedTempFile> {
        write_json_temp(&self.to_json()?, path)
    }

    /// 落盘前归一相对源路径（P0-05）；借用视图克隆只复制配置，不复制书稿。
    fn write_temp_normalized(&self, path: &Path) -> Result<tempfile::NamedTempFile> {
        let mut view = self.clone();
        if let Some(n) = normalize_source_path(self.source_path.as_deref(), path) {
            view.source_path = Some(n);
        }
        view.write_temp(path)
    }

    /// 原子保存，行为与 [`Project::save`] 一致（含 P0-05 源路径归一）。
    pub fn save(&self, path: &Path) -> Result<()> {
        self.write_temp_normalized(path)?
            .persist(path)
            .map_err(|e| e.error)?;
        Ok(())
    }
}

/// 跨平台配置目录（macOS `~/Library/Application Support`，Windows `%APPDATA%`，其余 `~/.config`）。
pub fn config_dir() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(std::path::PathBuf::from);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let base = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config"));
    // 配置变量为空或相对路径时不能回退到工作目录写用户数据。
    base.filter(|b| b.is_absolute())
        .map(|b| b.join("novel-genius"))
}

/// 旧版单一恢复路径，仅供兼容。新会话请使用 [`Recovery`]。
pub fn recovery_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("recovery.ngproj"))
}

/// 一本书的一次编辑会话。换书时新建；后台保存任务克隆同一个句柄。
#[derive(Clone, Debug)]
pub struct Recovery {
    state: Arc<Mutex<RecoveryState>>,
}

#[derive(Debug)]
struct RecoveryState {
    path: Option<PathBuf>,
    highest_seen: u64,
    committed: Option<u64>,
}

fn recovery_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let stamp = std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_nanos();
    format!("recovery-{}-{stamp}-{id}.ngproj", std::process::id())
}

impl Default for Recovery {
    fn default() -> Self {
        Self::new()
    }
}

impl Recovery {
    /// NG-136（三轮）：当前活动会话的恢复存档路径——删除保护据此区分「当前
    /// 书稿的活副本」与「历史恢复存档」。
    pub fn path(&self) -> Option<PathBuf> {
        self.state.lock().unwrap().path.clone()
    }

    /// 仅分配路径，打开书时不创建、覆盖或删除任何文件。
    pub fn new() -> Self {
        Self::in_dir(config_dir())
    }

    /// 指定配置目录创建恢复会话（测试与可移植模式用）；不触碰文件系统。
    pub fn in_dir(dir: Option<PathBuf>) -> Self {
        Self {
            state: Arc::new(Mutex::new(RecoveryState {
                path: dir.map(|d| d.join(recovery_name())),
                highest_seen: 0,
                committed: None,
            })),
        }
    }

    /// 序号按编辑顺序分配（可从 0 开始），而不是按后台任务的启动顺序。
    /// 失败允许同序号重试，但不接受更早的快照或重复提交。
    pub fn save(&self, sequence: u64, snapshot: &Project) -> Result<()> {
        self.save_inner(
            sequence,
            |p| snapshot.write_temp_normalized(p),
            |p| snapshot.save(p),
        )
    }

    /// 借用视图保存（报告 §7.4）：自动恢复存档不再克隆全书。
    pub fn save_parts(&self, sequence: u64, book: &OwnedBook, parts: &RecoveryParts) -> Result<()> {
        let view = ProjectRef::new(book, parts);
        self.save_inner(
            sequence,
            |p| view.write_temp_normalized(p),
            |p| view.save(p),
        )
    }

    fn save_inner(
        &self,
        sequence: u64,
        write_temp: impl Fn(&Path) -> Result<tempfile::NamedTempFile>,
        save: impl Fn(&Path) -> Result<()>,
    ) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Book("恢复会话锁已损坏".into()))?;
        if sequence < state.highest_seen || state.committed == Some(sequence) {
            return Err(Error::Edit(format!("恢复快照序号 {sequence} 已过期或重复")));
        }
        state.highest_seen = sequence;
        let first = state.committed.is_none();
        let path = state
            .path
            .as_mut()
            .ok_or_else(|| Error::Book("无法确定恢复存档配置目录".into()))?;
        if first {
            // PID 可能被系统复用。首次发布必须原子地拒绝覆盖，不能先 exists 再改名。
            let mut temp = write_temp(path)?;
            loop {
                match temp.persist_noclobber(&*path) {
                    Ok(_) => break,
                    Err(e) if e.error.kind() == ErrorKind::AlreadyExists => {
                        path.set_file_name(recovery_name());
                        temp = e.file;
                    }
                    Err(e) => return Err(e.error.into()),
                }
            }
        } else {
            save(path)?;
        }
        state.committed = Some(sequence);
        Ok(())
    }
}

/// 从新到旧列出恢复候选（含旧版），不读取正文、不跟随符号链接，也不清理文件。
/// 由调用方显式 [`Project::load`]，以便将损坏的存档及错误展示给用户。
pub fn recoveries() -> Vec<PathBuf> {
    let Some(dir) = config_dir() else {
        eprintln!("无法确定恢复存档配置目录");
        return Vec::new();
    };
    recoveries_in(&dir)
}

/// 枚举指定目录内的恢复存档（新→旧）；供测试与可移植模式使用。
pub fn recoveries_in(dir: &Path) -> Vec<PathBuf> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            if e.kind() != ErrorKind::NotFound {
                eprintln!("无法枚举恢复存档 {}: {e}", dir.display());
            }
            return Vec::new();
        }
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                eprintln!("无法读取恢复目录项: {e}");
                continue;
            }
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name != "recovery.ngproj"
            && !(name.starts_with("recovery-") && name.ends_with(".ngproj"))
        {
            continue;
        }
        match entry.metadata() {
            Ok(meta) if meta.is_file() => files.push((meta.modified().ok(), entry.path())),
            Ok(_) => (),
            Err(e) => eprintln!("无法读取恢复存档属性 {name}: {e}"),
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    files.into_iter().map(|(_, path)| path).collect()
}

/// 恢复存档摘要：只读文件头与属性，不加载全书正文，供列表展示。
#[derive(Debug, Clone)]
pub struct RecoveryInfo {
    pub path: PathBuf,
    /// 从存档头部解析的书名（解析失败为 None，仍显示文件名）。
    pub title: Option<String>,
    pub modified: Option<std::time::SystemTime>,
    pub bytes: u64,
}

/// 列出恢复候选的摘要（新→旧）。标题取 JSON 头部 `"title"` 字段
/// （书稿正文之前），避免为展示列表读取几十 MB 的全文。
pub fn recovery_infos() -> Vec<RecoveryInfo> {
    summarize_recoveries(recoveries())
}

fn summarize_recoveries(paths: Vec<PathBuf>) -> Vec<RecoveryInfo> {
    paths
        .into_iter()
        .map(|path| {
            let meta = fs::metadata(&path).ok();
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            let bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let title = fs::File::open(&path).ok().and_then(|mut f| {
                use std::io::Read;
                let mut buf = vec![0u8; 16 * 1024];
                let n = f.read(&mut buf).ok()?;
                let head = String::from_utf8_lossy(&buf[..n]);
                parse_head_title(&head)
            });
            RecoveryInfo {
                path,
                title,
                modified,
                bytes,
            }
        })
        .collect()
}

/// 从存档 JSON 头部提取 book.title；只处理字符串转义，不做完整解析。
fn parse_head_title(head: &str) -> Option<String> {
    let key = head.find("\"title\"")?;
    let rest = &head[key + "\"title\"".len()..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                other => out.push(other),
            },
            _ => out.push(c),
        }
    }
    None
}

/// 最近文件列表路径。
pub fn recent_path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("recent.json"))
}

/// 读取最近打开的文件路径（最多 10 条，新→旧）。
pub fn load_recent() -> Vec<String> {
    let Some(p) = recent_path() else {
        return Vec::new();
    };
    fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// 记录一次打开（去重、置顶、截断 10 条）。失败静默。
pub fn push_recent(path: &str) {
    let Some(p) = recent_path() else { return };
    let mut list = load_recent();
    list.retain(|x| x != path);
    list.insert(0, path.to_owned());
    list.truncate(10);
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(s) = serde_json::to_string(&list) {
        let _ = fs::write(p, s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rulelib::RuleEntry;

    fn sample() -> Project {
        let mut rules = RuleLibrary::default();
        rules.rules.push(RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "替换".into(),
            pattern: "甲".into(),
            replacement: Some("乙".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        rules.literals.push("广告".into());
        let meta = EncodingMeta {
            encoding: Encoding::Utf8,
            has_bom: false,
        };
        Project::from_source_text(
            "第1章 起\r\n甲\r\n第2章 承\r\n乙\r\n",
            "书",
            Some("作者"),
            rules,
            meta,
            Some(Path::new("/tmp/样例.txt")),
        )
        .unwrap()
    }

    /// NG-107：旧版项目存档的规则库无 id 字段——from_json 加载时补齐稳定 ID。
    #[test]
    fn old_project_rules_get_stable_ids() {
        let json = sample().to_json().unwrap();
        // 剥离 rules 内的 id 字段，模拟旧版存档。
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        for r in v["rules"]["rules"].as_array_mut().unwrap() {
            r.as_object_mut().unwrap().remove("id");
        }
        let loaded = Project::from_json(&v.to_string()).unwrap();
        assert!(
            loaded.rules.rules.iter().all(|r| r.id != 0),
            "旧存档规则加载后必须持有稳定 ID"
        );
    }

    /// R12 6.1：save_new 原子拒覆盖——目标已存在即失败，原文件不变；
    /// 模拟并发另存：两个进程都通过 try_exists 检查后，后落盘者仍被拒绝。
    #[test]
    fn save_new_refuses_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.ngproj");
        let first = sample();
        first.save_new(&path).unwrap(); // 新建成功
        let original = fs::read(&path).unwrap();
        // 另一份不同书稿试图另存到同一目标（并发窗口后的落盘）：须失败。
        let mut second = sample();
        second.book.title = "另一书".into();
        assert!(
            second.save_new(&path).is_err(),
            "save_new 须拒绝覆盖已有目标"
        );
        assert_eq!(fs::read(&path).unwrap(), original, "原项目须未被覆盖");
        assert_eq!(Project::load(&path).unwrap().book.title, "书");
        // save（正式保存）仍允许覆盖。
        second.save(&path).unwrap();
        assert_eq!(Project::load(&path).unwrap().book.title, "另一书");
    }

    #[test]
    fn save_load_round_trip_and_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("a.ngproj");
        let mut project = sample();
        project.view_state = Some(serde_json::json!({"cursor": 3}));
        project.save(&path).unwrap(); // 父目录自动创建
        let back = Project::load(&path).unwrap();
        assert_eq!(back.version, PROJECT_VERSION);
        assert_eq!(back.source_path.as_deref(), Some("/tmp/样例.txt"));
        assert_eq!(back.encoding, "utf-8");
        assert_eq!(back.newline, "crlf");
        assert_eq!(back.book.to_text(), project.book.to_text());
        assert_eq!(back.book.title, "书");
        assert_eq!(back.book.author.as_deref(), Some("作者"));
        assert_eq!(back.rules.rules.len(), 1);
        assert_eq!(back.rules.literals, vec!["广告".to_owned()]);
        assert_eq!(back.view_state, Some(serde_json::json!({"cursor": 3})));
        assert_eq!(
            back.source_text().unwrap(),
            "第1章 起\r\n甲\r\n第2章 承\r\n乙\r\n"
        );
        assert_eq!(
            back.encoding_meta().unwrap(),
            EncodingMeta {
                encoding: Encoding::Utf8,
                has_bom: false,
            }
        );
        // 覆盖保存同样走原子写。
        project.book.title = "新书名".into();
        project.save(&path).unwrap();
        assert_eq!(Project::load(&path).unwrap().book.title, "新书名");
    }

    #[test]
    fn recovery_preserves_manual_book_plan_rules_and_source_format() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("不存在.txt");
        let mut book = OwnedBook::split_by_length("甲\n乙\n丙\n", "书", None, 2).unwrap();
        book.chapters[0].title = "手工目录名".into();
        book.chapters[0].level = 0;
        book.chapters[1].body.clear(); // 允许个别空正文，不能丢掉手工边界。
        let rules = sample().rules;
        let plan = Plan::standard();
        let meta = EncodingMeta {
            encoding: Encoding::Utf16Be,
            has_bom: true,
        };
        let project = Project::from_book(
            book.clone(),
            rules.clone(),
            plan.clone(),
            meta,
            Newline::Cr,
            Some(&source),
        );
        let recovery = Recovery::in_dir(Some(dir.path().to_owned()));
        recovery.save(0, &project).unwrap();
        let paths = recoveries_in(dir.path());
        assert_eq!(paths.len(), 1);
        let back = Project::load(&paths[0]).unwrap();
        assert_eq!(back.book, book);
        assert_eq!(back.rules.to_json().unwrap(), rules.to_json().unwrap());
        assert_eq!(back.plan, plan);
        assert_eq!(back.encoding_meta().unwrap(), meta);
        assert_eq!(back.source_text().unwrap(), "甲\r丙\r");
        assert_eq!(back.source_path.as_deref(), source.to_str());
        assert!(!source.exists());
    }

    #[test]
    fn legacy_and_colliding_recoveries_survive_multiple_sessions() {
        use std::time::{Duration, UNIX_EPOCH};

        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let legacy = dir.join("recovery.ngproj");
        let mut old = serde_json::to_value(sample()).unwrap();
        old.as_object_mut().unwrap().remove("plan");
        fs::write(&legacy, old.to_string()).unwrap();
        fs::File::options()
            .write(true)
            .open(&legacy)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))
            .unwrap();
        fs::write(dir.join("other.ngproj"), "非恢复项目").unwrap();
        fs::create_dir(dir.join("recovery-dir.ngproj")).unwrap();
        let first = Recovery::in_dir(Some(dir.to_owned()));
        let second = Recovery::in_dir(Some(dir.to_owned()));
        assert_eq!(recoveries_in(dir), std::slice::from_ref(&legacy));
        // 模拟旧进程占用了相同的 PID 和会话序号；即使损坏也不能覆盖或隐藏。
        let collision = first.state.lock().unwrap().path.clone().unwrap();
        fs::write(&collision, "{").unwrap();
        let mut p = sample();
        first.save(1, &p).unwrap();
        p.book.title = "另一本书".into();
        second.save(1, &p).unwrap();
        p.book.title = "第一本的后续编辑".into();
        first.save(2, &p).unwrap();
        let paths = recoveries_in(dir);
        assert_eq!(paths.len(), 4);
        assert_eq!(paths.last(), Some(&legacy));
        assert_eq!(Project::load(&legacy).unwrap().plan, Plan::default());
        assert!(paths.contains(&collision));
        assert!(Project::load(&collision).is_err());
        assert_eq!(fs::read_to_string(&collision).unwrap(), "{");
        let titles: Vec<_> = paths
            .iter()
            .filter_map(|path| Project::load(path).ok().map(|p| p.book.title))
            .collect();
        assert!(titles.contains(&"第一本的后续编辑".to_string()));
        assert!(titles.contains(&"另一本书".to_string()));
    }

    #[test]
    fn recovery_clones_serialize_and_reject_late_or_duplicate_writes() {
        let dir = tempfile::tempdir().unwrap();
        let recovery = Recovery::in_dir(Some(dir.path().to_owned()));
        let p = sample();
        std::thread::scope(|scope| {
            for sequence in 1..=8 {
                let handle = recovery.clone();
                let mut snapshot = p.clone();
                snapshot.book.title = sequence.to_string();
                scope.spawn(move || match handle.save(sequence, &snapshot) {
                    Ok(()) => (),
                    Err(Error::Edit(_)) if sequence < 8 => (),
                    Err(e) => panic!("{e}"),
                });
            }
        });
        assert!(recovery.save(7, &p).is_err());
        assert!(recovery.clone().save(8, &p).is_err());
        let paths = recoveries_in(dir.path());
        assert_eq!(paths.len(), 1);
        assert_eq!(Project::load(&paths[0]).unwrap().book.title, "8");
    }

    /// §7.4：借用视图（save_parts）与整本克隆（save）必须产出逐字节一致的存档，
    /// 且共用同一套序号防护与源路径归一。
    #[test]
    fn recovery_parts_round_trip_matches_owned_save_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = sample();
        p.view_state = Some(serde_json::json!({"selected": 1, "reading_page": 2}));
        p.extras.review_pairs.push(("错".into(), "对".into()));
        p.extras.embed_font = Some(true);
        let parts = RecoveryParts {
            source_path: p.source_path.clone(),
            encoding: p.encoding.clone(),
            newline: p.newline.clone(),
            rules: p.rules.clone(),
            plan: p.plan.clone(),
            view_state: p.view_state.clone(),
            extras: p.extras.clone(),
        };
        let owned_path = dir.path().join("owned.ngproj");
        p.save(&owned_path).unwrap();
        let recovery = Recovery::in_dir(Some(dir.path().to_owned()));
        recovery.save_parts(0, &p.book, &parts).unwrap();
        let paths = recoveries_in(dir.path());
        assert_eq!(paths.len(), 1);
        assert_eq!(
            fs::read_to_string(&paths[0]).unwrap(),
            fs::read_to_string(&owned_path).unwrap()
        );
        let back = Project::load(&paths[0]).unwrap();
        assert_eq!(back.book, p.book);
        assert_eq!(back.view_state, p.view_state);
        assert_eq!(back.extras.review_pairs, p.extras.review_pairs);
        // 序号防护对借用视图同样生效：重复提交与过期快照被拒绝。
        assert!(recovery.save_parts(0, &p.book, &parts).is_err());
        let mut older = p.clone();
        older.book.title = "过期".into();
        recovery.save_parts(1, &older.book, &parts).unwrap();
        assert!(recovery.save_parts(0, &p.book, &parts).is_err());
        assert_eq!(Project::load(&paths[0]).unwrap().book.title, "过期");
    }

    /// §7.4：借用视图保存同样执行 P0-05 相对源路径归一。
    #[test]
    fn rooted_source_path_is_never_rewritten_on_any_platform() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.ngproj");
        // Unix 绝对路径在 Windows 上 is_relative() 为 true，但带根不得改写
        // （否则被拼到当前盘符下，跨平台 CI 回归）。
        assert_eq!(normalize_source_path(Some("/tmp/样例.txt"), &archive), None);
        if cfg!(windows) {
            assert_eq!(
                normalize_source_path(Some(r"\tmp\样例.txt"), &archive),
                None
            );
            assert_eq!(
                normalize_source_path(Some(r"C:\tmp\样例.txt"), &archive),
                None
            );
        }
        // 真相对路径仍按存档目录归一为绝对路径。
        let n = normalize_source_path(Some("稿件/样例.txt"), &archive).unwrap();
        assert!(Path::new(&n).is_absolute(), "{n}");
        assert!(n.ends_with("样例.txt"), "{n}");
    }

    #[test]
    fn relative_source_path_resolves_against_cwd_not_archive_dir() {
        // NG-017：首次输入的相对路径相对调用时 CWD，而非目标存档目录。
        let dir = tempfile::tempdir().unwrap();
        let cwd = std::env::current_dir().unwrap();
        let book = OwnedBook::from_text("第1章 起\n甲\n", "书", None, None).unwrap();
        let p = Project::from_book(
            book,
            Default::default(),
            Default::default(),
            EncodingMeta {
                encoding: Encoding::Utf8,
                has_bom: false,
            },
            Newline::Lf,
            Some(Path::new("books/a.txt")),
        );
        let expected = lexical_clean(&cwd.join("books/a.txt"));
        assert_eq!(p.source_path.as_deref(), expected.to_str());
        // 另存到子目录 projects/ 后，源路径不被重新拼到存档目录下。
        let archive = dir.path().join("projects").join("a.ngproj");
        p.save(&archive).unwrap();
        let back = Project::load(&archive).unwrap();
        assert_eq!(back.source_path.as_deref(), expected.to_str());
        assert!(!back.source_path.as_deref().unwrap().contains("projects"));
    }

    #[test]
    fn resolve_project_path_uses_project_dir_not_cwd() {
        // NG-028：相对字体路径以项目目录解析，绝对路径原样。
        let base = Path::new("/proj");
        assert_eq!(
            resolve_project_path("fonts/x.ttf", Some(base)),
            Path::new("/proj/fonts/x.ttf")
        );
        assert_eq!(
            resolve_project_path("/abs/x.ttf", Some(base)),
            Path::new("/abs/x.ttf")
        );
        assert_eq!(
            resolve_project_path("fonts/x.ttf", None),
            Path::new("fonts/x.ttf")
        );
    }

    #[test]
    fn absolutize_resource_truly_absolute_and_canonicalizes() {
        // R14/NG-065/086：资源路径真正绝对化——存在 canonicalize，相对项目目录
        // 启动按 CWD 补全，另存/恢复不漂移到新目录或配置目录。
        let dir = tempfile::tempdir().unwrap();
        let font = dir.path().join("x.ttf");
        fs::write(&font, b"font").unwrap();
        let got = absolutize_resource("x.ttf", Some(dir.path()));
        assert!(got.is_absolute());
        assert_eq!(got, fs::canonicalize(&font).unwrap());
        // 绝对路径存在则 canonicalize。
        let abs = absolutize_resource(font.to_str().unwrap(), None);
        assert_eq!(abs, fs::canonicalize(&font).unwrap());
        // 相对项目目录 + 不存在资源：CWD 补全为绝对，绝不退回相对。
        let rel = absolutize_resource("fonts/missing.ttf", Some(Path::new("relproj")));
        assert!(
            rel.is_absolute(),
            "相对项目目录启动须 CWD 补全为绝对：{rel:?}"
        );
        assert!(rel.ends_with("relproj/fonts/missing.ttf"));
        // 无项目目录：相对路径按 CWD 补全为绝对。
        let none = absolutize_resource("fonts/missing.ttf", None);
        assert!(none.is_absolute());
        assert!(none.ends_with("fonts/missing.ttf"));
    }

    #[test]
    fn recovery_parts_normalizes_relative_source_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = sample();
        p.source_path = Some("稿件/样例.txt".into());
        let parts = RecoveryParts {
            source_path: p.source_path.clone(),
            encoding: p.encoding.clone(),
            newline: p.newline.clone(),
            rules: p.rules.clone(),
            plan: p.plan.clone(),
            view_state: None,
            extras: p.extras.clone(),
        };
        let recovery = Recovery::in_dir(Some(dir.path().to_owned()));
        recovery.save_parts(0, &p.book, &parts).unwrap();
        let paths = recoveries_in(dir.path());
        let back = Project::load(&paths[0]).unwrap();
        let expected = dir
            .path()
            .canonicalize()
            .unwrap()
            .join("稿件")
            .join("样例.txt");
        assert_eq!(back.source_path.as_deref(), expected.to_str());
    }

    #[test]
    fn invalid_project_or_io_failure_never_replaces_last_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let recovery = Recovery::in_dir(Some(dir.path().to_owned()));
        let p = sample();
        recovery.save(0, &p).unwrap();
        let path = recoveries_in(dir.path()).pop().unwrap();
        let mut invalid = p.clone();
        invalid.book.chapters.clear();
        assert!(Project::from_json(&serde_json::to_string(&invalid).unwrap()).is_err());
        assert!(invalid.save(&path).is_err());
        assert!(recovery.save(2, &invalid).is_err());
        assert!(recovery.save(1, &p).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), p.to_json().unwrap());
        recovery.save(2, &p).unwrap();
        assert!(Recovery::in_dir(None).save(0, &p).is_err());
        assert!(Recovery::in_dir(Some(path)).save(0, &p).is_err());
    }

    #[test]
    fn conflicting_plan_round_trips_without_blocking_new_edits_or_running() {
        let dir = tempfile::tempdir().unwrap();
        let recovery = Recovery::in_dir(Some(dir.path().to_owned()));
        let mut p = sample();
        recovery.save(1, &p).unwrap();
        p.plan.join_after = Some(40);
        p.plan.paragraph_blank_lines = Some(0);
        p.book.chapters[1].body = "最后一次输入".into();
        let path = dir.path().join("manual.ngproj");
        p.save(&path).unwrap();
        recovery.save(3, &p).unwrap();
        assert!(recovery.save(2, &sample()).is_err());
        for path in [path, recoveries_in(dir.path()).pop().unwrap()] {
            let mut restored = Project::load(&path).unwrap();
            assert_eq!(restored.plan, p.plan);
            assert!(restored.plan.apply(&mut restored.book).is_err());
            assert_eq!(restored.book, p.book);
        }
    }

    #[test]
    fn extras_round_trip_and_old_projects_default_empty() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = sample();
        p.extras.review_terms = vec!["敏感词".into(), "求月票".into()];
        p.extras.review_pairs = vec![("自已".into(), "自己".into())];
        p.extras.pinyin_pairs = vec![("dēng".into(), "灯".into())];
        p.extras.cover = Some(ProjectCover {
            mime: "image/png".into(),
            bytes: vec![1, 2, 3],
        });
        p.extras.font_path = Some("/tmp/字体.ttf".into());
        p.extras.theme = Some("webnovel".into());
        p.extras.epub_version = Some(3);
        p.extras.kindle_format = Some("mobi".into());
        let path = dir.path().join("extras.ngproj");
        p.save(&path).unwrap();
        let back = Project::load(&path).unwrap();
        assert_eq!(back.extras, p.extras);
        // 旧存档（无 extras 字段）加载缺省为空，不报错。
        let mut old = serde_json::to_value(sample()).unwrap();
        old.as_object_mut().unwrap().remove("extras");
        let old_path = dir.path().join("old.ngproj");
        fs::write(&old_path, old.to_string()).unwrap();
        let loaded = Project::load(&old_path).unwrap();
        assert!(loaded.extras.is_empty());
        // 空 extras 不写入 JSON（保持旧格式字节兼容）。
        let json = sample().to_json().unwrap();
        assert!(!json.contains("extras"));
    }

    #[test]
    fn version_one_project_still_loads_with_v2_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let contents = r#"{
            "version": 1,
            "encoding": "utf-8",
            "newline": "lf",
            "book": {"title": "旧书", "author": null, "chapters": [{"title": "第1章", "heading": null, "body": "甲\n", "level": 1}]}
        }"#;
        let path = dir.path().join("v1.ngproj");
        fs::write(&path, contents).unwrap();
        let loaded = Project::load(&path).unwrap();
        // V1 加载即迁移到当前版本（NG-012 #8），缺省 extras 为空。
        assert_eq!(loaded.version, PROJECT_VERSION);
        assert_eq!(loaded.book.title, "旧书");
        assert!(loaded.extras.is_empty());
        // 旧存档读入后无章节 ID，加载时补齐。
        assert!(loaded.book.chapters[0].id != 0);
    }

    #[test]
    fn custom_style_history_and_view_state_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = sample();
        p.extras.custom_style = Some(crate::epub_style::StyleOptions {
            font_size_percent: 120,
            line_height_percent: 190,
            margin_top_px: 8,
            indent_em: 2.0,
            paragraph_spacing_em: 0.5,
            font_family: Some("\"Kaiti SC\", serif".into()),
            theme: crate::epub_style::Theme::Custom,
        });
        push_history(&mut p.extras.history, "自动整理", "清洗 3 处");
        push_history(&mut p.extras.history, "制作电子书", "导出到 out");
        p.view_state =
            Some(serde_json::json!({"selected": 1, "reading_page": 2, "scroll_y": -120.0}));
        let path = dir.path().join("state.ngproj");
        p.save(&path).unwrap();
        let back = Project::load(&path).unwrap();
        assert_eq!(back.extras.custom_style, p.extras.custom_style);
        assert_eq!(back.extras.history.len(), 2);
        // 新→旧：最后写入的在前。
        assert_eq!(back.extras.history[0].action, "制作电子书");
        assert_eq!(back.extras.history[1].action, "自动整理");
        assert_eq!(back.view_state.as_ref().unwrap()["reading_page"], 2);
        assert!(
            (back.view_state.as_ref().unwrap()["scroll_y"]
                .as_f64()
                .unwrap()
                - (-120.0))
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn push_history_caps_at_max_and_keeps_newest() {
        let mut h = Vec::new();
        for i in 0..(MAX_HISTORY + 5) {
            push_history(&mut h, "操作", &format!("第 {i} 次"));
        }
        assert_eq!(h.len(), MAX_HISTORY);
        assert_eq!(h[0].detail, format!("第 {} 次", MAX_HISTORY + 4));
        assert_eq!(h[MAX_HISTORY - 1].detail, format!("第 {} 次", 5));
    }

    #[test]
    fn resource_base_prefers_recorded_source_dir_then_project_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let books = tmp.path().join("books");
        let projects = tmp.path().join("projects");
        fs::create_dir_all(&books).unwrap();
        fs::create_dir_all(&projects).unwrap();
        let source = books.join("a.txt");
        fs::write(&source, "第1章\n甲\n").unwrap();
        let mut p = sample();
        p.source_path = Some(source.display().to_string());
        let proj_file = projects.join("a.ngproj");
        // 项目另存到其他目录后，插图仍以记录的源 TXT 目录解析。
        assert_eq!(p.resource_base(&proj_file), books);
        // 源目录已不存在时退回项目文件所在目录。
        fs::remove_file(&source).unwrap();
        fs::remove_dir(&books).unwrap();
        assert_eq!(p.resource_base(&proj_file), projects);
        // 未记录源路径时直接使用项目目录。
        p.source_path = None;
        assert_eq!(p.resource_base(&proj_file), projects);
    }

    #[test]
    fn extras_export_mapping_round_trips_labels_for_gui_and_cli() {
        use crate::epub_style::Theme;
        use crate::kindle::KindleFormat;
        let mut e = ProjectExtras::default();
        // 缺省：Simple / V2 / 文字封面 / 格式未记录。
        assert_eq!(e.theme(), Theme::Simple);
        assert_eq!(e.version(), crate::epub::EpubVersion::V2);
        assert_eq!(e.cover(), crate::epub::Cover::Text);
        assert_eq!(e.kindle_formats(), None);
        // 主题标签往返。
        for theme in [
            Theme::Simple,
            Theme::Webnovel,
            Theme::Classic,
            Theme::Custom,
        ] {
            e.theme = Some(theme_label(theme).to_owned());
            assert_eq!(e.theme(), theme);
            assert_eq!(e.style_options().theme, theme);
        }
        // custom 样式参数随存档恢复；缺失回退默认但主题仍为 Custom。
        e.custom_style = None;
        assert_eq!(e.style_options().theme, Theme::Custom);
        let cs = crate::epub_style::StyleOptions {
            font_size_percent: 150,
            ..Default::default()
        };
        e.custom_style = Some(cs.clone());
        assert_eq!(e.style_options().font_size_percent, 150);
        // 版本。
        e.epub_version = Some(3);
        assert_eq!(e.version(), crate::epub::EpubVersion::V3);
        e.epub_version = Some(2);
        assert_eq!(e.version(), crate::epub::EpubVersion::V2);
        // 格式标签往返：mobi7 不再被误存为 all（历史 bug）。
        for kinds in [
            &[][..],
            &[KindleFormat::Dual][..],
            &[KindleFormat::Mobi7][..],
            &[KindleFormat::Kf8][..],
            &[KindleFormat::Dual, KindleFormat::Mobi7, KindleFormat::Kf8][..],
        ] {
            let label = kindle_format_label(kinds);
            e.kindle_format = Some(label.to_owned());
            assert_eq!(e.kindle_formats(), Some(kinds), "{label}");
        }
        // 未知标签回退 None，由入口自选默认。
        e.kindle_format = Some("未知".into());
        assert_eq!(e.kindle_formats(), None);
        e.theme = Some("未知".into());
        assert_eq!(e.theme(), Theme::Simple);
    }

    #[test]
    fn resource_base_manual_relocation_wins_and_falls_back_when_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let books = tmp.path().join("books");
        let assets = tmp.path().join("assets");
        let projects = tmp.path().join("projects");
        for d in [&books, &assets, &projects] {
            fs::create_dir_all(d).unwrap();
        }
        let source = books.join("a.txt");
        fs::write(&source, "第1章\n甲\n").unwrap();
        let mut p = sample();
        p.source_path = Some(source.display().to_string());
        let proj_file = projects.join("a.ngproj");
        // 手动重新定位优先于源 TXT 目录。
        p.extras.resource_base = Some(assets.display().to_string());
        assert_eq!(p.resource_base(&proj_file), assets);
        // 相对路径按项目目录解析。
        p.extras.resource_base = Some("../assets".into());
        assert_eq!(p.resource_base(&proj_file), assets);
        // 定位目录失效时回退自动定位（源目录仍在）。
        p.extras.resource_base = Some("gone".into());
        assert_eq!(p.resource_base(&proj_file), books);
        // 旧存档无此字段：serde 默认 None，行为不变。
        let json = serde_json::to_string(&p).unwrap();
        let mut back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(back.extras.resource_base.as_deref(), Some("gone"));
        back.extras.resource_base = None;
        assert_eq!(back.resource_base(&proj_file), books);
    }

    #[test]
    fn recovery_infos_show_title_without_loading_body() {
        let dir = tempfile::tempdir().unwrap();
        let recovery = Recovery::in_dir(Some(dir.path().to_owned()));
        let mut p = sample();
        p.book.title = "恢复的书名".into();
        recovery.save(0, &p).unwrap();
        let infos = summarize_recoveries(recoveries_in(dir.path()));
        assert_eq!(infos.len(), 1);
        assert_eq!(infos[0].title.as_deref(), Some("恢复的书名"));
        assert!(infos[0].bytes > 0);
        assert!(infos[0].modified.is_some());
        // 头部解析支持转义；损坏文件不 panic，标题为 None。
        assert_eq!(
            parse_head_title(r#"{"book": {"title": "甲\"乙\\丙"}}"#),
            Some("甲\"乙\\丙".to_owned())
        );
        assert_eq!(parse_head_title("{ broken"), None);
        fs::write(dir.path().join("recovery-坏.ngproj"), "{").unwrap();
        let infos = summarize_recoveries(recoveries_in(dir.path()));
        assert!(infos.iter().any(|i| i.title.is_none()));
    }

    #[test]
    fn encoding_labels_round_trip() {
        for meta in [
            EncodingMeta {
                encoding: Encoding::Utf8,
                has_bom: false,
            },
            EncodingMeta {
                encoding: Encoding::Utf8Bom,
                has_bom: true,
            },
            EncodingMeta {
                encoding: Encoding::Utf16Le,
                has_bom: false,
            },
            EncodingMeta {
                encoding: Encoding::Utf16Le,
                has_bom: true,
            },
            EncodingMeta {
                encoding: Encoding::Utf16Be,
                has_bom: false,
            },
            EncodingMeta {
                encoding: Encoding::Utf16Be,
                has_bom: true,
            },
            EncodingMeta {
                encoding: Encoding::Gb18030,
                has_bom: false,
            },
            EncodingMeta {
                encoding: Encoding::Big5,
                has_bom: false,
            },
        ] {
            assert_eq!(parse_encoding_label(encoding_label(meta)).unwrap(), meta);
        }
        // BIG5 无 BOM 变体，带 BOM 的标签不合法。
        assert!(parse_encoding_label("big5-bom").is_err());
    }

    #[test]
    fn corrupt_json_and_bad_fields_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.ngproj");
        fs::write(&path, "{ definitely not json").unwrap();
        let err = Project::load(&path).unwrap_err();
        assert!(err.to_string().contains("项目 JSON 解析失败"), "{err}");
        // 缺少必需字段。
        fs::write(&path, r#"{"version":1}"#).unwrap();
        assert!(Project::load(&path).is_err());
        // 未知编码标签。
        let mut value: serde_json::Value =
            serde_json::from_str(&sample().to_json().unwrap()).unwrap();
        value["encoding"] = serde_json::json!("big5-bom");
        fs::write(&path, value.to_string()).unwrap();
        assert!(Project::load(&path).is_err());
    }

    #[test]
    fn future_version_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("future.ngproj");
        let mut value: serde_json::Value =
            serde_json::from_str(&sample().to_json().unwrap()).unwrap();
        value["version"] = serde_json::json!(PROJECT_VERSION + 1);
        fs::write(&path, value.to_string()).unwrap();
        let err = Project::load(&path).unwrap_err();
        assert!(err.to_string().contains("项目版本"), "{err}");
    }

    /// NG-012 #8：V1 旧存档加载即迁移到当前版本（补齐章节 ID、默认 extras），
    /// 保存后重开仍为当前版本，正文逐字不变；版本号不再在往返中滞留旧值。
    #[test]
    fn v1_archive_migrates_to_current_version_on_load_and_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.ngproj");
        let mut value: serde_json::Value =
            serde_json::from_str(&sample().to_json().unwrap()).unwrap();
        value["version"] = serde_json::json!(1);
        let obj = value.as_object_mut().unwrap();
        // 移除 V2 才有的字段，模拟旧存档。
        obj.remove("extras");
        obj.remove("view_state");
        // 旧存档章节无稳定 ID。
        if let Some(chapters) = value["book"]["chapters"].as_array_mut() {
            for c in chapters {
                c["id"] = serde_json::json!(0);
            }
        }
        fs::write(&path, value.to_string()).unwrap();
        let p = Project::load(&path).unwrap();
        assert_eq!(p.version, PROJECT_VERSION, "加载即迁移到当前版本");
        assert!(!p.book.chapters.is_empty());
        assert!(
            p.book.chapters.iter().all(|c| c.id != 0),
            "旧存档章节 ID 必须补齐"
        );
        let out = dir.path().join("v2.ngproj");
        p.save(&out).unwrap();
        let back = Project::load(&out).unwrap();
        assert_eq!(back.version, PROJECT_VERSION);
        assert_eq!(back.book.to_text(), p.book.to_text(), "迁移不得改动正文");
        assert!(back.book.chapters.iter().all(|c| c.id != 0));
    }
}
