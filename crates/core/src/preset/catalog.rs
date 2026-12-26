//! 从 txtFormat 下拉列表提取并过滤的候选名，既非完整清单，也不是可执行规则表。
//! `HelpDoc` 只标记同名项；未核实原工具的名称、正则、替换是否逐条对应。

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

/// 名表条目。
#[derive(Debug, Clone, Deserialize)]
pub struct CatalogEntry {
    pub name: String,
    pub status: PairStatus,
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
}
