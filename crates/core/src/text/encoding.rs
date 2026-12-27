//! 编码探测、解码与回写。探测优先级：BOM → 交错 NUL 的 UTF-16 → 合法 UTF-8 → GB18030。
//! 无 BOM 的纯中文 UTF-16 可能没有字节序线索，此时请用 [`decode_with_encoding`] 指定编码。
//! BIG5 不参与自动探测，只能通过 [`decode_with_encoding`] 手动指定（见 [`Encoding::Big5`]）。

use encoding_rs::{BIG5, GB18030, UTF_16BE, UTF_16LE, UTF_8};

/// 探测到的源编码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Gb18030,
    /// BIG5（繁体中文旧编码）。**不参与自动嗅探**：BIG5 与 GB18030 的双字节
    /// 空间大量重叠，自动猜测会把简体 GB18030 文件误判为 BIG5（反之亦然），
    /// 因此 [`sniff`] 永远不会返回此值，只能用 [`decode_with_encoding`] 手动指定。
    Big5,
}

impl Encoding {
    /// 对应的 `encoding_rs` 编码。回写请用 [`encode`]，该库的 UTF-16 编码器实际输出 UTF-8。
    pub fn rs(self) -> &'static encoding_rs::Encoding {
        match self {
            Encoding::Utf8 | Encoding::Utf8Bom => UTF_8,
            Encoding::Utf16Le => UTF_16LE,
            Encoding::Utf16Be => UTF_16BE,
            Encoding::Gb18030 => GB18030,
            Encoding::Big5 => BIG5,
        }
    }

    /// 仅表示旧接口的默认写入策略，不表示源文件的实际 BOM 状态。
    #[deprecated(
        note = "请使用 sniff_with_meta 或 decode_strict_with_meta 返回的 EncodingMeta.has_bom"
    )]
    pub fn has_bom(self) -> bool {
        matches!(
            self,
            Encoding::Utf8Bom | Encoding::Utf16Le | Encoding::Utf16Be
        )
    }

    fn bom(self) -> &'static [u8] {
        match self {
            Encoding::Utf8 | Encoding::Utf8Bom => b"\xEF\xBB\xBF",
            Encoding::Utf16Le => b"\xFF\xFE",
            Encoding::Utf16Be => b"\xFE\xFF",
            Encoding::Gb18030 | Encoding::Big5 => b"",
        }
    }
}

/// 源文件的编码与实际 BOM 状态，可直接传给 [`encode`] 回写。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodingMeta {
    pub encoding: Encoding,
    pub has_bom: bool,
}

/// 判定依据而非概率。没有 BOM 时，即使解码成功也不能证明编码唯一。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionBasis {
    Bom,
    InterleavedNul,
    ValidUtf8,
    LegacyFallback,
}

impl EncodingMeta {
    /// 解释自动探测结果；手选编码时以用户选择为准，不使用此推断。
    pub fn detection_basis(self) -> DetectionBasis {
        if self.has_bom {
            return DetectionBasis::Bom;
        }
        match self.encoding {
            Encoding::Utf16Le | Encoding::Utf16Be => DetectionBasis::InterleavedNul,
            Encoding::Utf8 | Encoding::Utf8Bom => DetectionBasis::ValidUtf8,
            // Big5 不会被自动探测；手选时同样按旧编码回退解释。
            Encoding::Gb18030 | Encoding::Big5 => DetectionBasis::LegacyFallback,
        }
    }

    // 只剥离实际探测到的一个 BOM。正文开头的 U+FEFF 必须保留.
    fn payload(self, bytes: &[u8]) -> &[u8] {
        if self.has_bom {
            &bytes[self.encoding.bom().len()..]
        } else {
            bytes
        }
    }
}

fn bom_encoding(bytes: &[u8]) -> Option<Encoding> {
    [Encoding::Utf8Bom, Encoding::Utf16Le, Encoding::Utf16Be]
        .into_iter()
        .find(|enc| bytes.starts_with(enc.bom()))
}

/// 探测字节流的编码（不分配）。
pub fn sniff(bytes: &[u8]) -> Encoding {
    sniff_with_meta(bytes).encoding
}

