//! BIG5 编码支持的黑盒测试。所有正文均为自造样本，不依赖真实小说。
//! BIG5 不参与自动嗅探（与 GB18030 字节空间重叠），只能手动指定。
use encoding_rs::BIG5;
use novel_genius_core::{
    project::{encoding_label, parse_encoding_label, Project},
    rulelib::RuleLibrary,
    text::{
        can_encode, decode, decode_strict_with_meta, decode_with_encoding, encode, sniff,
        sniff_with_meta, DetectionBasis, Encoding, EncodingMeta,
    },
    Error,
};

const SAMPLE: &str =
    "第一章 歸鄉\r\n繁體中文常用字：龍龜鬱蔥，臺灣臺北。\r\n「引號」與標點……——測試。";

fn big5_bytes(text: &str) -> Vec<u8> {
    let (bytes, _, had_errors) = BIG5.encode(text);
    assert!(!had_errors, "样本必须可被 BIG5 表示");
    bytes.into_owned()
}

fn big5_meta() -> EncodingMeta {
    EncodingMeta {
        encoding: Encoding::Big5,
        has_bom: false,
    }
}

#[test]
fn manual_big5_decode_and_encode_round_trip() {
    let bytes = big5_bytes(SAMPLE);
    let (text, meta) = decode_with_encoding(&bytes, Encoding::Big5).unwrap();
    assert_eq!(text, SAMPLE);
    assert_eq!(meta, big5_meta());
    assert_eq!(meta.detection_basis(), DetectionBasis::LegacyFallback);
    // 回写必须逐字节还原，且再次手动解码仍无损。
    assert_eq!(encode(&text, meta).unwrap(), bytes);
    assert_eq!(
        decode_with_encoding(&encode(&text, meta).unwrap(), Encoding::Big5).unwrap(),
        (SAMPLE.to_owned(), big5_meta())
    );
    assert!(can_encode(SAMPLE, Encoding::Big5));
}

#[test]
fn big5_ascii_prefix_decodes_like_utf8() {
    let text = "Chapter 1\r\nASCII only.";
    let (out, meta) = decode_with_encoding(text.as_bytes(), Encoding::Big5).unwrap();
    assert_eq!(out, text);
    assert_eq!(meta, big5_meta());
    assert_eq!(encode(&out, meta).unwrap(), text.as_bytes());
}

#[test]
fn big5_strict_rejects_malformed_bytes() {
    for bytes in [
        &b"\xA1"[..], // 不完整双字节
        b"\xA1\x7F",  // 0x7F 不是合法尾字节
        b"\x81\x40",  // 0x81 不是合法首字节（GB18030 才允许）
        b"\xFF\xA1",  // 0xFF 超出首字节范围（0x81..=0xFE）
        b"\xA1\xFF",  // 0xFF 超出尾字节范围
        b"OK\xA1",    // 前缀合法但结尾截断
    ] {
        assert!(
            matches!(
                decode_with_encoding(bytes, Encoding::Big5),
                Err(Error::Encoding(_))
            ),
            "{bytes:?} 应被严格拒绝"
        );
    }
}

#[test]
fn big5_encode_rejects_unrepresentable_characters() {
    // 扩展 B 区汉字与 emoji 均不在 BIG5 中，禁止静默替换为 HTML 数字引用。
    for text in ["第一章 𠀀", "繁體😊混排"] {
        assert!(!can_encode(text, Encoding::Big5));
        assert!(matches!(encode(text, big5_meta()), Err(Error::Encoding(_))));
        // 同样的文本总能写成 UTF-16。
        assert!(can_encode(text, Encoding::Utf16Be));
    }
}

#[test]
fn big5_has_no_bom_variant() {
    assert!(encode(
        SAMPLE,
        EncodingMeta {
            has_bom: true,
            ..big5_meta()
        }
    )
    .is_err());
    // 带 UTF-8 BOM 的文件与手选 BIG5 冲突，必须报错而不是静默切换。
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(&big5_bytes(SAMPLE));
    assert!(decode_with_encoding(&with_bom, Encoding::Big5).is_err());
}

#[test]
fn sniff_never_reports_big5() {
    let bytes = big5_bytes(SAMPLE);
    // BIG5 双字节序列不是合法 UTF-8，自动嗅探落入 GB18030 兜底，
    // 解出的是乱码而非原文——这正是必须手动指定 BIG5 的原因。
    assert_eq!(sniff(&bytes), Encoding::Gb18030);
    let meta = sniff_with_meta(&bytes);
    assert_eq!(meta.encoding, Encoding::Gb18030);
    assert!(!meta.has_bom);
    let (garbled, enc) = decode(&bytes);
    assert_eq!(enc, Encoding::Gb18030);
    assert_ne!(garbled, SAMPLE);
    // 严格自动解码同样按 GB18030 解释（若字节恰好合法），绝不返回 Big5。
    if let Ok((_, auto_meta)) = decode_strict_with_meta(&bytes) {
        assert_ne!(auto_meta.encoding, Encoding::Big5);
    }
}

#[test]
fn project_big5_label_round_trip_and_legacy_labels_unchanged() {
    assert_eq!(encoding_label(big5_meta()), "big5");
    assert_eq!(parse_encoding_label("big5").unwrap(), big5_meta());
    // BIG5 无 BOM 变体。
    assert!(parse_encoding_label("big5-bom").is_err());
    // 旧标签不受影响。
    for (label, encoding) in [
        ("utf-8", Encoding::Utf8),
        ("gb18030", Encoding::Gb18030),
        ("utf-16le", Encoding::Utf16Le),
        ("utf-16be", Encoding::Utf16Be),
    ] {
        assert_eq!(parse_encoding_label(label).unwrap().encoding, encoding);
    }

    let meta = big5_meta();
    let project = Project::from_source_text(
        SAMPLE,
        "書",
        Some("作者"),
        RuleLibrary::default(),
        meta,
        None,
    )
    .unwrap();
    assert_eq!(project.encoding, "big5");
    let json = project.to_json().unwrap();
    let back = Project::from_json(&json).unwrap();
    assert_eq!(back.encoding_meta().unwrap(), meta);
    assert_eq!(back.source_text().unwrap(), SAMPLE);

    // 旧项目文件（无 big5 标签）仍可加载；把标签改回 gb18030 模拟旧存档。
    let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
    old["encoding"] = serde_json::json!("gb18030");
    let legacy = Project::from_json(&old.to_string()).unwrap();
    assert_eq!(legacy.encoding_meta().unwrap().encoding, Encoding::Gb18030);
}
