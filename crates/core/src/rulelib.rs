//! 用户导入的规则和字面清单先审阅再启用。文件模式与执行权限互相独立。
use crate::{
    legacy_import,
    preset::builtin_presets,
    rules::{Dialect, LiteralRemover, Mode, Pipeline, Rule},
    Error, Result,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleEntry {
    pub name: String,
    pub pattern: String,
    /// None=仅审阅；Some("")=删除；Some(s)=替换。
    pub replacement: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub legacy: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleLibrary {
    #[serde(default)]
    pub rules: Vec<RuleEntry>,
    #[serde(default)]
    pub literals: Vec<String>,
    #[serde(default)]
    pub literals_enabled: bool,
}

impl From<Rule> for RuleEntry {
    fn from(rule: Rule) -> Self {
        let replacement = match rule.mode {
            Mode::Highlight => None,
            Mode::Delete => Some(String::new()),
            Mode::Replace => rule.replacement,
        };
        Self {
            name: rule.name,
            pattern: rule.pattern,
            replacement,
            enabled: false,
            legacy: rule.dialect == Dialect::TxtFormat,
        }
    }
}

impl RuleEntry {
    pub fn to_rule(&self) -> Rule {
        let mut r = match &self.replacement {
            None => Rule::highlight(&self.name, &self.pattern),
            Some(s) if s.is_empty() => Rule::delete(&self.name, &self.pattern),
            Some(s) => Rule::replace(&self.name, &self.pattern, s),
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
    pub fn with_builtin() -> Self {
        let rules = builtin_presets()
            .iter()
            .filter(|p| !p.is_template())
            .map(|p| RuleEntry::from(p.to_rule()))
            .collect();
        Self {
            rules,
            ..Default::default()
        }
    }
    pub fn add_custreg(&mut self, content: &str) -> Result<usize> {
        let rules = legacy_import::parse_custreg(content)?;
        let n = rules.len();
        self.rules.extend(rules.into_iter().map(RuleEntry::from));
        Ok(n)
    }
    pub fn add_remove(&mut self, content: &str) -> usize {
        let lits = legacy_import::parse_remove(content);
        let n = lits.len();
        self.literals.extend(lits);
        // 新增词条使上一轮的整表授权失效。
        self.literals_enabled = false;
        n
    }
    pub fn disable_all(&mut self) {
        self.literals_enabled = false;
        for r in &mut self.rules {
            r.enabled = false;
        }
    }
    pub fn to_pipeline(&self) -> (Pipeline, Vec<String>) {
        let mut pipe = Pipeline::new();
        if self.literals_enabled && !self.literals.is_empty() {
            pipe = pipe.with_literal(LiteralRemover::new(&self.literals));
        }
        let mut errors = Vec::new();
        for entry in self.rules.iter().filter(|e| e.enabled) {
            if entry.pattern.is_empty() {
                errors.push(format!("{}: 模式不能为空", entry.name));
                continue;
            }
            match entry.to_rule().compile() {
                Ok(r) => pipe = pipe.push(r),
                Err(e) => errors.push(e.to_string()),
            }
        }
        (pipe, errors)
    }
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| Error::Book(e.to_string()))
    }
    /// 导入外部文件只接纳定义，不继承文件中声明的执行权限。
    pub fn from_json(s: &str) -> Result<Self> {
        let mut rules: Self = serde_json::from_str(s)
            .map_err(|e| Error::Book(format!("规则库 JSON 解析失败: {e}")))?;
        rules.disable_all();
        Ok(rules)
    }
    pub fn sandbox(entry: &RuleEntry, sample: &str) -> Result<String> {
        entry.to_rule().compile()?.apply(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imported_rules_require_explicit_enablement() {
        let mut lib = RuleLibrary::default();
        lib.add_custreg("替换\n(a)(b)\n$2$1\n提取的得地行\n.*的.*\n\n")
            .unwrap();
        lib.add_remove("广告X\n");
        let input = "ab 广告X\n这是正常的句子。\n";
        assert_eq!(lib.to_pipeline().0.run(input).unwrap().text, input);
        assert_eq!(lib.rules[1].mode(), Mode::Delete);
        lib.rules[0].enabled = true;
        lib.literals_enabled = true;
        assert_eq!(
            lib.to_pipeline().0.run(input).unwrap().text,
            "ba \n这是正常的句子。\n"
        );
        let restored = RuleLibrary::from_json(&lib.to_json().unwrap()).unwrap();
        assert_eq!(restored.to_pipeline().0.run(input).unwrap().text, input);
        lib.add_remove("正常\n");
        assert!(!lib.literals_enabled);
    }
    #[test]
    fn builtin_modes_survive_library_conversion() {
        let mut lib = RuleLibrary::with_builtin();
        assert_eq!(lib.rules.len(), 26);
        for (id, expected) in [(29, "甲\n乙\n"), (30, "甲\n\n乙\n")] {
            lib.disable_all();
            let preset = builtin_presets().iter().find(|p| p.id == id).unwrap();
            let e = lib
                .rules
                .iter_mut()
                .find(|e| e.name == preset.name)
                .unwrap();
            assert_eq!(e.mode(), Mode::Delete);
            e.enabled = true;
            assert_eq!(
                lib.to_pipeline().0.run("甲\n  \n乙\n").unwrap().text,
                expected
            );
        }
    }
    #[test]
    fn sandbox_and_bad_rule_reported() {
        let mut e = RuleEntry::from(Rule::replace("t", "(a)", "[$1]"));
        assert_eq!(RuleLibrary::sandbox(&e, "a").unwrap(), "[a]");
        e.enabled = true;
        e.pattern = "[".into();
        let lib = RuleLibrary {
            rules: vec![e],
            ..Default::default()
        };
        assert_eq!(lib.to_pipeline().1.len(), 1);
    }
}
