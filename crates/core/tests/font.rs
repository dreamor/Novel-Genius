//! 字体子集化测试：系统 CJK 字体真实裁剪 + 不依赖系统字体的错误路径。

use allsorts::binary::read::ReadScope;
use allsorts::font::MatchingPresentation;
use allsorts::font_data::FontData;
use allsorts::Font;
use novel_genius_core::font::subset_ttf;
use novel_genius_core::Error;

/// 候选系统 CJK 字体（macOS），按优先级取第一个存在的。
const CJK_FONTS: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Songti.ttc",
    "/System/Library/Fonts/PingFang.ttc",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "/System/Library/Fonts/STHeiti Light.ttc",
    "/Library/Fonts/Arial Unicode.ttf",
];

fn system_cjk_font() -> Option<(&'static str, Vec<u8>)> {
    CJK_FONTS
        .iter()
        .find_map(|p| std::fs::read(p).ok().map(|b| (*p, b)))
}

#[test]
fn subset_cjk_font_shrinks_and_stays_readable() {
    // 本机（macOS）存在候选字体时真实执行；无候选字体的机器打印说明后跳过。
    let Some((path, bytes)) = system_cjk_font() else {
        eprintln!("跳过：未找到系统 CJK 字体，候选路径: {CJK_FONTS:?}");
        return;
    };
    let text = "你好世界";
    let out = subset_ttf(&bytes, text).unwrap_or_else(|e| panic!("{path} 子集化失败: {e}"));

    assert!(!out.is_empty(), "子集输出为空");
    eprintln!(
        "{path}: {} -> {} 字节（{:.2}%）",
        bytes.len(),
        out.len(),
        out.len() as f64 * 100.0 / bytes.len() as f64
    );
    assert!(
        out.len() < bytes.len(),
        "子集应小于原文件: {} >= {} ({path})",
        out.len(),
        bytes.len()
    );

    // 输出可被 allsorts 重新读取，且文本中每个字符的字形仍保留。
    let data = ReadScope::new(&out)
        .read::<FontData<'_>>()
        .expect("子集输出应可重新解析");
    let provider = data.table_provider(0).expect("子集应含字面");
    let mut face = Font::new(provider).expect("子集应可构造 Font");
    for ch in text.chars() {
        let (gid, _) = face.lookup_glyph_index(ch, MatchingPresentation::NotRequired, None);
        assert_ne!(gid, 0, "字符 {ch} 的字形应保留");
    }
    // 4 个汉字 + .notdef（复合组件少量增补），远小于原字体规模。
    assert!(face.num_glyphs() < 64, "字形数异常: {}", face.num_glyphs());
    // 未纳入文本的 ASCII 字符映射应已被裁掉。
    let (gid, _) = face.lookup_glyph_index('A', MatchingPresentation::NotRequired, None);
    assert_eq!(gid, 0, "未用字符 'A' 不应再有映射");
}

#[test]
fn empty_input_is_book_error() {
    let err = subset_ttf(&[], "你好").unwrap_err();
    assert!(matches!(err, Error::Book(_)), "应为 Book 错误: {err:?}");
}

#[test]
fn garbage_input_is_book_error() {
    let cases: &[&[u8]] = &[
        b"not a font at all",
        // 合法 TTF magic 但目录/数据是垃圾。
        &[0x00, 0x01, 0x00, 0x00, 0xDE, 0xAD, 0xBE, 0xEF],
        &[0xFF; 64],
    ];
    for bad in cases {
        let err = subset_ttf(bad, "你好").unwrap_err();
        assert!(matches!(err, Error::Book(_)), "应为 Book 错误: {err:?}");
    }
}

#[test]
fn publication_export_subsets_embed_font_per_book() {
    use novel_genius_core::{epub::ExportOptions, model::OwnedBook, publication};
    use std::io::Read;
    let Some((path, bytes)) = system_cjk_font() else {
        eprintln!("跳过：未找到系统 CJK 字体");
        return;
    };
    let book = OwnedBook::split_by_length("你好世界\n", "字体书", Some("李明"), 100).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("export");
    let opts = ExportOptions {
        embed_font: Some(bytes.clone()),
        ..ExportOptions::epub2_default()
    };
    publication::export_with_options(&book.as_book(), &out, &[], None, &opts).unwrap();
    let epub = std::fs::read(out.join("book.epub")).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub)).unwrap();
    let mut font = Vec::new();
    zip.by_name("OEBPS/font.ttf")
        .unwrap()
        .read_to_end(&mut font)
        .unwrap();
    assert!(!font.is_empty());
    assert!(
        font.len() < bytes.len(),
        "{path}: 子集 {} 应小于原字体 {}",
        font.len(),
        bytes.len()
    );
    // 从产物回读正文、封面、无物理标题的生成章节名及导航文字所需的字形。
    let data = ReadScope::new(&font).read::<FontData<'_>>().unwrap();
    let provider = data.table_provider(0).unwrap();
    let mut face = Font::new(provider).unwrap();
    for ch in "你好世界字体书李明第1段封面目录导航正文".chars() {
        let (gid, _) = face.lookup_glyph_index(ch, MatchingPresentation::NotRequired, None);
        assert_ne!(gid, 0, "字符 {ch} 字形应保留");
    }
}
