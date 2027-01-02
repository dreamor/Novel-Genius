//! 从已分章的书籍写出 EPUB 2 / EPUB 3，正文不再经过排版或清洗规则。
//!
//! [`write_epub2`] 是 [`write_epub`] 以 [`ExportOptions::epub2_default`] 调用的
//! 薄包装，输出与旧版逐字节一致；EPUB3 额外提供 `nav.xhtml`（`epub:type="toc"`）、
//! `dcterms:modified` 与图片封面 `properties="cover-image"`，NCX 兼容可开关。

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::{self, BufWriter, Seek, Write};
use std::path::Path;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::chapter::Book;
use crate::epub_style::StyleOptions;
use crate::{Error, Result};

/// 字体还要覆盖文字封面、生成的标题、导航标签和有序列表的序号。
pub(crate) fn font_text(book: &Book<'_>) -> String {
    let mut text = String::from("封面目录导航正文0123456789. ");
    text.push_str(&book.title);
    text.push_str(book.author.as_deref().unwrap_or_default());
    for chapter in &book.chapters {
        text.push_str(&chapter.title);
        text.push_str(chapter.heading.unwrap_or_default());
        text.push_str(chapter.body);
    }
    text
}

const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

/// 图片封面追加的样式：居中且随页面缩放，不影响文字封面的旧 CSS。
const IMAGE_COVER_CSS: &str = ".cover { text-align: center; margin: 0; }
.cover img { max-width: 100%; }
";

/// 嵌入字体追加的样式：声明字体族并把正文/标题指向它（后写覆盖样式表默认族）。
const FONT_CSS: &str = "@font-face { font-family: \"NovelGenius\"; src: url(font.ttf); }
body, h1, h2, p { font-family: \"NovelGenius\", serif; }
";

/// 正文插图样式：居中、随页面缩放、不超出页宽。
const ILLUSTRATION_CSS: &str = ".illustration { text-align: center; margin: 1em 0; }
.illustration img, p img { max-width: 100%; height: auto; }
";

/// 正文插图引用：`![描述](路径)`。描述可空；路径可含空格（P0-05），
/// 不含换行与右括号，首尾空白在使用处去除。
/// NG-124（二轮）：描述不得跨行——结构识别（保护/指纹/资源收集）与逐行渲染
/// 同一语法，跨行「引用」在渲染中本就不成立，不得让上一行的未闭合前缀
/// 吞并下一行合法引用。
static IMAGE_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[([^\]\n]*)\]\(([^)\n]+)\)").unwrap());

/// 行内安全子集：插图引用、白名单成对强调标签（无属性、内层无 `<`）、`<br>`。
/// 组 1/2=插图 alt/path；组 3/4/5=开标签/内层/闭标签；其余为 br。
/// 白名单外标签、带属性标签、不配对标签一律 XML 转义为字面（保 EPUB well-formed）。
static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"!\[([^\]\n]*)\]\(([^)\n]+)\)|<(em|strong|b|i|sub|sup)>([^<]*)</(em|strong|b|i|sub|sup)>|<br\s*/?>",
    )
    .unwrap()
});

/// 插图路径统一去除首尾空白：收集、清单与行内渲染共用同一键（P0-05）。
fn ref_path<'t>(cap: &regex::Captures<'t>) -> &'t str {
    cap.get(2).unwrap().as_str().trim()
}

/// 白名单成对标签名（与 INLINE 组 3/5 一致）。
const HTML_TAGS: [&str; 6] = ["em", "strong", "b", "i", "sub", "sup"];

/// 一张已解析的插图：EPUB 内 href、MIME、原始字节。
pub(crate) struct ImageItem {
    pub href: String,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

/// 全书插图集合：去重后的图片项 + 原始路径到项下标的映射。
/// NG-126（二轮）：pub 供 `write_epub_with_images` 返回实际写入 EPUB 的同一份
/// （字段保持 crate 可见）。
#[derive(Default)]
pub struct Images {
    pub(crate) items: Vec<ImageItem>,
    pub(crate) by_path: HashMap<String, usize>,
    /// 无法嵌入的插图引用（文件缺失/不可读/空文件/格式不支持/无基准目录），
    /// 按首次出现顺序去重。导出前据此明确报错，不再静默保留字面。
    pub(crate) missing: Vec<String>,
}

/// 资源内容版本清单（R13/NG-074）：插图（按原始引用路径）、字体、封面的实际内容
/// 摘要。资源变化（同名图片换内容、字体重装、封面更换）后清单变化，恢复/续跑据此
/// 判断须重做对应成品，而非默认沿用旧资源。
pub fn resource_manifest(
    book: &crate::model::OwnedBook,
    options: &ExportOptions,
) -> std::collections::BTreeMap<String, u64> {
    let images = collect_images(&book.as_book(), options.image_base.as_deref());
    resource_manifest_from_images(&images, options)
}

/// NG-126（二轮）：从**实际读取并写入 EPUB 的**插图集合构建资源清单——
/// 与打包使用同一份字节，消除「打包读 A、清单重读磁盘 B」的时间窗口；
/// 字体/封面仍取 options 的源字节（与续跑重算同一比较基准）。
pub fn resource_manifest_from_images(
    images: &Images,
    options: &ExportOptions,
) -> std::collections::BTreeMap<String, u64> {
    let mut m = std::collections::BTreeMap::new();
    for (raw, &idx) in &images.by_path {
        m.insert(
            format!("image:{raw}"),
            crate::batch::hash_bytes(&images.items[idx].bytes),
        );
    }
    if let Some(font) = &options.embed_font {
        m.insert("font".to_owned(), crate::batch::hash_bytes(font));
    }
    if let Cover::Image { bytes, .. } = &options.cover {
        m.insert("cover".to_owned(), crate::batch::hash_bytes(bytes));
    }
    m
}

/// 按扩展名给出 EPUB 核心图片 MIME；非核心类型返回 None（保留字面，不嵌入）。
fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

/// 扫描全书正文的插图引用，解析存在的核心图片并去重收集。
/// 相对路径以 `base` 解析；缺失/不支持/读失败的引用记入 `missing`
/// （渲染时保留字面文本，不丢字；导出入口会先据 `missing` 拒绝成书）。
pub(crate) fn collect_images(book: &Book<'_>, base: Option<&Path>) -> Images {
    let mut images = Images::default();
    for chapter in &book.chapters {
        let body: &str = chapter.body;
        for cap in IMAGE_REF.captures_iter(body) {
            let raw = ref_path(&cap);
            if raw.is_empty() {
                continue;
            }
            if images.by_path.contains_key(raw) || images.missing.iter().any(|m| m == raw) {
                continue;
            }
            let path = Path::new(raw);
            let resolved = if path.is_absolute() {
                Some(path.to_path_buf())
            } else {
                base.map(|base| base.join(path))
            };
            let embedded = resolved.and_then(|resolved| {
                let mime = image_mime(&resolved)?;
                let bytes = fs::read(&resolved).ok()?;
                if bytes.is_empty() {
                    return None;
                }
                let ext = resolved
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("png")
                    .to_ascii_lowercase();
                Some((mime, ext, bytes))
            });
            match embedded {
                Some((mime, ext, bytes)) => {
                    let idx = images.items.len();
                    images.items.push(ImageItem {
                        href: format!("images/img{idx}.{ext}"),
                        mime,
                        bytes,
                    });
                    images.by_path.insert(raw.to_owned(), idx);
                }
                None => images.missing.push(raw.to_owned()),
            }
        }
    }
    images
}

/// 导出前检查：返回无法嵌入的插图引用（缺失/不可读/格式不支持/无基准目录）。
/// 空列表表示全部插图引用都可嵌入（或正文根本没有插图引用）。
pub fn missing_images(book: &Book<'_>, base: Option<&Path>) -> Vec<String> {
    collect_images(book, base).missing
}

/// 插图资源清单：全部插图引用（去重、按出现顺序）及是否可嵌入，
/// 供书籍面板展示与导出前核对。
pub fn image_inventory(book: &Book<'_>, base: Option<&Path>) -> Vec<(String, bool)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for chapter in &book.chapters {
        for cap in IMAGE_REF.captures_iter(chapter.body) {
            let raw = ref_path(&cap);
            if raw.is_empty() || !seen.insert(raw.to_owned()) {
                continue;
            }
            let path = Path::new(raw);
            let resolved = if path.is_absolute() {
                Some(path.to_path_buf())
            } else {
                base.map(|b| b.join(path))
            };
            let ok = resolved.is_some_and(|p| {
                image_mime(&p).is_some() && fs::read(&p).map(|b| !b.is_empty()).unwrap_or(false)
            });
            out.push((raw.to_owned(), ok));
        }
    }
    out
}

/// 仅改写 `![描述](路径)` 引用内部的路径部分（NG-019）：按精确匹配区间替换，
/// 普通正文中恰好相同的路径字符串逐字保留。`map` 键为去除首尾空白的原路径，
/// 值为新路径；不在 map 中的引用原样保留。alt 文本与括号结构不变。
pub fn rewrite_image_refs(body: &str, map: &std::collections::HashMap<String, String>) -> String {
    let mut out = String::with_capacity(body.len());
    let mut last = 0;
    for cap in IMAGE_REF.captures_iter(body) {
        let path_g = cap.get(2).expect("IMAGE_REF 必有路径组");
        let raw = path_g.as_str().trim();
        if let Some(to) = map.get(raw) {
            out.push_str(&body[last..path_g.start()]);
            out.push_str(to);
            last = path_g.end();
        }
    }
    out.push_str(&body[last..]);
    out
}

/// 受保护的结构化内容：图片引用、HTML 标签、URL（NG-040）。
/// 正文文本整理（简繁/词对/拼音等）只作用于这些结构之外的普通文本。
static PROTECTED_SPAN: LazyLock<Regex> = LazyLock::new(|| {
    // NG-068/084：URL 允许内部中文（路径/查询参数），但止于空白、Markdown 结构
    // 字符（! [ ] ( )）与中文句读（。，、；：！？「」『』），避免吞并后续图片
    // 引用或正文，也不误改中文 URL 本身。图片引用优先匹配。
    // NG-100：URL 还须止于 `<`，避免把紧邻的 HTML 标签（如 `…com<a>`）吞进 URL。
    // NG-124（二轮）：图片描述不跨行（与逐行渲染同一语法，未闭合前缀不吞并
    // 下一行）；IPv6 字面量主机（https://[2001:db8::1]/…）整体受保护——通用
    // URL 分支止于 `[`/`]`，须在它之前给出 IPv6 分支。
    Regex::new(
        r"!\[([^\]\n]*)\]\(([^)\n]+)\)|<[^>\n]+>|(?i:https?://)\[[0-9a-fA-F:.]+\][^\s!（）。，、；：！？「」『』<]*|(?i:https?://)[^\s!\[\]（）。，、；：！？「」『』<]+",
    )
    .unwrap()
});

