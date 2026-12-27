//! 字体子集化：按文本实际用字裁剪 TTF/TTC/OTF，供 EPUB 内嵌字体瘦身。
//!
//! 基于 [`allsorts::subset`]：收集文本中出现的字符对应的 glyph id（连同必须
//! 首位的 `.notdef`），重建 `cmap` 并裁剪 `glyf/loca/hmtx`（CFF 字体则裁剪
//! CharString）。复合字形依赖的组件字形由 allsorts 自动补入。TTC 集合只取
//! 第一个字面；输出为带 Unicode `cmap` 的独立 sfnt（TTF/OTF），适合 EPUB/网页
//! 内嵌（浏览器拒绝仅含 Mac Roman `cmap` 的字体，故固定 Unicode 目标）。

use std::collections::BTreeSet;

use allsorts::binary::read::ReadScope;
use allsorts::font::MatchingPresentation;
use allsorts::font_data::FontData;
use allsorts::subset::{subset, CmapTarget, SubsetProfile};
use allsorts::Font;

use crate::{Error, Result};

/// 按 `text` 中出现的字符子集化 `font`（TTF/TTC/OTF 原始字节）。
///
/// - TTC 集合取第一个字面；复合字形的组件字形自动保留。
/// - 输出保留最小合法表集：`cmap/head/hhea/hmtx/maxp/name/OS/2/post`，
///   外加 `glyf/loca`（TrueType）或 `CFF`（OpenType）；`cmap` 重建为 Unicode。
/// - 字体缺字的字符被跳过；文本为空或全部缺字时输出仅含 `.notdef` 的最小字体。
///
/// # Errors
/// 输入为空、无法解析为字体、缺少必要表或子集化失败时返回 [`Error::Book`]。
pub fn subset_ttf(font: &[u8], text: &str) -> Result<Vec<u8>> {
    if font.is_empty() {
        return Err(Error::Book("字体子集化失败: 输入为空".into()));
    }
    let data = ReadScope::new(font)
        .read::<FontData<'_>>()
        .map_err(|e| Error::Book(format!("字体子集化失败: 无法解析字体: {e}")))?;
    // TTC 时 index 0 即第一个字面；单字体同样适用。
    let provider = data
        .table_provider(0)
        .map_err(|e| Error::Book(format!("字体子集化失败: 读取字面失败: {e}")))?;
    let mut face =
        Font::new(provider).map_err(|e| Error::Book(format!("字体子集化失败: 字体不可用: {e}")))?;

    // glyph 0（.notdef）必须存在且位于首位；其余去重并升序。
    let mut used = BTreeSet::new();
    for ch in text.chars() {
        let (gid, _) = face.lookup_glyph_index(ch, MatchingPresentation::NotRequired, None);
        if gid != 0 {
            used.insert(gid);
        }
    }
    let mut glyph_ids = vec![0u16];
    glyph_ids.extend(used);

    subset(
        &face.font_table_provider,
        &glyph_ids,
        &SubsetProfile::Minimal,
        CmapTarget::Unicode,
    )
    .map_err(|e| Error::Book(format!("字体子集化失败: {e}")))
}
