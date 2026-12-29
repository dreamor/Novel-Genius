//! EPUB 导出样式：参数化排版（字号/行高/缩进/段距/字体）加主题预设。
//!
//! [`Theme::Simple`] 的默认参数生成与旧版 `epub.rs` 内置 `STYLE` 逐字节一致的
//! CSS，保证 `write_epub2` 的既有输出不变；其余主题只改变字体栈与标题装饰，
//! 数值参数始终来自 [`StyleOptions`] 字段，便于 UI 直接绑定。

/// 主题预设：决定默认字体栈与标题装饰，不覆盖显式数值参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Theme {
    /// 与旧版内置样式一致：无字体栈、无额外装饰。
    #[default]
    Simple,
    /// 网文阅读：黑体/无衬线字体栈，标题加粗加字距。
    Webnovel,
    /// 经典纸书：宋体/衬线字体栈，章题带细分隔线。
    Classic,
    /// 完全由参数决定：无预设字体栈与装饰，配合 `font_family` 自定义。
    Custom,
}

/// 排版参数。默认值即旧版 EPUB2 的视觉效果（也是 [`Theme::Simple`]）。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct StyleOptions {
    /// 正文字号百分比（100 表示不声明 `font-size`，沿用阅读器默认）。
    pub font_size_percent: u32,
    /// 行高百分比（160 → `line-height: 1.6`，段落 `min-height` 同步）。
    pub line_height_percent: u32,
    /// 页面顶部留白像素（0 表示上下边距为 0，左右固定 4%）。
    pub margin_top_px: u32,
    /// 首行缩进 em（0 表示不缩进，保留旧版行为）。
    pub indent_em: f32,
    /// 段间距 em（段落上下 margin）。
    pub paragraph_spacing_em: f32,
    /// 显式字体栈；为 `None` 时按主题取预设字体栈（Simple/Custom 无）。
    pub font_family: Option<String>,
    /// 主题预设。
    pub theme: Theme,
}

impl Default for StyleOptions {
    fn default() -> Self {
        Self {
            font_size_percent: 100,
            line_height_percent: 160,
            margin_top_px: 0,
            indent_em: 0.0,
            paragraph_spacing_em: 0.3,
            font_family: None,
            theme: Theme::Simple,
        }
    }
}

impl StyleOptions {
    /// 旧版默认样式（逐字节兼容旧 `style.css`）。
    pub fn simple() -> Self {
        Self::default()
    }

    /// 网文预设：无衬线、行高 1.8、段距 0.8em、无首行缩进。
    pub fn webnovel() -> Self {
        Self {
            theme: Theme::Webnovel,
            line_height_percent: 180,
            paragraph_spacing_em: 0.8,
            ..Self::default()
        }
    }

    /// 经典预设：衬线、行高 1.7、首行缩进 2em、段距 0.2em。
    pub fn classic() -> Self {
        Self {
            theme: Theme::Classic,
            line_height_percent: 170,
            indent_em: 2.0,
            paragraph_spacing_em: 0.2,
            ..Self::default()
        }
    }

