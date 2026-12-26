//! txtFormat 方言兼容层。只在导入规则时启用，原生规则不改写。

use std::borrow::Cow;

/// 只转换未转义的四位码点，例如 `\x4e00`。保留两位、花括号、字面反斜杠和 `\Q...\E`。
pub(super) fn adapt_hex(mut pattern: &str) -> String {
    let mut result = String::with_capacity(pattern.len());
    let mut quoted = false;
    while let Some((plain, rest)) = pattern.split_once('\\') {
        result.push_str(plain);
        pattern = rest;
        if quoted && !rest.starts_with('E') {
            result.push('\\');
            continue;
        }
        if let Some(hex) = rest.strip_prefix('x') {
            if hex.bytes().take_while(u8::is_ascii_hexdigit).count() == 4 {
                result.push_str(r"\x{");
                result.push_str(&hex[..4]);
                result.push('}');
                pattern = &hex[4..];
                continue;
            }
        }
        result.push('\\');
        if let Some(c) = rest.chars().next() {
            result.push(c);
            quoted = c == 'Q';
            pattern = &rest[c.len_utf8()..];
        }
    }
    result.push_str(pattern);
    result
}

/// 旧版规则在 CRLF 视图中匹配。仅记录新增 CR 的位置，不建逐字节映射表。
pub(super) struct CrLfView<'a> {
    pub text: Cow<'a, str>,
    inserted: Vec<usize>,
}

impl<'a> CrLfView<'a> {
    pub fn new(source: &'a str) -> Self {
        let mut inserted = Vec::new();
        let mut expanded = String::new();
        let mut from = 0;
        for (at, _) in source.match_indices('\n') {
            if at > 0 && source.as_bytes()[at - 1] == b'\r' {
                continue;
            }
            expanded.push_str(&source[from..at]);
            inserted.push(expanded.len());
            expanded.push('\r');
            from = at;
        }
        let text = if inserted.is_empty() {
            Cow::Borrowed(source)
        } else {
            expanded.push_str(&source[from..]);
            Cow::Owned(expanded)
        };
        Self { text, inserted }
    }

    /// CR 与 LF 之间的位置视为换行前。例如只匹配 `\n` 时也覆盖原文整个换行。
    pub fn original(&self, mut at: usize) -> usize {
        if at > 0
            && self.text.as_bytes().get(at) == Some(&b'\n')
            && self.text.as_bytes()[at - 1] == b'\r'
        {
            at -= 1;
        }
        at - self.inserted.partition_point(|&pos| pos < at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_legacy_hex() {
        let p = r"[\x4e00-\x9fa5]\x21\x{1000}\\x4e00\Q\x4e00\E\x12345";
        assert_eq!(
            adapt_hex(p),
            r"[\x{4e00}-\x{9fa5}]\x21\x{1000}\\x4e00\Q\x4e00\E\x12345"
        );
    }

    #[test]
    fn crlf_positions() {
        let view = CrLfView::new("甲\n\r\n乙\n");
        assert_eq!(view.text, "甲\r\n\r\n乙\r\n");
        for (pos, original) in [(3, 3), (4, 3), (5, 4), (6, 4), (7, 6), (10, 9), (12, 10)] {
            assert_eq!(view.original(pos), original);
        }
    }
}
