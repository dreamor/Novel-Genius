//! 从 txtFormat 下拉列表提取并过滤的候选名，既非完整清单，也不是可执行规则表。
//! `HelpDoc` 只标记同名项；未核实原工具的名称、正则、替换是否逐条对应。
//! 每条附 `verdict` 核实结论（covered/implemented/deferred），见报告 §8.1。

use std::sync::OnceLock;

use serde::Deserialize;

/// 候选名称与帮助文档的关联状态，不代表已完成配对。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum PairStatus {
    /// 帮助文档内置库有同名预设。
    #[serde(rename = "help_doc")]
    HelpDoc,
    /// 尚无同名关联。
    #[serde(rename = "pending")]
    Pending,
}

/// 核实结论分类（报告 §8.1/第四阶段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VerdictClass {
    /// 既有预设或 core 能力等价覆盖（非逐字配对）。
    Covered,
    /// 本轮新增 ng 预设（编号 33–51）实现。
    Implemented,
    /// 语义未核实，暂缓；note 记录原因。
    Deferred,
}

/// 逐条核实结论：`maps_to` 指向 `preset:N` 或 `core:模块`；deferred 无映射。
#[derive(Debug, Clone, Deserialize)]
pub struct Verdict {
    pub class: VerdictClass,
    #[serde(default)]
    pub maps_to: Option<String>,
    #[serde(default)]
    pub note: String,
}

/// 名表条目。
#[derive(Debug, Clone, Deserialize)]
pub struct CatalogEntry {
    pub name: String,
    pub status: PairStatus,
    pub verdict: Verdict,
}

#[derive(Deserialize)]
struct CatalogFile {
    entries: Vec<CatalogEntry>,
}

static CATALOG: OnceLock<Vec<CatalogEntry>> = OnceLock::new();

/// 过滤后的候选名表。可执行预设请使用 [`super::builtin_presets`]。
pub fn catalog_entries() -> &'static [CatalogEntry] {
    CATALOG.get_or_init(|| {
        let raw = include_str!("data/catalog.json");
        let file: CatalogFile = serde_json::from_str(raw).expect("预设名表 JSON 解析失败");
        file.entries
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::preset::builtin_presets;

    #[test]
    fn catalog_candidates_are_distinct_and_not_truncated() {
        let c = catalog_entries();
        let names: HashSet<_> = c.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(c.len(), 86);
        assert_eq!(names.len(), c.len());
        assert!(names.contains("查找 纯序号章节名（默认添加“第章”）"));
        assert!(!names.contains("查找 纯序号章节名（默认添加“第章"));
    }

    #[test]
    fn help_doc_only_marks_same_name() {
        for e in catalog_entries() {
            assert_eq!(
                e.status == PairStatus::HelpDoc,
                builtin_presets().iter().any(|p| p.name == e.name),
                "{}",
                e.name
            );
        }
        assert!(catalog_entries()
            .iter()
            .any(|e| e.name == "查找 生僻字" && e.status == PairStatus::Pending));
    }

    #[test]
    fn every_entry_has_a_resolvable_verdict() {
        use crate::preset::{all_presets, ng_presets};
        let c = catalog_entries();
        let mut covered = 0;
        let mut implemented = 0;
        let mut deferred = 0;
        for e in c {
            assert!(!e.verdict.note.is_empty(), "{}", e.name);
            match e.verdict.class {
                VerdictClass::Covered | VerdictClass::Implemented => {
                    let target = e
                        .verdict
                        .maps_to
                        .as_deref()
                        .unwrap_or_else(|| panic!("{} 缺 maps_to", e.name));
                    if let Some(id) = target.strip_prefix("preset:") {
                        let id: u32 = id.parse().unwrap();
                        assert!(
                            all_presets().iter().any(|p| p.id == id),
                            "{} → {target} 不存在",
                            e.name
                        );
                        if e.verdict.class == VerdictClass::Implemented {
                            assert!(
                                ng_presets().iter().any(|p| p.id == id),
                                "{} implemented 必须指向 ng 预设",
                                e.name
                            );
                            implemented += 1;
                        } else {
                            covered += 1;
                        }
                    } else {
                        assert!(target.starts_with("core:"), "{} → {target} 非法", e.name);
                        assert_eq!(e.verdict.class, VerdictClass::Covered);
                        covered += 1;
                    }
                }
                VerdictClass::Deferred => {
                    assert!(e.verdict.maps_to.is_none(), "{}", e.name);
                    deferred += 1;
                }
            }
        }
        assert_eq!((covered, implemented, deferred), (42, 19, 25));
        assert_eq!(covered + implemented + deferred, c.len());
    }
}