/// NG-040：对正文施加文本变换 `f`，但保护结构化内容不被修改——
/// 图片引用的**文件路径**逐字保留（alt 描述可随 `f` 转换），HTML 标签与
/// URL 整体保留。避免简繁转换把「插图 01.png」改成「插圖 01.png」导致
/// 找不到图或误嵌同名图。普通正文片段照常应用 `f`。
pub fn transform_preserving_structure(body: &str, f: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(body.len());
    let mut last = 0;
    for m in PROTECTED_SPAN.captures_iter(body) {
        let whole = m.get(0).expect("必有整体匹配");
        out.push_str(&f(&body[last..whole.start()]));
        match (m.get(1), m.get(2)) {
            (Some(alt), Some(path)) => {
                // 图片引用：alt 可转换，路径绝不转换。
                out.push_str("![");
                out.push_str(&f(alt.as_str()));
                out.push_str("](");
                out.push_str(path.as_str());
                out.push(')');
            }
            _ => out.push_str(whole.as_str()),
        }
        last = whole.end();
    }
    out.push_str(&f(&body[last..]));
    out
}

/// NG-064/079：返回正文中受保护结构的字节区间——图片引用的**整体语法标记与
/// 路径**（`![`、`](路径)`，仅 alt 描述可改）、URL、HTML 标签。审核/词典修复
/// 据此跳过落在这些区间内的命中，避免把感叹号 `!` 改成 `！` 致图片引用失效、
/// 或把「插图.png」扩展名句号改全角。图片 alt 不在保护之列（可转换）。
pub fn protected_path_ranges(body: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    for m in PROTECTED_SPAN.captures_iter(body) {
        match (m.get(1), m.get(2)) {
            (Some(alt), Some(_path)) => {
                let whole = m.get(0).expect("必有整体匹配");
                // `![` 前缀与 `](路径)` 后缀整体保护，alt 区间开放。
                out.push(whole.start()..alt.start());
                out.push(alt.end()..whole.end());
            }
            _ => {
                let w = m.get(0).expect("必有整体匹配");
                out.push(w.start()..w.end());
            }
        }
    }
    out
}

/// NG-040：判断一个字节区间是否与受保护结构（图片路径/URL/HTML，见
/// [`protected_path_ranges`]）重叠。用户正则管线与查找替换据此跳过落在保护区间
/// 内的命中，避免把 `!` 改全角、把路径扩展名句号改全角、或改写 URL/HTML 致结构失效。
/// 图片 alt 不在保护之列（可转换），与简繁/词对替换同一口径。
pub fn overlaps_protected(
    protected: &[std::ops::Range<usize>],
    range: &std::ops::Range<usize>,
) -> bool {
    protected
        .iter()
        .any(|p| range.start < p.end && p.start < range.end)
}

/// NG-110：结构指纹——受保护结构（图片引用按路径归一、URL、HTML 标签）的
/// 文本序列，按出现顺序。alt 不计入（可转换）。替换前后指纹不一致即结构被
/// 改写（如替换文本拼出残缺语法、删除吞掉标记），供规则管线事后校验
/// （fail-safe 提示，不阻断）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StructureFingerprint(pub Vec<String>);

/// 提取正文的受保护结构指纹（NG-110）。
pub fn structure_fingerprint(body: &str) -> StructureFingerprint {
    let mut spans = Vec::new();
    for m in PROTECTED_SPAN.captures_iter(body) {
        match (m.get(1), m.get(2)) {
            (Some(_alt), Some(path)) => spans.push(format!("![]({})", path.as_str())),
            _ => spans.push(m.get(0).expect("必有整体匹配").as_str().to_owned()),
        }
    }
    StructureFingerprint(spans)
}

impl StructureFingerprint {
    /// 多重集对称差：替换前后不一致的结构处数（0=结构完好）。
    pub fn diff_count(&self, other: &StructureFingerprint) -> usize {
        let mut counts: std::collections::HashMap<&str, i64> = std::collections::HashMap::new();
        for s in &self.0 {
            *counts.entry(s.as_str()).or_default() += 1;
        }
        for s in &other.0 {
            *counts.entry(s.as_str()).or_default() -= 1;
        }
        counts.values().map(|c| c.unsigned_abs() as usize).sum()
    }
}

/// NG-133（三轮）：两份书稿的受保护结构差异数——供桌面整理确认提交前校验：
/// 损坏结构的自动整理结果不得提交进权威 Document（用户明确的结构性操作由
/// 调用方区分，不经本函数）。
pub fn structure_violation_count(
    before: &crate::model::OwnedBook,
    after: &crate::model::OwnedBook,
) -> usize {
    structure_fingerprint(&before.to_text()).diff_count(&structure_fingerprint(&after.to_text()))
}

/// NG-157/158（五轮）：结构校验须理解**操作意图**与**章节归属**——
/// 文本校对逐章比对（第一章删一张图、第二章新增同路径图的全书对称差为 0，
/// 必须按章捕获）；章节集合编辑（删除/去重/重排/拆分/合并）允许结构随整章
/// 增删移动，但只允许**减少**结构（删除章），不允许新增或改写结构字符串。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructureIntent {
    /// 文本校对（规则/词对/查找替换/排版/自动整理）：逐章指纹必须不变。
    TextCorrection,
    /// 章节集合编辑（删除/去重/重排/拆分/合并/重分章）：结构随整章增删移动。
    ChapterSetEdit,
}

/// NG-157/158（五轮）：按意图的章节级结构校验，返回违例数。
/// - `TextCorrection`：章节数须相同且每章受保护结构指纹不变（防跨章抵消）；
/// - `ChapterSetEdit`：全书结构多重集只允许**减少**（删除整章带走其结构），
///   新增或改写结构字符串（保留章被修改）均计入违例。
pub fn chapter_structure_violation_count(
    before: &crate::model::OwnedBook,
    after: &crate::model::OwnedBook,
    intent: StructureIntent,
) -> usize {
    match intent {
        StructureIntent::TextCorrection => {
            let mut violations = before.chapters.len().abs_diff(after.chapters.len());
            for (b, a) in before.chapters.iter().zip(after.chapters.iter()) {
                violations +=
                    structure_fingerprint(&b.body).diff_count(&structure_fingerprint(&a.body));
            }
            violations
        }
        StructureIntent::ChapterSetEdit => {
            // 全书结构多重集（有序去重比较）：只允许减少，不允许新增/改写。
            let spans = |book: &crate::model::OwnedBook| {
                let mut v: Vec<String> = book
                    .chapters
                    .iter()
                    .flat_map(|c| structure_fingerprint(&c.body).0)
                    .collect();
                v.sort();
                v
            };
            let before_spans = spans(before);
            let after_spans = spans(after);
            let mut violations = 0usize;
            let mut i = 0;
            let mut j = 0;
            while j < after_spans.len() {
                if i < before_spans.len() && before_spans[i] == after_spans[j] {
                    i += 1;
                    j += 1;
                } else {
                    // after 中的结构在 before 找不到同串（新增或改写）。
                    violations += 1;
                    j += 1;
                }
            }
            violations
        }
    }
}

/// NG-096/101（§8.2 区域模型）：图片引用的**整体**字节区间（`![alt](路径)` 全段）。
/// 与 [`protected_path_ranges`] 区别：alt 描述允许字符转换（简繁/标点），但整段
/// 禁止**结构性**变换——分句插换行、段落拆分等会切断 `![…](…)` 语法致图片失效。
/// 排版引擎据此禁止在图片引用内部插入换行/拆段。
pub fn image_ref_ranges(body: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    for m in PROTECTED_SPAN.captures_iter(body) {
        if m.get(1).is_some() && m.get(2).is_some() {
            let whole = m.get(0).expect("必有整体匹配");
            out.push(whole.start()..whole.end());
        }
    }
    out
}

/// NG-096（§8.2）：白名单成对强调标签的**整体**字节区间（`<em>…</em>` 全段）。
/// 标签内文本允许字符转换，但整段禁止结构性换行——分句若在标签对内部断行，
/// 导出器按行识别配对标签会把开/闭标签拆到两行各自转义为字面，强调消失。
pub fn paired_tag_ranges(body: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    for m in INLINE.captures_iter(body) {
        if let (Some(open), Some(close)) = (m.get(3), m.get(5)) {
            if open.as_str() == close.as_str() && HTML_TAGS.contains(&open.as_str()) {
                let whole = m.get(0).expect("必有整体匹配");
                out.push(whole.start()..whole.end());
            }
        }
    }
    out
}

/// 把一行正文渲染为 XHTML 片段：文本经 XML 转义，已解析的插图引用替换为 `<img>`，
/// 未解析的引用保留字面（转义后），绝不丢字。
/// 行内解析段：文本（待转义）、已解析插图、白名单成对标签、换行。
pub(crate) enum Segment {
    Text(String),
    Img {
        href: String,
        alt: String,
    },
    /// 成对强调标签：内层递归解析（可含插图/`<br>`/文本），使 `<em>![图](p)</em>`
    /// 内的插图也渲染为 `<img>`，而非整段转义为字面。
    Tag {
        name: String,
        inner: Vec<Segment>,
    },
    Br,
}

/// 把一行正文解析为段序列：插图引用（已解析→Img，否则字面）、白名单成对标签
/// （开闭一致且内层无 `<`→Tag，否则字面）、`<br>`→Br，其余为文本。
pub(crate) fn line_segments(line: &str, images: &Images) -> Vec<Segment> {
    let mut segs = Vec::new();
    let mut last = 0;
    for cap in INLINE.captures_iter(line) {
        let m = cap.get(0).unwrap();
        if m.start() > last {
            segs.push(Segment::Text(line[last..m.start()].to_owned()));
        }
        if let Some(path) = cap.get(2) {
            let raw = path.as_str().trim();
            let alt = cap.get(1).unwrap().as_str();
            if let Some(&idx) = images.by_path.get(raw) {
                segs.push(Segment::Img {
                    href: images.items[idx].href.clone(),
                    alt: alt.to_owned(),
                });
            } else {
                segs.push(Segment::Text(m.as_str().to_owned()));
            }
        } else if let Some(open) = cap.get(3) {
            let close = cap.get(5).unwrap().as_str();
            let inner = cap.get(4).unwrap().as_str();
            if open.as_str() == close && HTML_TAGS.contains(&open.as_str()) {
                segs.push(Segment::Tag {
                    name: open.as_str().to_owned(),
                    inner: line_segments(inner, images),
                });
            } else {
                segs.push(Segment::Text(m.as_str().to_owned()));
            }
        } else {
            segs.push(Segment::Br);
        }
        last = m.end();
    }
    if last < line.len() {
        segs.push(Segment::Text(line[last..].to_owned()));
    }
    segs
}

