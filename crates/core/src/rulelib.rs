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
    /// 稳定规则 ID（NG-107）：移动/删除/复制/整库替换后仍能定位编辑目标。
    /// 0=未分配（旧 JSON 缺省），加载时由 [`RuleLibrary::ensure_rule_ids`] 补齐。
    #[serde(default)]
    pub id: u64,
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

/// 规则 ID 分配器：0 保留为「未分配」，从 1 起单调递增。进程内唯一；
/// 跨进程靠存档加载时 [`RuleLibrary::ensure_rule_ids`] 抬高水位避免冲突。
static NEXT_RULE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// 分配新的规则 ID。
pub fn fresh_rule_id() -> u64 {
    NEXT_RULE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn reserve_rule_ids_above(max: u64) {
    NEXT_RULE_ID.fetch_max(max + 1, std::sync::atomic::Ordering::Relaxed);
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
            id: fresh_rule_id(),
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
    /// NG-107：补齐缺失（id=0）与重复的规则 ID 并抬高分配器水位，返回修正
    /// 条数。旧 JSON / 规则方案 / .ngproj 加载后调用，镜像章节 ID 的迁移模式
    /// （[`crate::model::OwnedBook::ensure_ids`]）。
    pub fn ensure_rule_ids(&mut self) -> usize {
        let mut fixed = 0;
        let mut seen = std::collections::HashSet::new();
        for r in &mut self.rules {
            if r.id != 0 && seen.insert(r.id) {
                reserve_rule_ids_above(r.id);
            } else {
                r.id = fresh_rule_id();
                seen.insert(r.id);
                fixed += 1;
            }
        }
        fixed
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
        // NG-107：导入的旧 JSON 缺 id 字段（serde 缺省 0）——补齐稳定 ID，
        // 手工编辑造成的重复 ID 也一并重派。
        rules.ensure_rule_ids();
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
    let mut rules: RuleLibrary =
        serde_json::from_str(&s).map_err(|e| Error::Book(format!("规则方案 JSON 无效: {e}")))?;
    // NG-107：旧方案文件缺 id 字段时补齐稳定 ID。
    rules.ensure_rule_ids();
    Ok(rules)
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

    /// NG-107：内置/构造的规则持有非零且不重复的稳定 ID；JSON 往返保留 ID。
    #[test]
    fn rule_ids_unique_nonzero_and_json_roundtrip() {
        let lib = RuleLibrary::with_builtin();
        let ids: Vec<u64> = lib.rules.iter().map(|r| r.id).collect();
        assert!(ids.iter().all(|&i| i != 0), "内置规则 ID 不得为 0");
        let mut seen = std::collections::HashSet::new();
        assert!(ids.iter().all(|i| seen.insert(*i)), "内置规则 ID 不得重复");
        let restored = RuleLibrary::from_json(&lib.to_json().unwrap()).unwrap();
        assert_eq!(
            restored.rules.iter().map(|r| r.id).collect::<Vec<_>>(),
            ids,
            "JSON 往返必须保留 ID"
        );
    }

    /// NG-107：旧版 JSON 无 id 字段——加载时补齐（serde 缺省 0 → 重派）。
    #[test]
    fn legacy_json_without_ids_gets_ids_on_load() {
        let mut lib = RuleLibrary::default();
        lib.rules
            .push(RuleEntry::from(Rule::replace("a", "甲", "乙")));
        lib.rules.push(RuleEntry::from(Rule::delete("d", "丙")));
        let json = lib.to_json().unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        for r in v["rules"].as_array_mut().unwrap() {
            r.as_object_mut().unwrap().remove("id");
        }
        let restored = RuleLibrary::from_json(&v.to_string()).unwrap();
        assert!(restored.rules.iter().all(|r| r.id != 0));
        assert_ne!(restored.rules[0].id, restored.rules[1].id);
    }

    /// NG-107：手工编辑 JSON 造成重复 ID——加载时重派避免身份错认。
    #[test]
    fn duplicate_ids_in_json_reassigned() {
        let mut lib = RuleLibrary::default();
        lib.rules
            .push(RuleEntry::from(Rule::replace("a", "甲", "乙")));
        lib.rules
            .push(RuleEntry::from(Rule::replace("b", "丙", "丁")));
        let json = lib.to_json().unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let dup = v["rules"][0]["id"].clone();
        v["rules"][1]["id"] = dup;
        let restored = RuleLibrary::from_json(&v.to_string()).unwrap();
        assert_ne!(
            restored.rules[0].id, restored.rules[1].id,
            "重复 ID 加载后必须重派"
        );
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
