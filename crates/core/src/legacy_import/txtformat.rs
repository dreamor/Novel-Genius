//! txtFormat 兼容导入。帮助文档 §七：每条规则有三个物理行，空替换行表示删除。
//! 不从名称猜测执行权限；是否接受删除由预览层决定。

use crate::rules::Rule;
use crate::text::normalize_to_lf;
use crate::{Error, Result};

/// 只归一化配置文件自身的行尾。模式、替换里的反斜杠及空白均原样交给兼容层。
pub fn parse_custreg(content: &str) -> Result<Vec<Rule>> {
    let content = normalize_to_lf(content);
    // lines() 不会把模式行的行终止符当作额外的空替换行。
    let mut lines = content.trim_start_matches('\u{feff}').lines().enumerate();
    let mut rules = Vec::new();
    while let Some((line, label)) = lines.next() {
        if label.trim().is_empty() {
            continue;
        }
        let name = label.trim().trim_end_matches([':', '：']).trim();
        let invalid = |reason: &str| Error::Import {
            format: "txtFormat/custreg".into(),
            message: format!("第 {} 行规则 `{label}`：{reason}", line + 1),
        };
        if name.is_empty() {
            return Err(invalid("缺少名称"));
        }
        let (_, pattern) = lines.next().ok_or_else(|| invalid("缺少模式行"))?;
        if pattern.is_empty() {
            return Err(invalid("不允许空模式"));
        }
        let (_, replacement) = lines
            .next()
            .ok_or_else(|| invalid("缺少替换行，删除规则也必须保留空行"))?;
        rules.push(Rule::txtformat(name, pattern, replacement));
    }
    Ok(rules)
}

/// 只移除文件 BOM 和行终止符。单个全角空格也是可能的字面量，不能 trim。
pub fn parse_remove(content: &str) -> Vec<String> {
    normalize_to_lf(content.strip_prefix('\u{feff}').unwrap_or(content))
        .lines()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// 审阅词典（错字/敏感词候选）：每行一个词，去首尾空白、跳过空行与 # 注释。
/// 仅用于高亮审阅，不参与自动替换。
pub fn parse_review_list(content: &str) -> Vec<String> {
    normalize_to_lf(content.strip_prefix('\u{feff}').unwrap_or(content))
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// custerr.txt（自定义错字更正表）：实物样例未取得，按「错→正」词对解释，
/// 与 [`crate::review::parse_pairs`] 同语义（制表符/等号/空格/两行一组）。
/// **推断格式**，待 Windows 差分确认；调用方须预览确认后才可替换。
pub fn parse_custerr(content: &str) -> Vec<(String, String)> {
    crate::review::parse_pairs(content)
}

/// replace.txt（替换对）：同 [`parse_custerr`]，推断格式，预览确认后替换。
pub fn parse_replace(content: &str) -> Vec<(String, String)> {
    crate::review::parse_pairs(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{LiteralRemover, Mode};

    #[test]
    fn three_lines_preserve_intent() {
        let rules = parse_custreg(
            "\u{feff}替换:\r\n(a)(b)\r\n$2$1\r\n\r\n查找建议\r\n提示\r\n\r\n提取\n甲\n ",
        )
        .unwrap();
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].name, "替换");
        assert_eq!(rules[0].compile().unwrap().apply("ab").unwrap(), "ba");
        assert_eq!(rules[1].mode, Mode::Delete);
        assert_eq!(rules[1].replacement.as_deref(), Some(""));
        assert_eq!(rules[2].mode, Mode::Replace);
        assert_eq!(rules[2].replacement.as_deref(), Some(" "));
    }

    #[test]
    fn truncated_is_not_delete() {
        for src in [
            "甲",
            "甲\n(a)",
            "甲\n(a)\n",
            "甲\r\n(a)\r\n",
            "甲\n\n$1",
            ":\n.\n\n",
            "甲\na\nb\n乙\nc",
        ] {
            assert!(parse_custreg(src).is_err(), "{src:?}");
        }
        assert_eq!(parse_custreg("甲\n(a)\n\n").unwrap()[0].mode, Mode::Delete);
    }

    #[test]
    fn remove_preserves_literal_whitespace() {
        let terms = parse_remove("\u{feff}　。\r\n　，\r\n　：\r\n ！\r\n\r\n[示例] \n\t\n");
        assert_eq!(terms, ["　。", "　，", "　：", " ！", "[示例] ", "\t"]);
        let r = LiteralRemover::new(&terms);
        assert_eq!(
            r.remove_all("他说：你好，世界。　， ！[示例] "),
            "他说：你好，世界。"
        );
    }
}
