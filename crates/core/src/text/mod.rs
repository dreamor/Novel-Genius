//! 文本层：编码探测/解码、换行归一化、（后续）Rope 缓冲与行索引、字符统计。

pub mod encoding;
pub mod newline;

pub use encoding::{
    can_encode, decode, decode_strict, decode_strict_with_meta, decode_with_encoding,
    decode_with_meta, encode, sniff, sniff_with_meta, DetectionBasis, Encoding, EncodingMeta,
};
pub use newline::{detect_newline, normalize_to_lf, restore_newline, Newline};
