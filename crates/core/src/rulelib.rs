//! 规则库：内置预设 + 自定义正则（txtFormat custreg）+ 字面词典（remove），组合成校对流水线。
//! 可 JSON 存取，供桌面/CLI/批处理共享。

use crate::{
    legacy_import,
    preset::builtin_presets,
    rules::{CompiledRule, Dialect, LiteralRemover, Mode, Pipeline, Rule},
    Error, Result,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleEntry {
    pub name: String,
    pub pattern: String,
    /// None=仅查找/高亮；Some("")=删除；Some(s)=替换。
    pub replacement: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// true=按 txtFormat 方言（CRLF 视图 + 转义）执行。
    #[serde(default)]
    pub legacy: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleLibrary {
    #[serde(default)]
    pub rules: Vec<RuleEntry>,
    #[serde(default)]
    pub literals: Vec<String>,
}

impl RuleEntry {
    fn to_rule(&self) -> Rule {
        let mut r = match &self.replacement {
            None => Rule::highlight(self.name.clone(), self.pattern.clone()),
            Some(s) if s.is_empty() => Rule::delete(self.name.clone(), self.pattern.clone()),
            Some(s) => Rule::replace(self.name.clone(), self.pattern.clone(), s.clone()),
        };
        if self.legacy {
            r.dialect = Dialect::TxtFormat;
        }
        r
    }
    pub fn mode(&self) -> Mode {
        match &self.replacement {
            None => Mode::Highlight,
            Some(s) if s.is_empty() => Mode::Delete,
            Some(_) => Mode::Replace,
        }
    }
}

impl RuleLibrary {
    /// 内置固定预设（模板类需参数，不在此列）。
    pub fn with_builtin() -> Self {
        let rules = builtin_presets()
            .iter()
            .filter(|p| !p.is_template())
            .map(|p| RuleEntry {
                name: p.name.clone(),
                pattern: p.pattern.clone(),
                replacement: p.replacement.clone(),
                enabled: false, // 默认不启用，避免误改
                legacy: false,
            })
            .collect();
        Self {
            rules,
            literals: Vec::new(),
        }
    }

    /// 追加 txtFormat custreg.txt 规则（GB18030 文本已由调用方解码）。
    pub fn add_custreg(&mut self, content: &str) -> Result<usize> {
        let rules = legacy_import::parse_custreg(content)?;
        let n = rules.len();
        for r in rules {
            self.rules.push(RuleEntry {
                name: r.name,
                pattern: r.pattern,
                replacement: r.replacement,
                enabled: true,
                legacy: true,
            });
        }
        Ok(n)
    }

    /// 追加 remove.txt 字面词典（保留空白，仅去行终止符）。
    pub fn add_remove(&mut self, content: &str) -> usize {
        let lits = legacy_import::parse_remove(content);
        let n = lits.len();
        self.literals.extend(lits);
        n
    }

    /// 编译启用的规则 + 字面词典成流水线；返回 (流水线, 编译失败说明)。
    pub fn to_pipeline(&self) -> (Pipeline, Vec<String>) {
        let mut pipe = Pipeline::new();
        if !self.literals.is_empty() {
            pipe = pipe.with_literal(LiteralRemover::new(&self.literals));
        }
        let mut errs = Vec::new();
        for e in self.rules.iter().filter(|e| e.enabled) {
            match e.to_rule().compile() {
                Ok(c) => pipe = pipe.push(c),
                Err(err) => errs.push(format!("{}: {err}", e.name)),
            }
        }
        (pipe, errs)
    }

    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| Error::Book(e.to_string()))
    }
    pub fn from_json(s: &str) -> Result<Self> {
        serde_json::from_str(s).map_err(|e| Error::Book(format!("规则库 JSON 解析失败: {e}")))
    }

    /// 沙盒：单条规则对样本试跑，返回结果文本。
    pub fn sandbox(entry: &RuleEntry, sample: &str) -> Result<String> {
        let compiled: CompiledRule = entry.to_rule().compile()?;
        compiled.apply(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custreg_and_remove_build_pipeline() {
        let mut lib = RuleLibrary::default();
        let n = lib.add_custreg("替换\n(a)(b)\n$2$1\n").unwrap();
        assert_eq!(n, 1);
        lib.add_remove("广告X\n");
        let (pipe, errs) = lib.to_pipeline();
        assert!(errs.is_empty());
        let res = pipe.run("ab 广告X").unwrap();
        assert_eq!(res.text, "ba ");
    }

    #[test]
    fn json_round_trip_and_builtin() {
        let lib = RuleLibrary::with_builtin();
        assert!(!lib.rules.is_empty());
        let json = lib.to_json().unwrap();
        let back = RuleLibrary::from_json(&json).unwrap();
        assert_eq!(back.rules.len(), lib.rules.len());
    }

    #[test]
    fn sandbox_and_bad_rule_reported() {
        let e = RuleEntry {
            name: "t".into(),
            pattern: "(a)".into(),
            replacement: Some("[$1]".into()),
            enabled: true,
            legacy: false,
        };
        assert_eq!(RuleLibrary::sandbox(&e, "a").unwrap(), "[a]");
        let mut lib = RuleLibrary::default();
        lib.rules.push(RuleEntry {
            name: "bad".into(),
            pattern: "[".into(),
            replacement: Some("x".into()),
            enabled: true,
            legacy: false,
        });
        let (_, errs) = lib.to_pipeline();
        assert_eq!(errs.len(), 1);
    }
}
