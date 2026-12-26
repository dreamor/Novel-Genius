//! 内置「常用正则表达式」预设（txtFormat 帮助文档编号 2–32）。
//!
//! `data/help_presets.json` 直接使用 LF 语义，不经过旧工具的 CRLF 适配。
//! #23–27 必须先用 [`BuiltInPreset::instantiate`] 填入字面参数。

use std::sync::OnceLock;

use serde::Deserialize;

use crate::rules::Rule;

/// 预设分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    /// 广告/垃圾清理。
    Ad,
    /// 章节识别/处理。
    Chapter,
    /// 标点/格式检查。
    Punct,
    /// 通用查找/校验。
    Find,
    /// 结构化规范化。
    Normalize,
    /// 半自定义模板。
    Template,
}

/// 预设类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// 可直接使用的固定正则。
    Fixed,
    /// 含字面参数占位符 `{}`，需用户实例化。
    Template,
}

/// 一条内置预设。
#[derive(Debug, Clone, Deserialize)]
pub struct BuiltInPreset {
    pub id: u32,
    pub name: String,
    pub category: Category,
    pub kind: Kind,
    pub pattern: String,
    pub replacement: Option<String>,
    /// "highlight" / "delete" / "replace"
    pub mode: String,
    pub source: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PresetError {
    #[error("模板 #{0} 未实例化，请使用 instantiate 提供字面参数")]
    NeedsArguments(u32),
    #[error("预设 #{0} 不是含占位符的模板")]
    NotTemplate(u32),
    #[error("需要 {expected} 个字面参数，实际收到 {actual} 个")]
    ArgumentCount { expected: usize, actual: usize },
    #[error("第 {0} 个参数必须非空，且不含换行或 NUL")]
    InvalidLiteral(usize),
}

impl BuiltInPreset {
    pub fn is_template(&self) -> bool {
        self.kind == Kind::Template
    }

    /// 兼容旧调用方。未实例化的模板只返回带提示、永不命中的高亮规则，
    /// 不把占位符作为正则执行。需区分错误时使用 [`Self::try_to_rule`]。
    pub fn to_rule(&self) -> Rule {
        self.try_to_rule()
            .unwrap_or_else(|e| Rule::highlight(format!("{}（{e}）", self.name), "(?!)"))
    }

    /// 转换固定预设；模板明确报错。
    pub fn try_to_rule(&self) -> Result<Rule, PresetError> {
        if self.is_template() {
            return Err(PresetError::NeedsArguments(self.id));
        }
        Ok(match self.mode.as_str() {
            "delete" => Rule::delete(&self.name, &self.pattern),
            "replace" => Rule::replace(
                &self.name,
                &self.pattern,
                self.replacement.as_deref().unwrap_or_default(),
            ),
            _ => Rule::highlight(&self.name, &self.pattern),
        })
    }