    fn theme_font_stack(&self) -> Option<&'static str> {
        match self.theme {
            Theme::Webnovel => {
                Some(r#""PingFang SC", "Microsoft YaHei", "Noto Sans CJK SC", sans-serif"#)
            }
            Theme::Classic => Some(r#""Songti SC", "SimSun", "Noto Serif CJK SC", serif"#),
            Theme::Simple | Theme::Custom => None,
        }
    }

    /// 生成完整 `style.css` 内容。段落保留 `white-space: pre-wrap`，
    /// 与导出器“每物理行一个 `p`、原样保留空白”的约定配套。
    pub fn css(&self) -> String {
        use std::fmt::Write;
        let line = self.line_height_percent as f32 / 100.0;
        let indent = if self.indent_em == 0.0 {
            "0".to_owned()
        } else {
            format!("{}em", self.indent_em)
        };
        let mut s = String::new();
        s.push_str("body { ");
        if self.margin_top_px > 0 {
            let _ = write!(s, "margin: {}px 4% 0; ", self.margin_top_px);
        } else {
            s.push_str("margin: 0 4%; ");
        }
        let _ = write!(s, "line-height: {line};");
        if self.font_size_percent != 100 {
            let _ = write!(s, " font-size: {}%;", self.font_size_percent);
        }
        if let Some(family) = self
            .font_family
            .as_deref()
            .or_else(|| self.theme_font_stack())
        {
            let _ = write!(s, " font-family: {family};");
        }
        s.push_str(" }\n");
        s.push_str("h1, h2 { text-align: center; line-height: 1.4; }\n");
        s.push_str("h1 { margin: 3em 0 1em; font-size: 2em; }\n");
        s.push_str("h2 { margin: 1.5em 0; font-size: 1.3em; }\n");
        match self.theme {
            Theme::Webnovel => s.push_str("h1, h2 { font-weight: 700; letter-spacing: 0.05em; }\n"),
            Theme::Classic => {
                s.push_str("h2 { border-bottom: 1px solid #b7a98c; padding-bottom: 0.3em; }\n");
            }
            Theme::Simple | Theme::Custom => {}
        }
        let _ = writeln!(
            s,
            "p {{ margin: {}em 0; min-height: {line}em; text-indent: {indent}; white-space: pre-wrap; }}",
            self.paragraph_spacing_em
        );
        s.push_str(".author { text-align: center; }\n");
        s.push_str("ol { padding-left: 2.5em; }\n");
        s.push_str("li { margin: 0.5em 0; }\n");
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 旧版 epub.rs 内置 STYLE 的逐字节副本，作为兼容性基准。
    const LEGACY_STYLE: &str = r#"body { margin: 0 4%; line-height: 1.6; }
h1, h2 { text-align: center; line-height: 1.4; }
h1 { margin: 3em 0 1em; font-size: 2em; }
h2 { margin: 1.5em 0; font-size: 1.3em; }
p { margin: 0.3em 0; min-height: 1.6em; text-indent: 0; white-space: pre-wrap; }
.author { text-align: center; }
ol { padding-left: 2.5em; }
li { margin: 0.5em 0; }
"#;

    #[test]
    fn default_simple_matches_legacy_css_byte_for_byte() {
        assert_eq!(StyleOptions::default().css(), LEGACY_STYLE);
        assert_eq!(StyleOptions::simple().css(), LEGACY_STYLE);
        assert_eq!(
            StyleOptions {
                theme: Theme::Custom,
                ..StyleOptions::default()
            }
            .css(),
            LEGACY_STYLE
        );
    }

    #[test]
    fn parameters_are_reflected_in_css() {
        let css = StyleOptions {
            font_size_percent: 120,
            line_height_percent: 180,
            margin_top_px: 12,
            indent_em: 2.0,
            paragraph_spacing_em: 0.8,
            font_family: Some("\"Kaiti SC\", serif".into()),
            theme: Theme::Custom,
        }
        .css();
        for needle in [
            "font-size: 120%;",
            "line-height: 1.8;",
            "margin: 12px 4% 0;",
            "text-indent: 2em;",
            "margin: 0.8em 0;",
            "min-height: 1.8em;",
            "font-family: \"Kaiti SC\", serif;",
            "white-space: pre-wrap;",
        ] {
            assert!(css.contains(needle), "缺少 {needle}\n{css}");
        }
    }

    #[test]
    fn theme_presets_are_distinct_and_parameterized() {
        let simple = StyleOptions::simple().css();
        let webnovel = StyleOptions::webnovel().css();
        let classic = StyleOptions::classic().css();
        assert_ne!(simple, webnovel);
        assert_ne!(simple, classic);
        assert_ne!(webnovel, classic);
        assert!(webnovel.contains("sans-serif;"));
        assert!(webnovel.contains("font-weight: 700;"));
        assert!(webnovel.contains("line-height: 1.8;"));
        assert!(classic.contains("serif;"));
        assert!(classic.contains("border-bottom:"));
        assert!(classic.contains("text-indent: 2em;"));
        // 预设之上的显式参数仍然生效。
        let tuned = StyleOptions {
            font_size_percent: 90,
            ..StyleOptions::classic()
        }
        .css();
        assert!(tuned.contains("font-size: 90%;"));
        assert!(tuned.contains("text-indent: 2em;"));
    }
}