/// 把一行正文渲染为 XHTML 片段：文本 XML 转义，插图→`<img>`，白名单标签透传
/// （内层转义），`<br>`→`<br/>`。未解析/非法标签保留字面，绝不丢字。
fn render_segments(segs: &[Segment]) -> String {
    let mut out = String::new();
    for seg in segs {
        match seg {
            Segment::Text(t) => out.push_str(&Xml(t).to_string()),
            Segment::Img { href, alt } => {
                out.push_str(&format!(r#"<img src="{}" alt="{}"/>"#, Xml(href), Xml(alt)));
            }
            Segment::Tag { name, inner } => {
                out.push_str(&format!("<{}>{}</{}>", name, render_segments(inner), name));
            }
            Segment::Br => out.push_str("<br/>"),
        }
    }
    out
}

fn line_html(line: &str, images: &Images) -> String {
    render_segments(&line_segments(line, images))
}

/// 回读校验用：一行正文的**完整行内结构**规范串（与 [`line_html`] 同一解析逻辑）。
/// 文本/插图/强调/换行按出现顺序序列化，强调递归，相邻文本合并。比较规范串可识别
/// 「同文字、不同插图/强调位置」——分离比较纯文本与元素列表会放过位置变化（R12 P1-03）。
/// 行内结构强类型节点（R13 P2-02）：用树形比较取代拼接规范串，消除正文本身含
/// `T(…)`/`I(…)`/`B` 等组合时的序列化歧义。相邻文本合并。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InlineNode {
    Text(String),
    Image {
        src: String,
        alt: String,
    },
    Break,
    Element {
        name: String,
        children: Vec<InlineNode>,
    },
}

pub(crate) fn line_inline_tree(line: &str, images: &Images) -> Vec<InlineNode> {
    segments_inline_tree(&line_segments(line, images))
}

fn segments_inline_tree(segs: &[Segment]) -> Vec<InlineNode> {
    let mut nodes = Vec::new();
    let mut text = String::new();
    for seg in segs {
        match seg {
            Segment::Text(t) => text.push_str(t),
            Segment::Img { href, alt } => {
                if !text.is_empty() {
                    nodes.push(InlineNode::Text(std::mem::take(&mut text)));
                }
                nodes.push(InlineNode::Image {
                    src: href.clone(),
                    alt: alt.clone(),
                });
            }
            Segment::Tag { name, inner } => {
                if !text.is_empty() {
                    nodes.push(InlineNode::Text(std::mem::take(&mut text)));
                }
                nodes.push(InlineNode::Element {
                    name: name.clone(),
                    children: segments_inline_tree(inner),
                });
            }
            Segment::Br => {
                if !text.is_empty() {
                    nodes.push(InlineNode::Text(std::mem::take(&mut text)));
                }
                nodes.push(InlineNode::Break);
            }
        }
    }
    if !text.is_empty() {
        nodes.push(InlineNode::Text(text));
    }
    nodes
}

/// EPUB 包版本。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum EpubVersion {
    /// EPUB 2.0.1：OPF 2.0 + NCX + guide（旧版行为）。
    #[default]
    V2,
    /// EPUB 3：OPF 3.0 + nav.xhtml，NCX 可选保留兼容。
    V3,
}

/// 封面来源：文字封面（书名/作者排印）或整幅图片。
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Cover {
    /// 文字封面，与旧版一致。
    #[default]
    Text,
    /// 图片封面：原始字节与 MIME（jpeg/png/gif/svg+xml）。
    Image { bytes: Vec<u8>, mime: String },
}

/// 导出选项。默认即旧版 EPUB2 行为。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ExportOptions {
    /// 包版本。
    pub version: EpubVersion,
    /// 封面来源。
    pub cover: Cover,
    /// 排版样式（见 [`crate::epub_style`]）。
    pub style: StyleOptions,
    /// 是否附带 NCX（EPUB2 恒需要；EPUB3 为老阅读器兼容可选，默认保留）。
    pub include_ncx: bool,
    /// 可选嵌入字体：TTF/TTC/OTF 字节。`None` 时不嵌入，输出与旧版逐字节一致。
    /// 经 [`crate::publication::export_with_options`] 导出时会按全书用字自动子集化
    /// （见 [`crate::font::subset_ttf`]）再写入 `font.ttf`、追加 `@font-face`；
    /// 直接调用 [`write_epub`] 则原样写入传入字节（调用方自行子集化）。
    pub embed_font: Option<Vec<u8>>,
    /// 正文插图基准目录：解析 `![描述](相对路径)` 图片引用。`None` 时相对路径不解析、
    /// 引用保留为字面文本（不丢字）。绝对路径始终尝试解析。仅嵌入存在的核心图片类型
    /// （png/jpeg/gif/svg）；缺失/不支持的引用保留字面，绝不破坏正文。
    pub image_base: Option<std::path::PathBuf>,
}

impl ExportOptions {
    fn writes_ncx(&self) -> bool {
        self.version == EpubVersion::V2 || self.include_ncx
    }

    /// 与旧版 `write_epub2` 完全一致的默认选项。
    pub fn epub2_default() -> Self {
        Self {
            version: EpubVersion::V2,
            cover: Cover::Text,
            style: StyleOptions::default(),
            include_ncx: true,
            embed_font: None,
            image_base: None,
        }
    }

    /// EPUB3 默认选项：文字封面、Simple 样式、保留 NCX 兼容。
    pub fn epub3_default() -> Self {
        Self {
            version: EpubVersion::V3,
            ..Self::epub2_default()
        }
    }
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self::epub2_default()
    }
}

/// 写入空的、位于起点的可寻址流。无章节、标题为空或有 XML 1.0 非法字符时，
/// 在写入 ZIP 前返回错误；不以替换字符掩盖正文损失。
pub fn write_epub2<W: Write + Seek>(writer: W, book: &Book<'_>) -> Result<()> {
    write_epub(writer, book, &ExportOptions::epub2_default())
}

/// 按选项写出 EPUB。所有校验（书名/章节/XML 合法字符/封面图片/样式参数）
/// 都发生在写入第一个 ZIP 字节之前，失败不留半成品。
pub fn write_epub<W: Write + Seek>(
    writer: W,
    book: &Book<'_>,
    options: &ExportOptions,
) -> Result<()> {
    write_epub_with_images(writer, book, options).map(|_| ())
}

/// NG-126（二轮）：与 [`write_epub`] 相同，另返回**实际读取并写入 EPUB 的**
/// 插图集合——调用方据此构建资源快照，消除「打包读 A、清单重读 B」的时间窗口
///（资源快照与打包字节同源）。
pub fn write_epub_with_images<W: Write + Seek>(
    writer: W,
    book: &Book<'_>,
    options: &ExportOptions,
) -> Result<Images> {
    let author = book.author.as_deref().filter(|s| !s.trim().is_empty());
    let cover_image = match &options.cover {
        Cover::Text => None,
        Cover::Image { bytes, mime } => Some((cover_ext(mime, bytes)?, mime.as_str(), bytes)),
    };
    validate_style(&options.style)?;
    let font = options.embed_font.as_deref();
    if let Some(bytes) = font {
        if bytes.is_empty() {
            return Err(Error::Book("嵌入字体字节为空".into()));
        }
    }
    let uid = identifier(book, author, &options.cover, font)?;
    let images = collect_images(book, options.image_base.as_deref());
    let v3 = options.version == EpubVersion::V3;
    let mut zip = ZipWriter::new(writer);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;

    entry(&mut zip, "META-INF/container.xml", |w| {
        w.write_all(CONTAINER.as_bytes())
    })?;
    entry(&mut zip, "OEBPS/content.opf", |w| {
        opf(w, book, author, &uid, options, cover_image, &images)
    })?;
    let tree = toc_tree(book);
    if options.writes_ncx() {
        entry(&mut zip, "OEBPS/toc.ncx", |w| ncx(w, book, &uid, &tree))?;
    }
    if v3 {
        entry(&mut zip, "OEBPS/nav.xhtml", |w| nav(w, book, &tree))?;
    }
    entry(&mut zip, "OEBPS/style.css", |w| {
        w.write_all(options.style.css().as_bytes())?;
        if cover_image.is_some() {
            w.write_all(IMAGE_COVER_CSS.as_bytes())?;
        }
        if font.is_some() {
            w.write_all(FONT_CSS.as_bytes())?;
        }
        if !images.items.is_empty() {
            w.write_all(ILLUSTRATION_CSS.as_bytes())?;
        }
        Ok(())
    })?;
    if let Some(bytes) = font {
        entry(&mut zip, "OEBPS/font.ttf", |w| w.write_all(bytes))?;
    }
    for item in &images.items {
        entry(&mut zip, &format!("OEBPS/{}", item.href), |w| {
            w.write_all(&item.bytes)
        })?;
    }
    if let Some((ext, _, bytes)) = cover_image {
        entry(&mut zip, &format!("OEBPS/cover.{ext}"), |w| {
            w.write_all(bytes)
        })?;
    }
    entry(&mut zip, "OEBPS/cover.html", |w| {
        xhtml_start(w, &book.title, options.version)?;
        match cover_image {
            Some((ext, _, _)) => {
                writeln!(
                    w,
                    r#"<p class="cover"><img src="cover.{ext}" alt="{}"/></p>"#,
                    Xml(&book.title)
                )?;
            }
            None => {
                writeln!(w, "<h1>{}</h1>", Xml(&book.title))?;
                if let Some(name) = author {
                    writeln!(w, r#"<p class="author">{}</p>"#, Xml(name))?;
                }
            }
        }
        writeln!(w, "</body></html>")
    })?;
    entry(&mut zip, "OEBPS/book-toc.html", |w| {
        xhtml_start(w, "目录", options.version)?;
        writeln!(w, "<h2>目录</h2><ol>")?;
        nav_items(w, book, &tree, 0)?;
        writeln!(w, "</ol></body></html>")
    })?;
    for (i, chapter) in book.chapters.iter().enumerate() {
        entry(&mut zip, &format!("OEBPS/chapter{i}.html"), |w| {
            xhtml_start(w, &chapter.title, options.version)?;
            writeln!(w, r#"<h2 id="title">{}</h2>"#, Xml(&chapter.title))?;
            // LF 结束一条物理行，不凭空增加末段；空正文无段，单个 LF 是一个空段。
            // 插图引用 ![描述](路径) 替换为 <img>，未解析引用保留字面（不丢字）。
            for line in chapter.body.split_terminator('\n') {
                writeln!(w, "<p>{}</p>", line_html(line, &images))?;
            }
            writeln!(w, "</body></html>")
        })?;
    }
    zip.finish()?.flush()?;
    Ok(images)
}

/// 校验封面图片并给出扩展名；只接受 EPUB 核心图片类型。
pub(crate) fn cover_ext(mime: &str, bytes: &[u8]) -> Result<&'static str> {
    if bytes.is_empty() {
        return Err(Error::Book("封面图片字节为空".into()));
    }
    match mime {
        "image/jpeg" => Ok("jpg"),
        "image/png" => Ok("png"),
        "image/gif" => Ok("gif"),
        "image/svg+xml" => Ok("svg"),
        other => Err(Error::Book(format!("不支持的封面图片类型: {other}"))),
    }
}

fn validate_style(style: &StyleOptions) -> Result<()> {
    if style.font_size_percent == 0 || style.line_height_percent == 0 {
        return Err(Error::Book("字号与行高百分比必须为正".into()));
    }
    for (label, value) in [
        ("首行缩进", style.indent_em),
        ("段距", style.paragraph_spacing_em),
    ] {
        if !value.is_finite() || value < 0.0 {
            return Err(Error::Book(format!("{label}不能为负数或非有限值")));
        }
    }
    Ok(())
}

fn entry<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    name: &str,
    render: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> Result<()> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(name, options)?;
    let mut out = BufWriter::new(zip);
    render(&mut out)?;
    out.flush()?;
    Ok(())
}

