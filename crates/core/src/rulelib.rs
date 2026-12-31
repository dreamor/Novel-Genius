//! 用户导入的规则和字面清单先审阅再启用。文件模式与执行权限互相独立。
use crate::{
    legacy_import,
    preset::all_presets,
    rules::{Dialect, LiteralRemover, Mode, Pipeline, Rule},
    Error, Result,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleEntry {
    pub name: String,
    pub pattern: String,
    /// None=仅审阅；Some("")=删除；Some(s)=替换。
    pub replacement: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub legacy: bool,
    /// 用户分组标签（空=未分组）；仅用于组织与过滤，不影响执行。
    #[serde(default)]
    pub group: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
            group: String::new(),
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
        let rules = all_presets()
            .into_iter()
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
        // NG-040：用户规则管线启用逐规则结构保护——字面删除与正则编辑凡落在
        // 图片路径/URL/HTML 内一律跳过，避免用户规则破坏图片引用/链接/标签。
        let mut pipe = Pipeline::new().with_structure_protection();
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

/// 规则方案目录（config_dir/rule-profiles）。
pub fn rule_profiles_dir() -> Option<std::path::PathBuf> {
    crate::project::config_dir().map(|d| d.join("rule-profiles"))
}

/// 方案名清洗：拒绝空名与路径字符，防目录穿越。
fn sanitize_profile_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty()
        || n == "."
        || n == ".."
        || n.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
    {
        return Err(Error::Book("方案名不能为空或含路径字符".into()));
    }
    Ok(n.to_owned())
}

/// 列出已保存的规则方案名（排序）。
pub fn list_rule_profiles() -> Vec<String> {
    let Some(dir) = rule_profiles_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let p = e.path();
            if p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"))
            {
                p.file_stem().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .collect();
    names.sort();
    names
}

/// 保存规则方案（覆盖同名）。
pub fn save_rule_profile(name: &str, rules: &RuleLibrary) -> Result<()> {
    let dir = rule_profiles_dir().ok_or_else(|| Error::Book("无法确定配置目录".into()))?;
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.json", sanitize_profile_name(name)?));
    std::fs::write(path, rules.to_json()?)?;
    Ok(())
}

/// 加载规则方案。这是用户显式切换到自己保存的方案，保留其启用状态；
/// 与「导入外部文件默认关闭」（[`RuleLibrary::from_json`]）的安全语义区分。
pub fn load_rule_profile(name: &str) -> Result<RuleLibrary> {
    let dir = rule_profiles_dir().ok_or_else(|| Error::Book("无法确定配置目录".into()))?;
    let path = dir.join(format!("{}.json", sanitize_profile_name(name)?));
    let s = std::fs::read_to_string(&path)?;
    serde_json::from_str(&s).map_err(|e| Error::Book(format!("规则方案 JSON 无效: {e}")))
}

/// 删除规则方案。
pub fn delete_rule_profile(name: &str) -> Result<()> {
    let dir = rule_profiles_dir().ok_or_else(|| Error::Book("无法确定配置目录".into()))?;
    let path = dir.join(format!("{}.json", sanitize_profile_name(name)?));
    std::fs::remove_file(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset::builtin_presets;
    #[test]
    fn profile_name_rejects_empty_and_path_chars() {
        assert!(sanitize_profile_name("我的方案").is_ok());
        for bad in [
            "", "  ", ".", "..", "a/b", "a\\b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b",
        ] {
            assert!(sanitize_profile_name(bad).is_err(), "{bad}");
        }
    }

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
        // 帮助文档 26 条固定预设 + 核实补全 18 条固定预设（模板不入默认库）。
        assert_eq!(lib.rules.len(), 44);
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