/// 探测编码，同时记录文件是否实际带 BOM。
pub fn sniff_with_meta(bytes: &[u8]) -> EncodingMeta {
    let bom = bom_encoding(bytes);
    let encoding = bom.or_else(|| sniff_utf16(bytes)).unwrap_or_else(|| {
        if std::str::from_utf8(bytes).is_ok() {
            Encoding::Utf8
        } else {
            Encoding::Gb18030
        }
    });
    EncodingMeta {
        encoding,
        has_bom: bom.is_some(),
    }
}

fn sniff_utf16(bytes: &[u8]) -> Option<Encoding> {
    // ASCII 的 UTF-16 字节也能通过 UTF-8 校验。只统计与可见 ASCII 或常用空白配对的
    // NUL，要求明显偏向一个字节序，避免把全零或偶发的内嵌 NUL 当作 UTF-16。
    let sample = &bytes[..bytes.len().min(4096)];
    let mut le = 0;
    let mut be = 0;
    for pair in sample.as_chunks::<2>().0 {
        match pair {
            [b'\t' | b'\n' | b'\r' | b' '..=b'~', 0] => le += 1,
            [0, b'\t' | b'\n' | b'\r' | b' '..=b'~'] => be += 1,
            _ => {}
        }
    }
    // 至少 1/8 码元提供同向信号。短混排只有一个信号时，优先保留合法 UTF-8，
    // 但单个 ASCII 宽字符（如 A\0）仍按 UTF-16 处理。
    let hits = le.max(be);
    if hits == 0 || hits * 8 < sample.len() / 2 || hits < 2 * le.min(be) {
        return None;
    }
    if hits == 1 && sample.len() != 2 && std::str::from_utf8(sample).is_ok() {
        return None;
    }
    Some(if le > be {
        Encoding::Utf16Le
    } else {
        Encoding::Utf16Be
    })
}

/// 宽容解码，非法序列以 U+FFFD 替代，保持旧接口。
pub fn decode(bytes: &[u8]) -> (String, Encoding) {
    let (text, meta) = decode_with_meta(bytes);
    (text, meta.encoding)
}

/// 宽容解码并保留 BOM 状态。需要无损编辑时请用 [`decode_strict_with_meta`]。
pub fn decode_with_meta(bytes: &[u8]) -> (String, EncodingMeta) {
    let meta = sniff_with_meta(bytes);
    let (text, _) = meta
        .encoding
        .rs()
        .decode_without_bom_handling(meta.payload(bytes));
    (text.into_owned(), meta)
}

/// 自动探测后严格解码，不用替换字符掩盖非法序列。严格性只针对探测到的编码。
pub fn decode_strict(bytes: &[u8]) -> crate::Result<(String, Encoding)> {
    let (text, meta) = decode_strict_with_meta(bytes)?;
    Ok((text, meta.encoding))
}

/// 自动探测后严格解码，保留回写所需的元数据。
pub fn decode_strict_with_meta(bytes: &[u8]) -> crate::Result<(String, EncodingMeta)> {
    decode_payload_strict(bytes, sniff_with_meta(bytes))
}

/// 手动指定编码并严格解码。UTF-8 的两种枚举值视为同一编码，BOM 以输入为准。
/// 若实际 BOM 与指定编码冲突则报错，不自动切换编码。
pub fn decode_with_encoding(
    bytes: &[u8],
    encoding: Encoding,
) -> crate::Result<(String, EncodingMeta)> {
    let bom = bom_encoding(bytes);
    if let Some(actual) = bom {
        if actual.rs() != encoding.rs() {
            return Err(crate::Error::Encoding(format!(
                "BOM 指示 {actual:?}，与指定编码 {encoding:?} 冲突"
            )));
        }
    }
    let meta = EncodingMeta {
        encoding: match encoding {
            Encoding::Utf8 | Encoding::Utf8Bom => bom.unwrap_or(Encoding::Utf8),
            _ => encoding,
        },
        has_bom: bom.is_some(),
    };
    decode_payload_strict(bytes, meta)
}