    /// 按顺序填入单行字面串，生成高亮规则。#26 需要两个参数，其他模板需要一个。
    /// 只拆分原模板，参数里的 `{}`、反斜杠和正则元字符都按原文匹配。
    pub fn instantiate(&self, literals: &[&str]) -> Result<Rule, PresetError> {
        let expected = self.pattern.matches("{}").count();
        if !self.is_template() || expected == 0 {
            return Err(PresetError::NotTemplate(self.id));
        }
        if literals.len() != expected {
            return Err(PresetError::ArgumentCount {
                expected,
                actual: literals.len(),
            });
        }
        let mut parts = self.pattern.split("{}");
        let mut pattern = parts.next().unwrap().to_owned();
        for (i, (literal, tail)) in literals.iter().zip(parts).enumerate() {
            if literal.is_empty() || literal.contains(['\r', '\n', '\0']) {
                return Err(PresetError::InvalidLiteral(i + 1));
            }
            pattern.push_str(&regex::escape(literal));
            pattern.push_str(tail);
        }
        Ok(Rule::highlight(&self.name, pattern))
    }
}

#[derive(Deserialize)]
struct PresetFile {
    presets: Vec<BuiltInPreset>,
}

static PRESETS: OnceLock<Vec<BuiltInPreset>> = OnceLock::new();

/// 全部内置预设（帮助文档编号 2–32，共 31 条）。
pub fn builtin_presets() -> &'static [BuiltInPreset] {
    PRESETS.get_or_init(|| {
        let raw = include_str!("data/help_presets.json");
        let file: PresetFile = serde_json::from_str(raw).expect("内置预设 JSON 解析失败");
        file.presets
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Mode;

    fn preset(id: u32) -> &'static BuiltInPreset {
        builtin_presets().iter().find(|p| p.id == id).unwrap()
    }

    #[test]
    fn inventory_and_native_lf() {
        let ps = builtin_presets();
        assert!(ps.iter().map(|p| p.id).eq(2..=32));
        for p in ps {
            assert_eq!(p.is_template(), (23..=27).contains(&p.id));
            assert!(!p.pattern.contains(r"\r") && !p.pattern.contains('\r'));
            if let Some(s) = &p.replacement {
                assert!(!s.contains(r"\r") && !s.contains('\r'));
            }
        }
    }

    // 高亮规则的 apply 原样返回，必须另验所有命中片段，包含反例和边界。
    fn hits(id: u32, args: &[&str], src: &str, expected: &[&str]) {
        let p = preset(id);
        let rule = if args.is_empty() {
            p.try_to_rule().unwrap()
        } else {
            p.instantiate(args).unwrap()
        };
        assert_eq!(rule.mode, Mode::Highlight, "#{id}");
        let cr = rule.compile().unwrap();
        let ranges = cr.find_ranges(src).unwrap();
        let found: Vec<_> = ranges.iter().map(|r| &src[r.start..r.end]).collect();
        assert_eq!(found, expected, "#{id}");
        assert_eq!(cr.apply(src).unwrap(), src, "#{id}");
    }

    #[test]
    fn highlights_02_to_10() {
        hits(
            2,
            &[],
            "书站 更新时间:今天 本章字数:32\n更新时间:今天\n本章字数:1",
            &["书站 更新时间:今天 本章字数:32"],
        );
        hits(
            3,
            &[],
            "题 字数:１２３，字数：42. 字数:...",
            &[" 字数:１２３", "字数：42"],
        );
        hits(4, &[], "甲*!?Ａ，。9a_|", &["*", "!", "?", "_", "|"]);
        hits(
            5,
            &[],
            "还没说完\n下一行，\n说完了。  \n第一章 开始\n\n末尾",
            &["还没说完\n", "下一行，\n"],
        );
        hits(6, &[], "甲１２3.45，.乙6", &["１２3.45", "6"]);
        hits(7, &[], "甲Abā３４Ω乙９", &["Abā３４Ω", "９"]);
        hits(8, &[], "甲Abā３４Ω乙９", &["Abā", "Ω"]);
        hits(
            9,
            &[],
            "见 https://example.org/a _://no http:// ",
            &["https://example.org/a"],
        );
        hits(
            10,
            &[],
            "GPS\npsp\nhttps://a\n附Ｐｓ：补充\nPS:通知",
            &["附Ｐｓ：补充", "PS:通知"],
        );
    }

    #[test]
    fn highlights_11_to_17() {
        hits(
            11,
            &[],
            "(甲)正文《乙》【丙】[错)（跨\n行）",
            &["(甲)", "《乙》"],
        );
        hits(
            12,
            &[],
            "甲（第一\n第二）乙(三)",
            &["（第一\n第二）", "(三)"],
        );
        hits(13, &[], "【甲】文【乙】【跨\n行】", &["【甲】", "【乙】"]);
        hits(
            14,
            &[],
            "第一章 归乡\n读第2章\n　第三节\n第４卷 终",
            &["第一章 归乡", "第三节", "第４卷 终"],
        );
        hits(15, &[], "<b>甲</b> <> <未\n闭合>", &["<b>", "</b>"]);
        hits(
            16,
            &[],
            "2000-02-29 0:0:0 2024-2-29 23:59:59 2023-12-31 9:08:07\n\
             1900-02-29 1:2:3 2023-02-29 0:0:0 2024-04-31 0:0:0 2024-1-1 12:00:60",
            &[
                "2000-02-29 0:0:0",
                "2024-2-29 23:59:59",
                "2023-12-31 9:08:07",
            ],
        );
        hits(
            17,
            &[],
            "&#20320; ＆＃65； #x41; #123",
            &["&#20320;", "＆＃65；"],
        );
    }

    #[test]
    fn highlights_18_to_22() {
        hits(18, &[], "甲 \x0eAB12!%4 乙abcd\nefgh", &["\x0eAB12!%4"]);
        hits(
            19,
            &[],
            "  中文　 \t之间 A 甲 乙 \n第一章 归乡\n正文 第一章",
            &["　 \t", " "],
        );
        hits(
            20,
            &[],
            "正文 第一章 起\n广告\n　第一章 起\n第二章\n第二章 不是同名",
            &["正文 第一章 起\n广告\n　第一章 起"],
        );
        hits(
            21,
            &[],
            "“正常”\n“分\n开”与（另\n行）",
            &["“分\n开”", "（另\n行）"],
        );
        hits(22, &[], "甲，乙。，丙...丁……戊…·", &["。，", "...", "…·"]);
    }

    #[test]
    fn templates_23_to_27_require_arguments() {
        for id in 23..=27 {
            let p = preset(id);
            assert_eq!(
                p.try_to_rule().unwrap_err(),
                PresetError::NeedsArguments(id)
            );
            let fallback = p.to_rule().compile().unwrap();
            assert_eq!(fallback.mode, Mode::Highlight);
            assert!(fallback.name.contains("未实例化"));
            let src = "指定字符串 指定字符(串) 指定字符串 串1和串2 {}\n\n";
            assert!(!fallback.is_match(src).unwrap());
            assert!(p.instantiate(&[]).is_err());
        }
        assert!(preset(23).instantiate(&["一", "二"]).is_err());
        assert!(preset(26).instantiate(&["一"]).is_err());
        for bad in ["", "跨\n行", "\r", "\0"] {
            assert_eq!(
                preset(26).instantiate(&["一", bad]).unwrap_err(),
                PresetError::InvalidLiteral(2)
            );
        }
        assert!(preset(28).instantiate(&["一"]).is_err());
    }

    #[test]
    fn templates_23_to_27_match_literals() {
        hits(23, &["a.*"], "abc\n甲a.*乙\n丙", &["甲a.*乙"]);
        hits(24, &[r"\E$1|"], "前\\E$1|尾\n下一行", &[r"\E$1|尾"]);
        hits(25, &["(注)"], "甲(注)\n(注)正文\n注", &["(注)正文"]);
        hits(
            26,
            &["{}串2", "[乙]"],
            "甲{}串2和[乙]\n[乙]{}串2",
            &["甲{}串2和[乙]"],
        );
        let limit = format!("甲{}乙", "中".repeat(30));
        let src = format!("{limit}\n甲{}乙\n甲\n乙", "中".repeat(31));
        hits(26, &["甲", "乙"], &src, &[&limit]);
        hits(
            27,
            &["*广告"],
            "前*广告\n第二行\n　\t\n正文\n*广告",
            &["*广告\n第二行\n　\t\n"],
        );
    }

    fn transform(id: u32, src: &str, expected: &str) {
        let cr = preset(id).to_rule().compile().unwrap();
        assert_eq!(cr.apply(src).unwrap(), expected, "#{id}");
    }

    #[test]
    fn spaces_and_blank_lines_28_to_30() {
        transform(
            28,
            "甲    乙　　丙   丁　戊“　　    ”",
            "甲\n乙\n丙   丁　戊“\n\n”",
        );
        transform(29, "第一章\n\n  \n正文\n", "第一章\n正文\n");
        let src = " \t\n甲  \n　 \t\n\n 乙　\n　";
        transform(29, src, "甲  \n 乙　\n");
        transform(30, src, "\n甲  \n\n\n 乙　\n");
    }

    #[test]
    fn chapter_blank_line_padding_31() {
        transform(31, "第一章 归乡\n正文", "\n第一章 归乡\n\n正文");
        transform(31, "正文\n第一章 归乡\n后文", "正文\n\n第一章 归乡\n\n后文");
        transform(
            31,
            "前文\n　正文\t第２节\n后文",
            "前文\n\n　正文\t第２节\n\n后文",
        );
        transform(31, "前文\n　\n第3章", "前文\n　\n\n第3章\n");
    }

    #[test]
    fn period_split_32() {
        transform(32, "甲说。乙说。", "甲说。\n乙说。\n");
        transform(32, "甲。”乙。’丙。’”丁！", "甲。”\n乙。’\n丙。’”\n丁！");
    }
}
