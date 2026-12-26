//! 替换模板。捕获引用和反斜杠转义在同一次扫描中解析，避免 `\\1` 被二次解释。

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateSeg {
    Literal(String),
    Group(usize),
    Named(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template(pub Vec<TemplateSeg>);

impl Template {
    /// `$0`、`$n`、`${n}`、`\n`（数字组号）、`${name}`，以及字面 `$$` 和 `\\`。
    pub fn parse(s: &str) -> Template {
        Self::parse_inner(s, false)
    }

    /// 导入规则另识别文本中的 `\r\n`、`\n`、`\r`、`\t`。
    pub(crate) fn parse_inner(mut s: &str, legacy: bool) -> Self {
        let mut segs = Vec::new();
        let mut lit = String::new();
        while let Some(ch) = s.chars().next() {
            s = &s[ch.len_utf8()..];
            let seg = match ch {
                '$' if s.starts_with('$') => {
                    lit.push('$');
                    s = &s[1..];
                    continue;
                }
                '$' if s.starts_with('{') => {
                    let Some((key, tail)) = s[1..].split_once('}') else {
                        lit.push('$');
                        continue;
                    };
                    s = tail;
                    if key.bytes().all(|b| b.is_ascii_digit()) && !key.is_empty() {
                        TemplateSeg::Group(key.parse().unwrap_or(usize::MAX))
                    } else {
                        TemplateSeg::Named(key.to_owned())
                    }
                }
                '$' | '\\' if s.as_bytes().first().is_some_and(u8::is_ascii_digit) => {
                    let len = s.bytes().take_while(u8::is_ascii_digit).count();
                    let (id, tail) = s.split_at(len);
                    s = tail;
                    TemplateSeg::Group(id.parse().unwrap_or(usize::MAX))
                }
                '\\' => {
                    lit.push(escape(&mut s, legacy));
                    continue;
                }
                _ => {
                    lit.push(ch);
                    continue;
                }
            };
            if !lit.is_empty() {
                segs.push(TemplateSeg::Literal(std::mem::take(&mut lit)));
            }
            segs.push(seg);
        }
        if !lit.is_empty() {
            segs.push(TemplateSeg::Literal(lit));
        }
        Self(segs)
    }

    /// 不存在的组是配置错误；存在但没有参与匹配的可选组才渲染为空。
    pub(crate) fn bind(&mut self, names: &[Option<String>]) -> Result<(), String> {
        for seg in &mut self.0 {
            match seg {
                TemplateSeg::Named(key) => {
                    let id = names
                        .iter()
                        .position(|name| name.as_ref() == Some(key))
                        .ok_or_else(|| format!("替换模板引用未知捕获组 `{key}`"))?;
                    *seg = TemplateSeg::Group(id);
                }
                TemplateSeg::Group(id) if *id >= names.len() => {
                    return Err(format!("替换模板引用不存在的组 ${id}"));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// 单独渲染数字捕获；未绑定的命名占位符保留原文。
    pub fn render(&self, groups: &[Option<&[u8]>]) -> String {
        self.render_with_newline(groups, crate::text::Newline::Lf)
    }

    /// 只转换模板新增的换行。来自原文的捕获即使含混合换行也应按原样保留。
    pub(crate) fn render_with_newline(
        &self,
        groups: &[Option<&[u8]>],
        newline: crate::text::Newline,
    ) -> String {
        let mut out = String::new();
        for seg in &self.0 {
            match seg {
                TemplateSeg::Literal(s)
                    if newline != crate::text::Newline::Lf && s.contains('\n') =>
                {
                    out.push_str(&crate::text::restore_newline(s, newline));
                }
                TemplateSeg::Literal(s) => out.push_str(s),
                TemplateSeg::Group(n) => {
                    if let Some(Some(b)) = groups.get(*n) {
                        out.push_str(&String::from_utf8_lossy(b));
                    }
                }
                TemplateSeg::Named(key) => out.push_str(&format!("${{{key}}}")),
            }
        }
        out
    }
}

pub fn render(template: &str, groups: &[Option<&[u8]>]) -> String {
    Template::parse(template).render(groups)
}

fn escape(s: &mut &str, legacy: bool) -> char {
    let (n, c) = match s.as_bytes().first() {
        Some(b'\\') => (1, '\\'),
        Some(b'r') if legacy && s.starts_with(r"r\n") => (3, '\n'),
        Some(b'n' | b'r') if legacy => (1, '\n'),
        Some(b't') if legacy => (1, '\t'),
        _ => (0, '\\'),
    };
    *s = &s[n..];
    c
}

/// 仅反转义纯文本；带组引用的旧模板直接交给兼容编译器，不应先调用此函数。
pub fn unescape_replacement(mut s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    while let Some((prefix, tail)) = s.split_once('\\') {
        out.push_str(prefix);
        s = tail;
        out.push(escape(&mut s, true));
    }
    out.push_str(s);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_groups_and_literal_escapes() {
        let g = &[
            Some("甲乙".as_bytes()),
            Some("甲".as_bytes()),
            Some("乙".as_bytes()),
            None,
        ];
        assert_eq!(render(r"$2\1${1}0-$0-$$100-$3", g), "乙甲甲0-甲乙-$100-");
        assert_eq!(render(r"\\1", g), r"\1");
        assert_eq!(render("", g), "");
        assert_eq!(unescape_replacement(r"\t甲\r\n\n\\n"), "\t甲\n\n\\n");
    }

    #[test]
    fn legacy_escapes_only_once() {
        let t = Template::parse_inner(r"\\1\t\1\r\n", true);
        assert_eq!(t.render(&[None, Some(b"x")]), "\\1\tx\n");
    }
}