fn decode_payload_strict(
    bytes: &[u8],
    meta: EncodingMeta,
) -> crate::Result<(String, EncodingMeta)> {
    meta.encoding
        .rs()
        .decode_without_bom_handling_and_without_replacement(meta.payload(bytes))
        .map(|text| (text.into_owned(), meta))
        .ok_or_else(|| crate::Error::Encoding(format!("非法的 {:?} 字节序列", meta.encoding)))
}

/// 文本能否由目标编码表示。Rust `str` 总能表示为 UTF-8 或 UTF-16。
pub fn can_encode(text: &str, encoding: Encoding) -> bool {
    match encoding {
        Encoding::Gb18030 | Encoding::Big5 => encode_legacy(encoding, text).is_ok(),
        _ => true,
    }
}

fn encode_legacy(encoding: Encoding, text: &str) -> crate::Result<std::borrow::Cow<'_, [u8]>> {
    let (bytes, _, had_errors) = encoding.rs().encode(text);
    // encoding_rs 会把不可表示字符替换为 HTML 数字引用，不能将其写入原文。
    if had_errors {
        return Err(crate::Error::Encoding(format!(
            "文本含 {encoding:?} 无法表示的字符"
        )));
    }
    Ok(bytes)
}

/// 严格编码为文件字节，不转换换行。是否添加 BOM 以 `meta.has_bom` 为准。
pub fn encode(text: &str, meta: EncodingMeta) -> crate::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if meta.has_bom {
        match meta.encoding {
            Encoding::Gb18030 => {
                return Err(crate::Error::Encoding("GB18030 不支持 BOM".into()));
            }
            Encoding::Big5 => {
                return Err(crate::Error::Encoding("BIG5 不支持 BOM".into()));
            }
            _ => bytes.extend_from_slice(meta.encoding.bom()),
        }
    }
    match meta.encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => bytes.extend_from_slice(text.as_bytes()),
        Encoding::Utf16Le => bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes)),
        Encoding::Utf16Be => bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes)),
        Encoding::Gb18030 | Encoding::Big5 => {
            return Ok(encode_legacy(meta.encoding, text)?.into_owned());
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_plain() {
        let s = "第一章 归乡\r\n正文。";
        assert_eq!(sniff(s.as_bytes()), Encoding::Utf8);
        let (out, enc) = decode(s.as_bytes());
        assert_eq!(out, s);
        assert_eq!(enc, Encoding::Utf8);
    }

    #[test]
    fn utf8_bom_stripped() {
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice("序".as_bytes());
        assert_eq!(sniff(&b), Encoding::Utf8Bom);
        let (out, _) = decode(&b);
        assert_eq!(out, "序");
    }

    #[test]
    fn gb18030_legacy() {
        // “引号” 的 GB18030 编码（非 UTF-8），模拟 custreg.txt。
        let (gb, _, _) = GB18030.encode("引号引住的多行硬回车");
        assert_eq!(sniff(&gb), Encoding::Gb18030);
        let (out, enc) = decode(&gb);
        assert_eq!(out, "引号引住的多行硬回车");
        assert_eq!(enc, Encoding::Gb18030);
    }

    #[test]
    fn utf16_without_bom_keeps_first_character() {
        for (encoding, order) in [
            (Encoding::Utf16Le, u16::to_le_bytes as fn(u16) -> [u8; 2]),
            (Encoding::Utf16Be, u16::to_be_bytes),
        ] {
            for text in [
                "A",
                "AB",
                "Hello\r\n",
                "中A文",
                "章节AB",
                "第一章 中文混排内容\r\n第2节𠀀",
            ] {
                let bytes: Vec<_> = text.encode_utf16().flat_map(order).collect();
                let (out, meta) = decode_strict_with_meta(&bytes).unwrap();
                assert_eq!(meta.encoding, encoding, "{text}");
                assert!(!meta.has_bom);
                assert_eq!(out, text);
                assert_eq!(decode(&bytes), (out.clone(), encoding));
                assert_eq!(decode_strict(&bytes).unwrap(), (out.clone(), encoding));
                assert_eq!(encode(&out, meta).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn manual_utf16_chinese_without_nuls() {
        // “中文”没有 NUL；换序后仍可能是合法的 Unicode 文本。
        for (bytes, encoding) in [
            ([0x2D, 0x4E, 0x87, 0x65], Encoding::Utf16Le),
            ([0x4E, 0x2D, 0x65, 0x87], Encoding::Utf16Be),
        ] {
            let (out, meta) = decode_with_encoding(&bytes, encoding).unwrap();
            assert_eq!(out, "中文");
            assert_eq!(meta.encoding, encoding);
            assert!(!meta.has_bom);
            assert_eq!(encode(&out, meta).unwrap(), bytes);
        }
    }

    #[test]
    fn strip_exactly_one_bom_and_restore_it() {
        for encoding in [Encoding::Utf8Bom, Encoding::Utf16Le, Encoding::Utf16Be] {
            let meta = EncodingMeta {
                encoding,
                has_bom: true,
            };
            for text in ["", "\u{feff}正文𠀀\r\n", "\u{fffd}"] {
                let bytes = encode(text, meta).unwrap();
                let expected = (text.to_owned(), meta);
                assert_eq!(decode_with_meta(&bytes), expected);
                assert_eq!(decode_strict_with_meta(&bytes).unwrap(), expected);
                assert_eq!(decode_with_encoding(&bytes, encoding).unwrap(), expected);
            }
        }
    }

    #[test]
    fn manual_encoding_respects_bom() {
        let bytes = b"\xEF\xBB\xBFtext";
        let (text, meta) = decode_with_encoding(bytes, Encoding::Utf8).unwrap();
        assert_eq!(text, "text");
        assert_eq!(meta.encoding, Encoding::Utf8Bom);
        assert!(meta.has_bom);
        assert!(decode_with_encoding(bytes, Encoding::Gb18030).is_err());
        assert!(decode_with_encoding(b"\xFE\xFF\x00A", Encoding::Utf16Le).is_err());
        assert!(decode_with_encoding(b"\x80", Encoding::Utf8).is_err());
    }

    #[test]
    fn strict_rejects_malformed_input_but_legacy_decode_replaces() {
        for bytes in [
            &b"\xEF\xBB\xBF\xFF"[..], // 非法 UTF-8
            b"\xFF\xFEA",             // UTF-16LE 半个码元
            b"\xFE\xFF\xD8\x00",      // UTF-16BE 孤立高代理
            b"A\0B\0C",               // 无 BOM UTF-16LE 被截断
            b"\x81",                  // GB18030 不完整双字节
        ] {
            assert!(matches!(
                decode_strict(bytes),
                Err(crate::Error::Encoding(_))
            ));
            assert!(decode(bytes).0.contains('\u{fffd}'));
        }
    }

    #[test]
    fn utf8_empty_ascii_and_sparse_nuls() {
        for text in ["", "hello", "a\0bc", "\0\0\0\0", "中文\0mixed"] {
            let (out, meta) = decode_strict_with_meta(text.as_bytes()).unwrap();
            assert_eq!(out, text);
            assert_eq!(meta.encoding, Encoding::Utf8);
            assert!(!meta.has_bom);
            assert_eq!(encode(&out, meta).unwrap(), text.as_bytes());
        }
    }

    #[test]
    fn gb18030_write_is_strict() {
        let encoding = Encoding::Gb18030;
        let meta = EncodingMeta {
            encoding,
            has_bom: false,
        };
        let text = "第一章 ABC 𠀀";
        assert!(can_encode(text, encoding));
        let bytes = encode(text, meta).unwrap();
        let expected = (text.to_owned(), meta);
        assert_eq!(decode_strict_with_meta(&bytes).unwrap(), expected);
        let with_bom = EncodingMeta {
            has_bom: true,
            ..meta
        };
        assert!(encode(text, with_bom).is_err());
        // WHATWG GB18030 特例：U+E5E5 不可编码，禁止静默回写为 HTML 数字引用。
        assert!(!can_encode("\u{e5e5}", encoding));
        assert!(encode("\u{e5e5}", meta).is_err());
        assert!(can_encode("\u{e5e5}", Encoding::Utf16Be));
    }

    #[test]
    fn utf16le_bom() {
        let mut b = vec![0xFF, 0xFE];
        for u in "章节".encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(sniff(&b), Encoding::Utf16Le);
        let (out, _) = decode(&b);
        assert_eq!(out, "章节");
    }
}
