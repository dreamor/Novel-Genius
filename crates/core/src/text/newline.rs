//! 换行归一化。
//!
//! 内部规范换行为 **LF**。导入的 txtFormat 规则使用独立 CRLF 视图，
//! 编辑区间映射回原文；导出时按 [`restore_newline`] 还原指定的换行风格。

/// 源换行风格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Newline {
    Lf,
    CrLf,
    Cr,
}

impl Newline {
    pub fn as_str(self) -> &'static str {
        match self {
            Newline::Lf => "\n",
            Newline::CrLf => "\r\n",
            Newline::Cr => "\r",
        }
    }
}

/// 探测文本主换行风格（按出现次数取多数；无换行默认 LF）。
pub fn detect_newline(text: &str) -> Newline {
    let crlf = text.matches("\r\n").count();
    let cr_total = text.matches('\r').count();
    let lf_total = text.matches('\n').count();
    let lone_cr = cr_total.saturating_sub(crlf);
    let lone_lf = lf_total.saturating_sub(crlf);
    if crlf >= lone_lf && crlf >= lone_cr && crlf > 0 {
        Newline::CrLf
    } else if lone_cr > lone_lf && lone_cr > 0 {
        Newline::Cr
    } else {
        Newline::Lf
    }
}

/// 归一化为 LF：`\r\n` 与孤立 `\r` 均转为 `\n`。
pub fn normalize_to_lf(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// 把 LF 规范文本还原为目标换行风格。
pub fn restore_newline(text: &str, nl: Newline) -> String {
    match nl {
        Newline::Lf => text.to_owned(),
        Newline::CrLf => text.replace('\n', "\r\n"),
        Newline::Cr => text.replace('\n', "\r"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_crlf() {
        assert_eq!(detect_newline("a\r\nb\r\nc"), Newline::CrLf);
        assert_eq!(detect_newline("a\nb\nc"), Newline::Lf);
        assert_eq!(detect_newline("a\rb\rc"), Newline::Cr);
        assert_eq!(detect_newline("no newline"), Newline::Lf);
    }

    #[test]
    fn roundtrip_crlf() {
        let src = "第一章\r\n正文\r\n";
        let nl = detect_newline(src);
        let lf = normalize_to_lf(src);
        assert_eq!(lf, "第一章\n正文\n");
        assert_eq!(restore_newline(&lf, nl), src);
    }

    #[test]
    fn mixed_normalizes() {
        assert_eq!(normalize_to_lf("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }
}