fn identifier(
    book: &Book<'_>,
    author: Option<&str>,
    cover: &Cover,
    font: Option<&[u8]>,
) -> Result<String> {
    if book.title.trim().is_empty() || book.chapters.is_empty() {
        return Err(Error::Book("EPUB 需要书名和至少一章".into()));
    }
    // 固定 FNV-1a 64 位内容指纹，字段用 UTF-8 不可能出现的 0xff 分隔。
    let mut hash = 0xcbf29ce484222325_u64;
    let mut field = |label: &str, text: &str| -> Result<()> {
        for (offset, ch) in text.char_indices() {
            if !matches!(ch, '\t' | '\n' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..=char::MAX) {
                return Err(Error::Book(format!(
                    "{label} 字节偏移 {offset} 含 XML 1.0 非法字符 U+{:04X}",
                    ch as u32
                )));
            }
        }
        for byte in text.bytes().chain([0xff]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        Ok(())
    };
    field("书名", &book.title)?;
    field("作者", author.unwrap_or_default())?;
    for (i, chapter) in book.chapters.iter().enumerate() {
        if chapter.title.trim().is_empty() {
            return Err(Error::Book(format!("chapter{i} 缺少标题")));
        }
        field(&format!("chapter{i} 标题"), &chapter.title)?;
        field(&format!("chapter{i} 正文"), chapter.body)?;
    }
    if let Cover::Image { bytes, mime } = cover {
        field("封面 MIME", mime)?;
        for byte in bytes.iter().copied().chain([0xff]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
    if let Some(bytes) = font {
        for byte in bytes.iter().copied().chain([0xff]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
    Ok(format!("novel-genius-{hash:016x}"))
}

/// 将已校验的文本直接转义到输出流，不构造整章副本。
struct Xml<'a>(&'a str);

impl fmt::Display for Xml<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut start = 0;
        for (i, ch) in self.0.char_indices() {
            let entity = match ch {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                '\'' => "&apos;",
                '\r' => "&#13;",
                _ => continue,
            };
            f.write_str(&self.0[start..i])?;
            f.write_str(entity)?;
            start = i + ch.len_utf8();
        }
        f.write_str(&self.0[start..])
    }
}

fn xhtml_start(w: &mut dyn Write, title: &str, version: EpubVersion) -> io::Result<()> {
    match version {
        EpubVersion::V2 => writeln!(
            w,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN">
<head><title>{}</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>"#,
            Xml(title)
        ),
        EpubVersion::V3 => writeln!(
            w,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN" lang="zh-CN">
<head><title>{}</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>"#,
            Xml(title)
        ),
    }
}

fn opf(
    w: &mut dyn Write,
    book: &Book<'_>,
    author: Option<&str>,
    uid: &str,
    options: &ExportOptions,
    cover_image: Option<(&str, &str, &Vec<u8>)>,
    images: &Images,
) -> io::Result<()> {
    let v3 = options.version == EpubVersion::V3;
    writeln!(
        w,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="{}" unique-identifier="bookid">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:identifier id="bookid">{uid}</dc:identifier>
  <dc:language>zh-CN</dc:language>
  <dc:title>{}</dc:title>"#,
        if v3 { "3.0" } else { "2.0" },
        Xml(&book.title)
    )?;
    if let Some(name) = author {
        writeln!(w, "  <dc:creator>{}</dc:creator>", Xml(name))?;
    }
    if v3 {
        writeln!(
            w,
            r#"  <meta property="dcterms:modified">{}</meta>"#,
            utc_timestamp()
        )?;
    }
    if cover_image.is_some() {
        writeln!(w, r#"  <meta name="cover" content="cover-image"/>"#)?;
    }
    writeln!(w, "</metadata>\n<manifest>")?;
    if options.writes_ncx() {
        writeln!(
            w,
            r#"  <item id="ncxtoc" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#
        )?;
    }
    if v3 {
        writeln!(
            w,
            r#"  <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#
        )?;
    }
    writeln!(
        w,
        r#"  <item id="css" href="style.css" media-type="text/css"/>"#
    )?;
    if options.embed_font.is_some() {
        writeln!(
            w,
            r#"  <item id="font" href="font.ttf" media-type="application/x-font-ttf"/>"#
        )?;
    }
    if let Some((ext, mime, _)) = cover_image {
        writeln!(
            w,
            r#"  <item id="cover-image" href="cover.{ext}" media-type="{}"{}/>"#,
            Xml(mime),
            if v3 {
                r#" properties="cover-image""#
            } else {
                ""
            }
        )?;
    }
    writeln!(
        w,
        r#"  <item id="cover" href="cover.html" media-type="application/xhtml+xml"/>
  <item id="htmltoc" href="book-toc.html" media-type="application/xhtml+xml"/>"#
    )?;
    for i in 0..book.chapters.len() {
        writeln!(
            w,
            r#"  <item id="chapter{i}" href="chapter{i}.html" media-type="application/xhtml+xml"/>"#
        )?;
    }
    for (i, item) in images.items.iter().enumerate() {
        writeln!(
            w,
            r#"  <item id="img{i}" href="{}" media-type="{}"/>"#,
            Xml(&item.href),
            Xml(item.mime)
        )?;
    }
    if options.writes_ncx() {
        writeln!(w, "</manifest>\n<spine toc=\"ncxtoc\">")?;
    } else {
        writeln!(w, "</manifest>\n<spine>")?;
    }
    writeln!(
        w,
        r#"  <itemref idref="cover" linear="yes"/>
  <itemref idref="htmltoc" linear="yes"/>"#
    )?;
    for i in 0..book.chapters.len() {
        writeln!(w, r#"  <itemref idref="chapter{i}" linear="yes"/>"#)?;
    }
    writeln!(w, "</spine>")?;
    if !v3 {
        writeln!(
            w,
            r#"<guide>
  <reference type="cover" title="封面" href="cover.html"/>
  <reference type="toc" title="目录" href="book-toc.html"/>
  <reference type="text" title="正文" href="chapter0.html"/>
</guide>"#
        )?;
    }
    writeln!(w, "</package>")
}

/// 目录树节点：`chapter` 是 `book.chapters` 的下标。
struct TocNode {
    chapter: usize,
    level: u8,
    children: Vec<TocNode>,
}

/// 按书籍模型中的层级嵌套，保持文档顺序：level0 卷为顶层，
/// level1 章挂当前卷（无卷时为顶层），level2 节挂当前章（无章时挂当前卷，
/// 卷章皆无时为顶层）。全部为 level1 时即平铺列表。
fn toc_tree(book: &Book<'_>) -> Vec<TocNode> {
    fn attach(stack: &mut [TocNode], roots: &mut Vec<TocNode>, node: TocNode) {
        match stack.last_mut() {
            Some(parent) => parent.children.push(node),
            None => roots.push(node),
        }
    }
    let mut roots = Vec::new();
    let mut stack: Vec<TocNode> = Vec::new();
    for (i, chapter) in book.chapters.iter().enumerate() {
        let level = chapter.level;
        while stack.last().is_some_and(|n| n.level >= level) {
            let node = stack.pop().unwrap();
            attach(&mut stack, &mut roots, node);
        }
        stack.push(TocNode {
            chapter: i,
            level,
            children: Vec::new(),
        });
    }
    while let Some(node) = stack.pop() {
        attach(&mut stack, &mut roots, node);
    }
    roots
}

/// 目录最大嵌套深度（平铺为 1），用于 `dtb:depth`。
fn toc_depth(nodes: &[TocNode]) -> usize {
    nodes
        .iter()
        .map(|n| 1 + toc_depth(&n.children))
        .max()
        .unwrap_or(0)
}

/// 节点链接目标：卷若无自身 heading 则指向其下第一个章，否则（含无子节点
/// 兜底）指向自身；章/节恒指向自身章节文件。
fn toc_target(book: &Book<'_>, node: &TocNode) -> String {
    let chapter = &book.chapters[node.chapter];
    // 卷若无自身 heading 且**无卷首正文**，才指向其下第一个章；有卷首正文时
    // 指向自身章节文件，否则从卷名导航会跳过卷首正文（错指 chapter1）。
    let has_own_body = !chapter.body.trim().is_empty();
    let target = if node.level == 0 && chapter.heading.is_none() && !has_own_body {
        node.children.first().map_or(node.chapter, |c| c.chapter)
    } else {
        node.chapter
    };
    format!("chapter{target}.html")
}

fn ncx(w: &mut dyn Write, book: &Book<'_>, uid: &str, tree: &[TocNode]) -> io::Result<()> {
    writeln!(
        w,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1" xml:lang="zh-CN">
<head>
  <meta name="dtb:uid" content="{uid}"/>
  <meta name="dtb:depth" content="{}"/>
  <meta name="dtb:totalPageCount" content="0"/>
  <meta name="dtb:maxPageNumber" content="0"/>
</head>
<docTitle><text>{}</text></docTitle>
<navMap>"#,
        toc_depth(tree),
        Xml(&book.title)
    )?;
    let mut point = |order: usize, target: &str, title: &str| {
        writeln!(
            w,
            r#"  <navPoint id="nav{order}" playOrder="{order}"><navLabel><text>{}</text></navLabel><content src="{target}"/></navPoint>"#,
            Xml(title)
        )
    };
    point(1, "cover.html", "封面")?;
    point(2, "book-toc.html", "目录")?;
    let mut order = 2;
    ncx_points(w, book, tree, &mut order, 1)?;
    writeln!(w, "</navMap></ncx>")
}

/// 递归写 navPoint，playOrder 按文档顺序递增；叶子行与旧平铺版逐字节一致。
fn ncx_points(
    w: &mut dyn Write,
    book: &Book<'_>,
    nodes: &[TocNode],
    order: &mut usize,
    depth: usize,
) -> io::Result<()> {
    for node in nodes {
        *order += 1;
        let o = *order;
        let title = &book.chapters[node.chapter].title;
        let target = toc_target(book, node);
        let indent = "  ".repeat(depth);
        if node.children.is_empty() {
            writeln!(
                w,
                r#"{indent}<navPoint id="nav{o}" playOrder="{o}"><navLabel><text>{}</text></navLabel><content src="{target}"/></navPoint>"#,
                Xml(title)
            )?;
        } else {
            writeln!(
                w,
                r#"{indent}<navPoint id="nav{o}" playOrder="{o}"><navLabel><text>{}</text></navLabel><content src="{target}"/>"#,
                Xml(title)
            )?;
            ncx_points(w, book, &node.children, order, depth + 1)?;
            writeln!(w, "{indent}</navPoint>")?;
        }
    }
    Ok(())
}

/// EPUB3 导航文档：toc 与 NCX 保持同一顺序与层级，另附 landmarks 替代旧 guide。
fn nav(w: &mut dyn Write, book: &Book<'_>, tree: &[TocNode]) -> io::Result<()> {
    writeln!(
        w,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="zh-CN" lang="zh-CN">
<head><title>目录</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>
<nav epub:type="toc" id="toc">
<h1>目录</h1>
<ol>
<li><a href="cover.html">封面</a></li>
<li><a href="book-toc.html">目录</a></li>"#
    )?;
    nav_items(w, book, tree, 0)?;
    writeln!(
        w,
        r#"</ol>
</nav>
<nav epub:type="landmarks">
<h2>导航</h2>
<ol>
<li><a epub:type="cover" href="cover.html">封面</a></li>
<li><a epub:type="toc" href="book-toc.html">目录</a></li>
<li><a epub:type="bodymatter" href="chapter0.html">正文</a></li>
</ol>
</nav>
</body></html>"#
    )
}

/// 递归写 toc 列表项：子目录的 `<ol>` 嵌在父 `<li>` 内；
/// 顶层叶子行与旧平铺版逐字节一致。
fn nav_items(
    w: &mut dyn Write,
    book: &Book<'_>,
    nodes: &[TocNode],
    depth: usize,
) -> io::Result<()> {
    for node in nodes {
        let title = &book.chapters[node.chapter].title;
        let target = toc_target(book, node);
        let indent = "  ".repeat(depth);
        if node.children.is_empty() {
            writeln!(
                w,
                r#"{indent}<li><a href="{target}">{}</a></li>"#,
                Xml(title)
            )?;
        } else {
            writeln!(w, r#"{indent}<li><a href="{target}">{}</a>"#, Xml(title))?;
            writeln!(w, "{indent}<ol>")?;
            nav_items(w, book, &node.children, depth + 1)?;
            writeln!(w, "{indent}</ol>")?;
            writeln!(w, "{indent}</li>")?;
        }
    }
    Ok(())
}

/// EPUB3 必需的 `dcterms:modified`（UTC，秒级，无外部时间依赖）。
fn utc_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (y, m, d) = civil_from_days((secs / 86400) as i64);
    let (h, mi, s) = (secs % 86400 / 3600, secs % 3600 / 60, secs % 60);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// 自 1970-01-01 起的天数转公历日期（Howard Hinnant civil_from_days）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chapter::Chapter;
    use crate::epub_style::Theme;
    use roxmltree::{Document, ParsingOptions};
    use std::io::{Cursor, Read};
    use zip::ZipArchive;

    /// NG-068：URL 与图片引用/中文正文相邻时不吞并后续结构。
    #[test]
    fn url_adjacent_image_and_prose_not_swallowed() {
        let body = "https://example.org/![图](插图.png)";
        let out = transform_preserving_structure(body, crate::convert::to_traditional);
        assert!(
            out.contains("![圖](插图.png)"),
            "URL 后图片路径须保护：{out}"
        );
        assert!(!out.contains("插圖.png"), "{out}");
        let body2 = "https://example.org/。他出门了。";
        let out2 = transform_preserving_structure(body2, crate::convert::to_traditional);
        assert!(out2.contains("他出門了。"), "URL 后中文正文须转换：{out2}");
    }

    /// NG-084：中文 URL（路径/查询参数）整体保护，不被简繁转换误改。
    #[test]
    fn chinese_url_preserved_by_transform() {
        let body = "https://example.com/图?书名=出门";
        let out = transform_preserving_structure(body, crate::convert::to_traditional);
        assert_eq!(out, body, "中文 URL 须整体保留：{out}");
        let body2 = "https://example.com/图。他出门了。";
        let out2 = transform_preserving_structure(body2, crate::convert::to_traditional);
        assert!(out2.contains("https://example.com/图。"), "{out2}");
        assert!(out2.contains("他出門了。"), "{out2}");
    }

    /// NG-040：文本变换保护图片路径/URL/HTML，alt 与普通正文可转换。
    #[test]
    fn transform_preserves_image_paths_urls_html() {
        let body = "甲出门了。\n![图](插图 01.png)\n访问 https://example.com/path 与 <b>标签</b>";
        let out = transform_preserving_structure(body, crate::convert::to_traditional);
        assert!(
            out.contains("![圖](插图 01.png)"),
            "alt 转换路径保留：{out}"
        );
        assert!(out.contains("https://example.com/path"), "URL 保留：{out}");
        assert!(
            out.contains("<b>") && out.contains("</b>"),
            "HTML 标签保留：{out}"
        );
        assert!(out.contains("甲出門了。"), "普通正文转换：{out}");
        assert!(!out.contains("插圖 01.png"), "路径不得被转换：{out}");
    }

    /// NG-019：仅改写图片引用内部路径，普通正文与 alt 逐字保留。
    #[test]
    fn rewrite_image_refs_touches_only_ref_paths() {
        let mut map = std::collections::HashMap::new();
        map.insert("../test.png".to_owned(), "assets/0-test.png".to_owned());
        let body = "文件路径是 ../test.png。\n![描述 ../test.png](../test.png)\n尾行";
        let out = rewrite_image_refs(body, &map);
        assert_eq!(
            out,
            "文件路径是 ../test.png。\n![描述 ../test.png](assets/0-test.png)\n尾行"
        );
        // 不在 map 中的引用原样保留；空 map 恒等。
        assert_eq!(rewrite_image_refs(body, &Default::default()), body);
        // 路径首尾空白按 trim 键匹配，替换整个路径组。
        let out = rewrite_image_refs("![x]( ../test.png )", &map);
        assert_eq!(out, "![x](assets/0-test.png)");
    }

    fn sample() -> Book<'static> {
        Book {
            title: "甲<&>乙".into(),
            author: Some("A & B".into()),
            chapters: vec![
                Chapter {
                    title: "序 <一>".into(),
                    heading: Some("  序 <一>\n"),
                    body: "\t　<&>\"'  \n\n \t\n末行\n",
                    level: 1,
                },
                Chapter {
                    title: "终".into(),
                    heading: None,
                    body: "",
                    level: 1,
                },
            ],
        }
    }

    fn parse(s: &str) -> Document<'_> {
        Document::parse_with_options(
            s,
            ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn package_and_navigation_agree() {
        let book = sample();
        let mut buf = Cursor::new(Vec::new());
        write_epub2(&mut buf, &book).unwrap();
        let bytes = buf.get_ref();
        assert_eq!(&bytes[28..30], &[0, 0]); // 本地文件头 extra field length
        assert_eq!(&bytes[30..58], b"mimetypeapplication/epub+zip");
        let mut zip = ZipArchive::new(buf).unwrap();
        let method = zip.by_index(0).unwrap().compression();
        assert_eq!(method, CompressionMethod::Stored);
        let mut read = |path: &str| {
            let mut s = String::new();
            zip.by_name(path).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        let container = read("META-INF/container.xml");
        let doc = parse(&container);
        let root = doc
            .descendants()
            .find(|n| n.has_tag_name("rootfile"))
            .unwrap();
        assert_eq!(root.attribute("full-path"), Some("OEBPS/content.opf"));

        let package = read("OEBPS/content.opf");
        let opf = parse(&package);
        let id = opf
            .descendants()
            .find(|n| n.has_tag_name("identifier"))
            .unwrap()
            .text()
            .unwrap();
        let spine = opf.descendants().filter_map(|n| n.attribute("idref"));
        assert!(spine.eq(["cover", "htmltoc", "chapter0", "chapter1"]));
        let nav = read("OEBPS/toc.ncx");
        let ncx = parse(&nav);
        assert!(ncx
            .descendants()
            .any(|n| n.attribute("name") == Some("dtb:uid") && n.attribute("content") == Some(id)));
        let targets = ncx.descendants().filter_map(|n| n.attribute("src"));
        assert!(targets.eq([
            "cover.html",
            "book-toc.html",
            "chapter0.html",
            "chapter1.html"
        ]));
        let toc = read("OEBPS/book-toc.html");
        let html = parse(&toc);
        let links = html
            .descendants()
            .filter(|n| n.has_tag_name("a"))
            .map(|n| (n.attribute("href").unwrap(), n.text().unwrap()));
        assert!(links.eq([("chapter0.html", "序 <一>"), ("chapter1.html", "终")]));
        let cover = read("OEBPS/cover.html");
        assert!(parse(&cover)
            .descendants()
            .any(|n| n.text() == Some("A & B")));
        for (i, chapter) in book.chapters.iter().enumerate() {
            let page = read(&format!("OEBPS/chapter{i}.html"));
            let doc = parse(&page);
            let heading = doc.descendants().find(|n| n.has_tag_name("h2")).unwrap();
            assert_eq!(heading.text(), Some(chapter.title.as_str()));
            let lines = doc
                .descendants()
                .filter(|n| n.has_tag_name("p"))
                .map(|n| n.text().unwrap_or_default());
            assert!(lines.eq(chapter.body.lines()));
        }
    }

    #[test]
    fn illegal_xml_fails_before_writing() {
        let mut book = sample();
        book.chapters[1].body = "甲\0乙";
        let mut buf = Cursor::new(Vec::new());
        assert!(matches!(write_epub2(&mut buf, &book), Err(Error::Book(_))));
        assert!(buf.get_ref().is_empty());
    }

    fn write_with(options: &ExportOptions) -> Vec<u8> {
        let book = sample();
        let mut buf = Cursor::new(Vec::new());
        write_epub(&mut buf, &book, options).unwrap();
        buf.into_inner()
    }

    fn read_text(bytes: &[u8], path: &str) -> String {
        let mut zip = ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
        let mut s = String::new();
        zip.by_name(path).unwrap().read_to_string(&mut s).unwrap();
        s
    }

    #[test]
    fn epub2_wrapper_is_byte_identical_to_default_options() {
        let book = sample();
        let mut old = Cursor::new(Vec::new());
        write_epub2(&mut old, &book).unwrap();
        let new = write_with(&ExportOptions::epub2_default());
        assert_eq!(old.into_inner(), new);
        assert_eq!(ExportOptions::default(), ExportOptions::epub2_default());
    }

    #[test]
    fn epub3_nav_and_package() {
        let bytes = write_with(&ExportOptions::epub3_default());
        let package = read_text(&bytes, "OEBPS/content.opf");
        let opf = parse(&package);
        assert_eq!(opf.root_element().attribute("version"), Some("3.0"));
        // nav 声明与 dcterms:modified。
        let nav_item = opf
            .descendants()
            .find(|n| n.attribute("id") == Some("nav"))
            .unwrap();
        assert_eq!(nav_item.attribute("properties"), Some("nav"));
        assert_eq!(nav_item.attribute("href"), Some("nav.xhtml"));
        assert!(opf
            .descendants()
            .any(|n| n.attribute("property") == Some("dcterms:modified")
                && n.text().is_some_and(|t| t.ends_with('Z') && t.len() == 20)));
        // NCX 默认保留，spine 顺序与 EPUB2 一致。
        let spine = opf.descendants().filter_map(|n| n.attribute("idref"));
        assert!(spine.eq(["cover", "htmltoc", "chapter0", "chapter1"]));
        assert!(opf
            .descendants()
            .any(|n| n.attribute("toc") == Some("ncxtoc")));
        let nav = read_text(&bytes, "OEBPS/nav.xhtml");
        let doc = parse(&nav);
        let toc = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("nav")
                    && n.attribute(("http://www.idpf.org/2007/ops", "type")) == Some("toc")
            })
            .unwrap();
        let links: Vec<_> = toc
            .descendants()
            .filter(|n| n.has_tag_name("a"))
            .map(|n| n.attribute("href").unwrap())
            .collect();
        assert_eq!(
            links,
            [
                "cover.html",
                "book-toc.html",
                "chapter0.html",
                "chapter1.html"
            ]
        );
        assert!(doc.descendants().any(|n| {
            n.has_tag_name("nav")
                && n.attribute(("http://www.idpf.org/2007/ops", "type")) == Some("landmarks")
        }));
        // 章节仍是 XHTML，且保留物理行。
        let page = read_text(&bytes, "OEBPS/chapter0.html");
        let doc = parse(&page);
        assert_eq!(
            doc.descendants()
                .find(|n| n.has_tag_name("h2"))
                .unwrap()
                .text(),
            Some("序 <一>")
        );
        let lines = doc
            .descendants()
            .filter(|n| n.has_tag_name("p"))
            .map(|n| n.text().unwrap_or_default());
        assert!(lines.eq(sample().chapters[0].body.lines()));
    }

    #[test]
    fn epub3_can_drop_ncx() {
        let options = ExportOptions {
            include_ncx: false,
            ..ExportOptions::epub3_default()
        };
        let bytes = write_with(&options);
        let mut zip = ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
        assert!(zip.by_name("OEBPS/toc.ncx").is_err());
        let package = read_text(&bytes, "OEBPS/content.opf");
        let opf = parse(&package);
        assert!(!opf.descendants().any(|n| n.attribute("toc").is_some()));
        assert!(!opf
            .descendants()
            .any(|n| n.attribute("id") == Some("ncxtoc")));
        assert!(opf.descendants().any(|n| n.attribute("id") == Some("nav")));
    }

    fn png_cover() -> Cover {
        Cover::Image {
            bytes: b"\x89PNG-fake-bytes".to_vec(),
            mime: "image/png".into(),
        }
    }

    #[test]
    fn image_cover_epub2_manifest_and_page() {
        let options = ExportOptions {
            cover: png_cover(),
            ..ExportOptions::epub2_default()
        };
        let bytes = write_with(&options);
        let mut zip = ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
        let mut raw = Vec::new();
        zip.by_name("OEBPS/cover.png")
            .unwrap()
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(raw, b"\x89PNG-fake-bytes");
        let package = read_text(&bytes, "OEBPS/content.opf");
        let opf = parse(&package);
        assert!(opf
            .descendants()
            .any(|n| n.attribute("name") == Some("cover")
                && n.attribute("content") == Some("cover-image")));
        let item = opf
            .descendants()
            .find(|n| n.attribute("id") == Some("cover-image"))
            .unwrap();
        assert_eq!(item.attribute("href"), Some("cover.png"));
        assert_eq!(item.attribute("media-type"), Some("image/png"));
        assert_eq!(item.attribute("properties"), None); // EPUB2 不用 properties
        let cover = read_text(&bytes, "OEBPS/cover.html");
        let doc = parse(&cover);
        let img = doc.descendants().find(|n| n.has_tag_name("img")).unwrap();
        assert_eq!(img.attribute("src"), Some("cover.png"));
        assert_eq!(img.attribute("alt"), Some("甲<&>乙"));
        let css = read_text(&bytes, "OEBPS/style.css");
        assert!(css.contains(".cover img { max-width: 100%; }"));
    }

    #[test]
    fn image_cover_epub3_properties() {
        let options = ExportOptions {
            cover: Cover::Image {
                bytes: b"jpeg-bytes".to_vec(),
                mime: "image/jpeg".into(),
            },
            ..ExportOptions::epub3_default()
        };
        let bytes = write_with(&options);
        let package = read_text(&bytes, "OEBPS/content.opf");
        let opf = parse(&package);
        let item = opf
            .descendants()
            .find(|n| n.attribute("id") == Some("cover-image"))
            .unwrap();
        assert_eq!(item.attribute("href"), Some("cover.jpg"));
        assert_eq!(item.attribute("media-type"), Some("image/jpeg"));
        assert_eq!(item.attribute("properties"), Some("cover-image"));
        // 兼容老阅读器的 meta 也保留。
        assert!(opf
            .descendants()
            .any(|n| n.attribute("name") == Some("cover")
                && n.attribute("content") == Some("cover-image")));
        let cover = read_text(&bytes, "OEBPS/cover.html");
        assert!(parse(&cover)
            .descendants()
            .any(|n| n.has_tag_name("img") && n.attribute("src") == Some("cover.jpg")));
    }

    #[test]
    fn bad_cover_or_style_fails_before_writing() {
        let book = sample();
        for cover in [
            Cover::Image {
                bytes: Vec::new(),
                mime: "image/png".into(),
            },
            Cover::Image {
                bytes: b"x".to_vec(),
                mime: "image/webp".into(),
            },
        ] {
            let mut buf = Cursor::new(Vec::new());
            let options = ExportOptions {
                cover,
                ..ExportOptions::epub2_default()
            };
            assert!(matches!(
                write_epub(&mut buf, &book, &options),
                Err(Error::Book(_))
            ));
            assert!(buf.get_ref().is_empty());
        }
        let mut buf = Cursor::new(Vec::new());
        let options = ExportOptions {
            style: StyleOptions {
                indent_em: -1.0,
                ..StyleOptions::default()
            },
            ..ExportOptions::epub2_default()
        };
        assert!(matches!(
            write_epub(&mut buf, &book, &options),
            Err(Error::Book(_))
        ));
        assert!(buf.get_ref().is_empty());
    }

    #[test]
    fn style_options_reach_style_css() {
        let default_css = read_text(
            &write_with(&ExportOptions::epub2_default()),
            "OEBPS/style.css",
        );
        assert_eq!(default_css, StyleOptions::default().css());
        let options = ExportOptions {
            style: StyleOptions {
                font_size_percent: 115,
                line_height_percent: 200,
                margin_top_px: 8,
                indent_em: 2.0,
                theme: Theme::Classic,
                ..StyleOptions::default()
            },
            ..ExportOptions::epub3_default()
        };
        let css = read_text(&write_with(&options), "OEBPS/style.css");
        for needle in [
            "font-size: 115%;",
            "line-height: 2;",
            "margin: 8px 4% 0;",
            "text-indent: 2em;",
            "border-bottom:",
        ] {
            assert!(css.contains(needle), "缺少 {needle}\n{css}");
        }
    }

    #[test]
    fn embed_font_writes_entry_css_and_manifest() {
        let options = ExportOptions {
            embed_font: Some(b"fake-ttf-bytes".to_vec()),
            ..ExportOptions::epub3_default()
        };
        let bytes = write_with(&options);
        let mut zip = ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
        let mut raw = Vec::new();
        zip.by_name("OEBPS/font.ttf")
            .unwrap()
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(raw, b"fake-ttf-bytes");
        let css = read_text(&bytes, "OEBPS/style.css");
        assert!(css.contains("@font-face"));
        assert!(css.contains("url(font.ttf)"));
        assert!(css.contains("font-family: \"NovelGenius\""));
        let package = read_text(&bytes, "OEBPS/content.opf");
        let opf = parse(&package);
        let item = opf
            .descendants()
            .find(|n| n.attribute("id") == Some("font"))
            .unwrap();
        assert_eq!(item.attribute("href"), Some("font.ttf"));
        assert_eq!(item.attribute("media-type"), Some("application/x-font-ttf"));
        // 默认不嵌入：无 font.ttf、无 @font-face、无 font manifest 项。
        let default = write_with(&ExportOptions::epub2_default());
        let mut zip = ZipArchive::new(Cursor::new(default.clone())).unwrap();
        assert!(zip.by_name("OEBPS/font.ttf").is_err());
        assert!(!read_text(&default, "OEBPS/style.css").contains("@font-face"));
        assert!(!read_text(&default, "OEBPS/content.opf").contains("id=\"font\""));
        // 空字体字节在写入前报错。
        let mut buf = Cursor::new(Vec::new());
        let bad = ExportOptions {
            embed_font: Some(Vec::new()),
            ..ExportOptions::epub2_default()
        };
        assert!(matches!(
            write_epub(&mut buf, &sample(), &bad),
            Err(Error::Book(_))
        ));
        assert!(buf.get_ref().is_empty());
    }

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(59), (1970, 3, 1));
        assert_eq!(civil_from_days(18262), (2020, 1, 1));
        assert_eq!(civil_from_days(19723), (2024, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    /// 卷（无 heading）→ 章 → 节 → 章；卷（有 heading）→ 章。
    fn nested_sample() -> Book<'static> {
        Book {
            title: "嵌套书".into(),
            author: None,
            chapters: vec![
                Chapter {
                    title: "第一卷 起风".into(),
                    heading: None,
                    body: "",
                    level: 0,
                },
                Chapter {
                    title: "第1章 码头".into(),
                    heading: Some("第1章 码头\n"),
                    body: "甲\n",
                    level: 1,
                },
                Chapter {
                    title: "第1节 灯".into(),
                    heading: Some("第1节 灯\n"),
                    body: "乙\n",
                    level: 2,
                },
                Chapter {
                    title: "第2章 小船".into(),
                    heading: Some("第2章 小船\n"),
                    body: "丙\n",
                    level: 1,
                },
                Chapter {
                    title: "第二卷 归航".into(),
                    heading: Some("第二卷 归航\n"),
                    body: "",
                    level: 0,
                },
                Chapter {
                    title: "第3章 岸".into(),
                    heading: Some("第3章 岸\n"),
                    body: "丁\n",
                    level: 1,
                },
            ],
        }
    }

    fn write_book(book: &Book<'_>, options: &ExportOptions) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        write_epub(&mut buf, book, options).unwrap();
        buf.into_inner()
    }

    fn toc_nav<'a>(doc: &'a Document<'a>) -> roxmltree::Node<'a, 'a> {
        doc.descendants()
            .find(|n| {
                n.has_tag_name("nav")
                    && n.attribute(("http://www.idpf.org/2007/ops", "type")) == Some("toc")
            })
            .unwrap()
    }

    /// 指定标签名的子元素，保持文档顺序。
    fn tagged<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> Vec<roxmltree::Node<'a, 'i>> {
        n.children().filter(|d| d.has_tag_name(tag)).collect()
    }

    /// 第一个指定标签名的子元素。
    fn first_tagged<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> roxmltree::Node<'a, 'i> {
        n.children().find(|d| d.has_tag_name(tag)).unwrap()
    }

    #[test]
    fn confirmed_levels_override_titles_in_every_toc() {
        use crate::model::OwnedBook;
        let mut owned =
            OwnedBook::from_text("第1章\n甲\n第2章\n乙\n第3章\n丙", "书", None, None).unwrap();
        owned.chapters[0].level = 0;
        owned.chapters[2].level = 2;
        let book = owned.as_book();
        // from_book 会分配新的稳定 ID：逐字与层级一致即可，ID 不参与比较。
        let round = OwnedBook::from_book(&book);
        assert_eq!(round.to_text(), owned.to_text());
        assert_eq!(round.chapters.len(), owned.chapters.len());
        for (a, b) in round.chapters.iter().zip(&owned.chapters) {
            assert_eq!(a.level, b.level);
            assert_eq!(a.title, b.title);
        }
        for options in [
            ExportOptions {
                include_ncx: false, // EPUB2 不允许省略 NCX。
                ..ExportOptions::epub2_default()
            },
            ExportOptions::epub3_default(),
        ] {
            let bytes = write_book(&book, &options);
            let package = read_text(&bytes, "OEBPS/content.opf");
            assert!(package.contains(r#"<spine toc="ncxtoc">"#));
            let ncx = read_text(&bytes, "OEBPS/toc.ncx");
            let doc = parse(&ncx);
            let leaf = doc
                .descendants()
                .find(|n| n.attribute("src") == Some("chapter2.html"))
                .unwrap();
            assert_eq!(
                leaf.ancestors()
                    .filter(|n| n.has_tag_name("navPoint"))
                    .count(),
                3
            );
            for page in ["OEBPS/book-toc.html", "OEBPS/nav.xhtml"] {
                if options.version == EpubVersion::V2 && page.ends_with("nav.xhtml") {
                    continue;
                }
                let src = read_text(&bytes, page);
                let doc = parse(&src);
                let leaf = doc
                    .descendants()
                    .find(|n| n.attribute("href") == Some("chapter2.html"))
                    .unwrap();
                assert_eq!(leaf.ancestors().filter(|n| n.has_tag_name("li")).count(), 3);
            }
        }
    }

    #[test]
    fn subset_text_covers_generated_labels_and_metadata() {
        let owned =
            crate::model::OwnedBook::split_by_length("甲", "书名", Some("李明"), 20).unwrap();
        let text = font_text(&owned.as_book());
        for label in [
            "甲", "书名", "李明", "第1段", "封面", "目录", "导航", "正文",
        ] {
            assert!(text.contains(label), "遗漏 {label}");
        }
    }

    #[test]
    fn image_inventory_lists_all_refs_with_status() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("有.png"), b"png").unwrap();
        let owned = crate::model::OwnedBook::from_text(
            "第1章\n![a](有.png)\n![b](缺.png)\n![a](有.png)\n",
            "书",
            None,
            None,
        )
        .unwrap();
        let inv = image_inventory(&owned.as_book(), Some(tmp.path()));
        assert_eq!(
            inv,
            vec![("有.png".to_owned(), true), ("缺.png".to_owned(), false)]
        );
    }

    #[test]
    fn collect_images_reports_missing_and_unsupported_references() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("有.png"), b"png-bytes").unwrap();
        fs::write(tmp.path().join("空.png"), b"").unwrap();
        let owned = crate::model::OwnedBook::from_text(
            "第1章\n![有](有.png)\n![缺](缺.png)\n![空](空.png)\n![格式](图.webp)\n![有](有.png)\n",
            "书",
            None,
            None,
        )
        .unwrap();
        let book = owned.as_book();
        let images = collect_images(&book, Some(tmp.path()));
        assert_eq!(images.items.len(), 1);
        assert_eq!(images.missing, vec!["缺.png", "空.png", "图.webp"]);
        // 无基准目录时相对路径全部无法解析，同样逐项列出。
        assert_eq!(
            missing_images(&book, None),
            vec!["有.png", "缺.png", "空.png", "图.webp"]
        );
    }

    /// P0-05 回归：路径含空格的插图引用可识别、可嵌入、可渲染。
    #[test]
    fn image_paths_with_spaces_are_recognized_and_embedded() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("图片 1.png"), b"png-bytes").unwrap();
        let owned =
            crate::model::OwnedBook::from_text("第1章\n![插图](图片 1.png)\n", "书", None, None)
                .unwrap();
        let book = owned.as_book();
        let images = collect_images(&book, Some(tmp.path()));
        assert_eq!(images.items.len(), 1);
        assert!(images.missing.is_empty());
        assert!(images.by_path.contains_key("图片 1.png"));
        let segs = line_segments("![插图](图片 1.png)", &images);
        assert!(matches!(segs.as_slice(), [Segment::Img { alt, .. }] if alt == "插图"));
        // 首尾空白不影响解析（同一键）。
        let owned =
            crate::model::OwnedBook::from_text("第1章\n![插图]( 图片 1.png )\n", "书", None, None)
                .unwrap();
        let book = owned.as_book();
        assert!(missing_images(&book, Some(tmp.path())).is_empty());
    }

    /// NG-012 #11：不同目录的同名插图按完整相对路径去重，分别嵌入为独立项，
    /// 字节互不串扰；同一引用跨章重复只收集一次。
    #[test]
    fn same_name_images_in_different_dirs_are_distinct_items() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("a")).unwrap();
        fs::create_dir_all(tmp.path().join("b")).unwrap();
        fs::write(tmp.path().join("a/pic.png"), b"png-A").unwrap();
        fs::write(tmp.path().join("b/pic.png"), b"png-B").unwrap();
        let owned = crate::model::OwnedBook::from_text(
            "第1章\n![A](a/pic.png)\n![B](b/pic.png)\n第2章\n![A再次](a/pic.png)\n",
            "书",
            None,
            None,
        )
        .unwrap();
        let book = owned.as_book();
        let images = collect_images(&book, Some(tmp.path()));
        assert!(images.missing.is_empty());
        assert_eq!(images.items.len(), 2, "同名不同目录各成一项，跨章重复去重");
        assert_eq!(images.by_path["a/pic.png"], 0);
        assert_eq!(images.by_path["b/pic.png"], 1);
        assert_eq!(images.items[0].bytes, b"png-A");
        assert_eq!(images.items[1].bytes, b"png-B");
        assert_eq!(images.items[0].href, "images/img0.png");
        assert_eq!(images.items[1].href, "images/img1.png");
    }

    #[test]
    fn nested_ncx_parent_child_and_play_order() {
        let bytes = write_book(&nested_sample(), &ExportOptions::epub3_default());
        let src = read_text(&bytes, "OEBPS/toc.ncx");
        let doc = parse(&src);
        assert!(doc.descendants().any(
            |n| n.attribute("name") == Some("dtb:depth") && n.attribute("content") == Some("3")
        ));
        let label = |n: roxmltree::Node| {
            n.descendants()
                .find(|d| d.has_tag_name("text"))
                .unwrap()
                .text()
                .unwrap()
                .to_owned()
        };
        let content = |n: roxmltree::Node| {
            n.children()
                .find(|d| d.has_tag_name("content"))
                .unwrap()
                .attribute("src")
                .unwrap()
                .to_owned()
        };
        fn kids<'a, 'i>(n: roxmltree::Node<'a, 'i>) -> Vec<roxmltree::Node<'a, 'i>> {
            tagged(n, "navPoint")
        }
        let map = doc
            .descendants()
            .find(|n| n.has_tag_name("navMap"))
            .unwrap();
        let tops = kids(map);
        // 封面/目录两个前置 navPoint 保持现状，随后是两卷。
        assert_eq!(tops.len(), 4);
        assert_eq!(label(tops[0]), "封面");
        assert_eq!(content(tops[0]), "cover.html");
        assert_eq!(label(tops[1]), "目录");
        assert_eq!(content(tops[1]), "book-toc.html");
        // 卷一无 heading：content 指向其下第一个章。
        assert_eq!(label(tops[2]), "第一卷 起风");
        assert_eq!(content(tops[2]), "chapter1.html");
        let vol1 = kids(tops[2]);
        assert_eq!(vol1.len(), 2);
        assert_eq!(label(vol1[0]), "第1章 码头");
        assert_eq!(content(vol1[0]), "chapter1.html");
        assert_eq!(label(vol1[1]), "第2章 小船");
        assert_eq!(content(vol1[1]), "chapter3.html");
        assert!(kids(vol1[1]).is_empty());
        // 节挂在当前章下。
        let secs = kids(vol1[0]);
        assert_eq!(secs.len(), 1);
        assert_eq!(label(secs[0]), "第1节 灯");
        assert_eq!(content(secs[0]), "chapter2.html");
        // 卷二有 heading：content 指向卷自身章节。
        assert_eq!(label(tops[3]), "第二卷 归航");
        assert_eq!(content(tops[3]), "chapter4.html");
        let vol2 = kids(tops[3]);
        assert_eq!(vol2.len(), 1);
        assert_eq!(label(vol2[0]), "第3章 岸");
        assert_eq!(content(vol2[0]), "chapter5.html");
        // playOrder 与 id 按文档顺序连续递增。
        let points: Vec<_> = doc
            .descendants()
            .filter(|n| n.has_tag_name("navPoint"))
            .collect();
        for (i, p) in points.iter().enumerate() {
            let o = (i + 1).to_string();
            assert_eq!(p.attribute("playOrder"), Some(o.as_str()));
            assert_eq!(p.attribute("id"), Some(format!("nav{o}").as_str()));
        }
        assert_eq!(points.len(), 8);
    }

    #[test]
    fn nested_nav_ol_mirrors_ncx() {
        let bytes = write_book(&nested_sample(), &ExportOptions::epub3_default());
        let src = read_text(&bytes, "OEBPS/nav.xhtml");
        let doc = parse(&src);
        fn a_of<'a, 'i>(n: roxmltree::Node<'a, 'i>) -> roxmltree::Node<'a, 'i> {
            first_tagged(n, "a")
        }
        fn lis<'a, 'i>(n: roxmltree::Node<'a, 'i>) -> Vec<roxmltree::Node<'a, 'i>> {
            tagged(n, "li")
        }
        let ol = toc_nav(&doc)
            .children()
            .find(|n| n.has_tag_name("ol"))
            .unwrap();
        let tops = lis(ol);
        assert_eq!(tops.len(), 4);
        assert_eq!(a_of(tops[0]).attribute("href"), Some("cover.html"));
        assert_eq!(a_of(tops[1]).attribute("href"), Some("book-toc.html"));
        assert_eq!(a_of(tops[2]).text(), Some("第一卷 起风"));
        assert_eq!(a_of(tops[2]).attribute("href"), Some("chapter1.html"));
        let sub = tops[2].children().find(|n| n.has_tag_name("ol")).unwrap();
        let chapters = lis(sub);
        assert_eq!(chapters.len(), 2);
        assert_eq!(a_of(chapters[0]).text(), Some("第1章 码头"));
        assert_eq!(a_of(chapters[1]).text(), Some("第2章 小船"));
        assert!(chapters[1]
            .children()
            .find(|n| n.has_tag_name("ol"))
            .is_none());
        let sec_ol = chapters[0]
            .children()
            .find(|n| n.has_tag_name("ol"))
            .unwrap();
        let secs = lis(sec_ol);
        assert_eq!(secs.len(), 1);
        assert_eq!(a_of(secs[0]).text(), Some("第1节 灯"));
        assert_eq!(a_of(secs[0]).attribute("href"), Some("chapter2.html"));
        assert_eq!(a_of(tops[3]).text(), Some("第二卷 归航"));
        assert_eq!(a_of(tops[3]).attribute("href"), Some("chapter4.html"));
        let vol2 = lis(tops[3].children().find(|n| n.has_tag_name("ol")).unwrap());
        assert_eq!(vol2.len(), 1);
        assert_eq!(a_of(vol2[0]).text(), Some("第3章 岸"));
        // landmarks 不受嵌套影响。
        assert!(doc.descendants().any(|n| {
            n.has_tag_name("nav")
                && n.attribute(("http://www.idpf.org/2007/ops", "type")) == Some("landmarks")
        }));
    }

    #[test]
    fn sections_without_volumes_nest_under_chapters() {
        let book = crate::chapter::split(
            "第1章 起\n甲\n第1节 承\n乙\n第2章 转\n丙\n",
            "无卷书",
            None,
            None,
        )
        .unwrap();
        let bytes = write_book(&book, &ExportOptions::epub3_default());
        let src = read_text(&bytes, "OEBPS/toc.ncx");
        let doc = parse(&src);
        assert!(doc.descendants().any(
            |n| n.attribute("name") == Some("dtb:depth") && n.attribute("content") == Some("2")
        ));
        let map = doc
            .descendants()
            .find(|n| n.has_tag_name("navMap"))
            .unwrap();
        let tops: Vec<_> = map
            .children()
            .filter(|n| n.has_tag_name("navPoint"))
            .collect();
        // 封面、目录、第1章、第2章为顶层；节挂在第1章下。
        assert_eq!(tops.len(), 4);
        let ch1_kids: Vec<_> = tops[2]
            .children()
            .filter(|n| n.has_tag_name("navPoint"))
            .collect();
        assert_eq!(ch1_kids.len(), 1);
        assert_eq!(
            ch1_kids[0]
                .descendants()
                .find(|n| n.has_tag_name("text"))
                .unwrap()
                .text(),
            Some("第1节 承")
        );
        assert!(tops[3]
            .children()
            .find(|n| n.has_tag_name("navPoint"))
            .is_none());
        let src = read_text(&bytes, "OEBPS/nav.xhtml");
        let doc = parse(&src);
        let ol = toc_nav(&doc)
            .children()
            .find(|n| n.has_tag_name("ol"))
            .unwrap();
        let tops: Vec<_> = ol.children().filter(|n| n.has_tag_name("li")).collect();
        assert_eq!(tops.len(), 4);
        let sub = tops[2].children().find(|n| n.has_tag_name("ol")).unwrap();
        let secs: Vec<_> = sub.children().filter(|n| n.has_tag_name("li")).collect();
        assert_eq!(secs.len(), 1);
        assert_eq!(
            secs[0]
                .children()
                .find(|n| n.has_tag_name("a"))
                .unwrap()
                .text(),
            Some("第1节 承")
        );
    }

    /// 全 level1（默认小说情形）：NCX 与 nav 必须与旧平铺版逐字节一致。
    /// 期望串按改动前的平铺实现原样冻结。
    #[test]
    fn all_level1_toc_is_byte_identical_to_legacy_flat() {
        let book = sample(); // “序 <一>”与“终”均为 level1，含 XML 转义。
        assert!(book.chapters.iter().all(|c| c.level == 1));
        let author = book.author.as_deref().filter(|s| !s.trim().is_empty());
        let uid = identifier(&book, author, &Cover::Text, None).unwrap();
        let bytes = write_book(&book, &ExportOptions::epub3_default());

        let mut expected_ncx = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1" xml:lang="zh-CN">
<head>
  <meta name="dtb:uid" content="{uid}"/>
  <meta name="dtb:depth" content="1"/>
  <meta name="dtb:totalPageCount" content="0"/>
  <meta name="dtb:maxPageNumber" content="0"/>
</head>
<docTitle><text>{}</text></docTitle>
<navMap>
  <navPoint id="nav1" playOrder="1"><navLabel><text>封面</text></navLabel><content src="cover.html"/></navPoint>
  <navPoint id="nav2" playOrder="2"><navLabel><text>目录</text></navLabel><content src="book-toc.html"/></navPoint>
"#,
            Xml(&book.title)
        );
        for (i, chapter) in book.chapters.iter().enumerate() {
            let order = i + 3;
            expected_ncx.push_str(&format!(
                r#"  <navPoint id="nav{order}" playOrder="{order}"><navLabel><text>{}</text></navLabel><content src="chapter{i}.html"/></navPoint>
"#,
                Xml(&chapter.title)
            ));
        }
        expected_ncx.push_str("</navMap></ncx>\n");
        assert_eq!(read_text(&bytes, "OEBPS/toc.ncx"), expected_ncx);

        let mut expected_nav = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="zh-CN" lang="zh-CN">
