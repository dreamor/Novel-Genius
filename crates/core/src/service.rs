//! 统一应用服务入口：桌面 / CLI / 批处理共用同一打开、资源解析与导出语义。
//!
//! 界面与命令行只负责交互与参数收集；「如何打开书籍、如何解析资源目录、
//! 如何导出已确认内容」的业务决策集中在本模块，避免同一功能在多个入口
//! 产生不同行为（历史上项目插图基准目录、Calibre 路径曾因此分歧）。

use crate::{
    automation::Plan, epub::ExportOptions, kindle::KindleFormat, model::OwnedBook,
    project::Project, rulelib::RuleLibrary, workflow::Workflow, Result,
};
use std::path::{Path, PathBuf};

/// 打开项目存档的结果：存档本体 + 资源基准目录。
pub struct OpenedProject {
    pub project: Project,
    /// 插图等资源基准目录：优先存档记录的源 TXT 目录，其次项目文件目录。
    pub resource_base: PathBuf,
}

/// 打开项目存档并解析资源基准目录（桌面与 CLI 共用）。
pub fn open_project(path: &Path) -> Result<OpenedProject> {
    let project = Project::load(path)?;
    let resource_base = project.resource_base(path);
    Ok(OpenedProject {
        project,
        resource_base,
    })
}

/// 导出**已确认**的书稿：不重新分章、不执行任何整理方案/规则/词对。
/// 「制作电子书」与「仅导出当前书稿」共用此入口；整理类操作请走 Workflow。
pub fn export_confirmed(
    book: &OwnedBook,
    dir: &Path,
    formats: &[KindleFormat],
    converter: Option<&Path>,
    options: &ExportOptions,
) -> Result<()> {
    Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])?
        .run(book.clone())?
        .publish(dir, formats, converter, options)
}

/// 一次处理请求（报告 §2.3 统一服务层）：桌面与 CLI 共用同一装配逻辑，
/// 避免「同一功能在多个入口产生不同行为」。
pub struct ProcessingRequest {
    pub plan: Plan,
    pub rules: RuleLibrary,
    pub pairs: Vec<(String, String)>,
    pub pinyin: Vec<(String, String)>,
    pub delete_duplicates: bool,
    pub renumber: Option<(u64, bool)>,
}

impl ProcessingRequest {
    /// 仅排版方案 + 已授权规则/词对/拼音（桌面自动整理/预览的常用形态）。
    pub fn new(
        plan: Plan,
        rules: RuleLibrary,
        pairs: Vec<(String, String)>,
        pinyin: Vec<(String, String)>,
    ) -> Self {
        Self {
            plan,
            rules,
            pairs,
            pinyin,
            delete_duplicates: false,
            renumber: None,
        }
    }
}

/// 统一处理入口：装配 Workflow（含去重/重编号开关）并执行，返回可预览/提交/发布的结果。
pub fn process(req: &ProcessingRequest, book: OwnedBook) -> Result<crate::workflow::Outcome> {
    prepare(req)?.run(book)
}

/// 装配一次处理请求（不执行）。批处理复用同一装配，再对每本书调用 [`crate::workflow::Workflow::run`]。
pub fn prepare(req: &ProcessingRequest) -> Result<Workflow> {
    let mut flow =
        Workflow::new(&req.plan, &req.rules, req.pairs.clone())?.with_pinyin(req.pinyin.clone());
    flow.delete_duplicates = req.delete_duplicates;
    flow.renumber = req.renumber;
    Ok(flow)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Encoding, EncodingMeta};

    #[test]
    fn open_project_resolves_resource_base_from_recorded_source() {
        let tmp = tempfile::tempdir().unwrap();
        let books = tmp.path().join("books");
        let projects = tmp.path().join("projects");
        std::fs::create_dir_all(&books).unwrap();
        std::fs::create_dir_all(&projects).unwrap();
        let source = books.join("a.txt");
        std::fs::write(&source, "第1章\n甲\n").unwrap();
        let project = Project::from_source_text(
            "第1章\n甲\n",
            "书",
            None,
            RuleLibrary::default(),
            EncodingMeta {
                encoding: Encoding::Utf8,
                has_bom: false,
            },
            Some(&source),
        )
        .unwrap();
        let path = projects.join("a.ngproj");
        project.save(&path).unwrap();
        let opened = open_project(&path).unwrap();
        assert_eq!(opened.resource_base, books);
        assert_eq!(opened.project.book.title, "书");
    }

    #[test]
    fn export_confirmed_does_not_reprocess() {
        let tmp = tempfile::tempdir().unwrap();
        // 含非幂等规则目标文本：导出绝不应再执行任何替换。
        let book = OwnedBook::from_text("第1章\n甲来了。\n", "书", None, None).unwrap();
        let dir = tmp.path().join("out");
        export_confirmed(&book, &dir, &[], None, &ExportOptions::default()).unwrap();
        let txt = std::fs::read_to_string(dir.join("book.txt")).unwrap();
        assert_eq!(txt, "第1章\n甲来了。\n");
        assert!(dir.join("book.epub").exists());
    }

    #[test]
    fn process_applies_plan_rules_and_switch_flags() {
        use crate::automation::Plan;
        use crate::rulelib::RuleEntry;
        let book = OwnedBook::from_text(
            "第1章 起\n甲\n第2章 承\n甲\n第1章 起\n甲\n",
            "书",
            None,
            None,
        )
        .unwrap();
        let mut rules = RuleLibrary::default();
        rules.rules.push(RuleEntry {
            name: "甲→乙".into(),
            pattern: "甲".into(),
            replacement: Some("乙".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        let mut req = ProcessingRequest::new(Plan::default(), rules, Vec::new(), Vec::new());
        req.delete_duplicates = true;
        req.renumber = Some((10, false));
        let out = process(&req, book).unwrap();
        // 默认方案不修改文本；规则把甲换成乙；去重删掉完全重复的一章。
        let text = out.book.to_text();
        assert!(text.contains("乙"), "{text}");
        assert!(!text.contains('甲'), "{text}");
        // 去重：完全相同（含标题+正文）的第二组「第1章 起\n乙」被删。
        assert_eq!(out.book.chapters.len(), 2);
        assert!(
            out.book.chapters[0].title.contains("10"),
            "{:?}",
            out.book.chapters[0].title
        );
    }
}