<head><title>目录</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>
<nav epub:type="toc" id="toc">
<h1>目录</h1>
<ol>
<li><a href="cover.html">封面</a></li>
<li><a href="book-toc.html">目录</a></li>
"#,
        );
        for (i, chapter) in book.chapters.iter().enumerate() {
            expected_nav.push_str(&format!(
                "<li><a href=\"chapter{i}.html\">{}</a></li>\n",
                Xml(&chapter.title)
            ));
        }
        expected_nav.push_str(
            r#"</ol>
</nav>
<nav epub:type="landmarks">
<h2>导航</h2>
<ol>
<li><a epub:type="cover" href="cover.html">封面</a></li>
<li><a epub:type="toc" href="book-toc.html">目录</a></li>
<li><a epub:type="bodymatter" href="chapter0.html">正文</a></li>
</ol>
</nav>
</body></html>
"#,
        );
        assert_eq!(read_text(&bytes, "OEBPS/nav.xhtml"), expected_nav);

        // EPUB2 的 NCX 与 EPUB3 附带的 NCX 也逐字节一致。
        let v2 = write_book(&book, &ExportOptions::epub2_default());
        assert_eq!(
            read_text(&v2, "OEBPS/toc.ncx"),
            read_text(&bytes, "OEBPS/toc.ncx")
        );
    }
}
