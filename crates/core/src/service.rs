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

/// 整理配置指纹（P1-08）：只覆盖**实际执行**的配置——已启用的规则、
/// 已授权的字面清单/词对/拼音与排版方案。改动未启用的规则定义不会
/// 使「重复整理防护」失效；跨版本稳定（FNV-1a，不依赖标准库哈希器）。
pub fn organize_fingerprint(
    plan: &Plan,
    rules: &RuleLibrary,
    pairs: &[(String, String)],
    pinyin: &[(String, String)],
) -> String {
    // NG-024：指纹只覆盖真正影响执行结果的语义——表达式/替换/方言/启用状态。
    // 纯展示的名称与分组不参与：调整分组不改变行为，不应触发重复执行确认。
    let effective: Vec<serde_json::Value> = rules
        .rules
        .iter()
        .filter(|r| r.enabled)
        .map(|r| {
            serde_json::json!({
                "pattern": r.pattern,
                "replacement": r.replacement,
                "legacy": r.legacy,
            })
        })
        .collect();
    let literals: &[String] = if rules.literals_enabled {
        &rules.literals
    } else {
        &[]
    };
    let json = serde_json::json!({
        "plan": plan,
        "rules": effective,
        "literals": literals,
        "pairs": pairs,
        "pinyin": pinyin,
    });
    let bytes = json.to_string();
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// 制作前检查输入（P1-07）：桌面「制作电子书 / 整理并导出」、CLI 与批处理共用。
pub struct PreflightInput<'a> {
    pub book: &'a OwnedBook,
    /// 插图资源基准目录（见 [`Project::resource_base`]）。
    pub image_base: Option<&'a Path>,
    /// 目标输出目录（尚未创建）。
    pub dir: &'a Path,
    /// 需要的 Kindle 转换格式；空表示仅 EPUB/TXT。
    pub formats: &'a [KindleFormat],
    pub converter: Option<&'a Path>,
    pub epub_version: crate::epub::EpubVersion,
    /// 已勾选嵌入字体但未选择字体文件。
    pub font_missing: bool,
    /// 已启用的高风险删除项数（删除规则 + 字面清单）。
    pub risky_rules: usize,
}

/// 制作前统一检查：级别 0=通过，1=风险需用户确认，2=阻断错误。
/// 空章/重号从书籍快照实时计算，不依赖界面缓存统计（P1-07）。
pub fn preflight(input: PreflightInput<'_>) -> Vec<(u8, String)> {
    let PreflightInput {
        book,
        image_base,
        dir,
        formats,
        converter,
        epub_version,
        font_missing,
        risky_rules,
    } = input;
    let mut lines: Vec<(u8, String)> = Vec::new();
    if book.title.trim().is_empty() {
        lines.push((2, "书名未填写".into()));
    } else {
        lines.push((0, format!("书名：{}", book.title)));
    }
    lines.push((0, format!("共 {} 章", book.chapters.len())));
    let parent_ok = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.is_dir())
        .unwrap_or(true);
    if !parent_ok {
        lines.push((2, "输出目录的上级目录不存在或不可用".into()));
    } else if dir.exists() && !dir.is_dir() {
        lines.push((2, "输出路径已存在且不是目录".into()));
    } else {
        lines.push((0, "输出目录可用".into()));
    }
    lines.push((0, format!("EPUB 版本：{epub_version:?}")));
    let missing = crate::epub::missing_images(&book.as_book(), image_base);
    if missing.is_empty() {
        lines.push((0, "插图引用全部可嵌入（或无插图）".into()));
    } else {
        lines.push((2, format!("插图缺失：{}", missing.join("、"))));
    }
    if font_missing {
        lines.push((1, "已勾选嵌入字体但未选择字体文件".into()));
    }
    if book.author.as_deref().is_none_or(|a| a.trim().is_empty()) {
        lines.push((1, "作者未填写（Kindle 可能显示 Unknown）".into()));
    }
    let empty = book
        .chapters
        .iter()
        .filter(|c| c.body.chars().all(char::is_whitespace))
        .count();
    if empty > 0 {
        lines.push((1, format!("存在 {empty} 个空章")));
    }
    let dup = crate::heading::analyze(book)
        .iter()
        .filter(|i| i.kind == crate::heading::IssueKind::DuplicateNumber)
        .count();
    if dup > 0 {
        lines.push((1, format!("存在 {dup} 处重号")));
    }
    if risky_rules > 0 {
        lines.push((1, format!("已启用 {risky_rules} 项高风险删除规则")));
    }
    if !formats.is_empty() && crate::kindle::calibre::locate(converter).is_none() {
        lines.push((
            1,
            "未找到 Calibre：Kindle 转换将失败（EPUB 仍会保留）".into(),
        ));
    }
    lines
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

    /// P1-08 回归：指纹只覆盖实际执行的配置，未启用规则的改动不影响。
    #[test]
    fn organize_fingerprint_ignores_disabled_rules() {
        let plan = Plan::default();
        let mut rules = RuleLibrary::default();
        rules.rules.push(crate::rulelib::RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "启用".into(),
            pattern: "甲".into(),
            replacement: Some("乙".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        let base = organize_fingerprint(&plan, &rules, &[], &[]);
        // 追加一条未启用规则：指纹不变。
        let mut more = rules.clone();
        more.rules.push(crate::rulelib::RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "未启用".into(),
            pattern: "丙".into(),
            replacement: None,
            enabled: false,
            legacy: false,
            group: String::new(),
        });
        assert_eq!(base, organize_fingerprint(&plan, &more, &[], &[]));
        // 启用它：指纹改变。
        more.rules[1].enabled = true;
        assert_ne!(base, organize_fingerprint(&plan, &more, &[], &[]));
        // 修改已启用规则的表达式：指纹改变。
        let mut edited = rules.clone();
        edited.rules[0].pattern = "甲甲".into();
        assert_ne!(base, organize_fingerprint(&plan, &edited, &[], &[]));
    }

    /// NG-024：纯展示的名称/分组不影响指纹；调整分组不触发重复执行确认。
    #[test]
    fn organize_fingerprint_ignores_display_name_and_group() {
        let plan = Plan::default();
        let mut rules = RuleLibrary::default();
        rules.rules.push(crate::rulelib::RuleEntry {
            id: crate::rulelib::fresh_rule_id(),
            name: "常用规则".into(),
            pattern: "甲".into(),
            replacement: Some("甲乙".into()),
            enabled: true,
            legacy: false,
            group: "常用".into(),
        });
        let base = organize_fingerprint(&plan, &rules, &[], &[]);
        let mut renamed = rules.clone();
        renamed.rules[0].name = "网文规则".into();
        renamed.rules[0].group = "网文".into();
        assert_eq!(base, organize_fingerprint(&plan, &renamed, &[], &[]));
        // 替换内容变化（实际行为改变）：指纹改变。
        let mut changed = rules.clone();
        changed.rules[0].replacement = Some("甲乙乙".into());
        assert_ne!(base, organize_fingerprint(&plan, &changed, &[], &[]));
    }

    /// P1-07 回归：检查从书籍快照实时计算，空章/重号/缺书名都能发现。
    #[test]
    fn preflight_computes_checks_from_snapshot() {
        let tmp = tempfile::tempdir().unwrap();
        let mut book =
            OwnedBook::from_text("第1章 甲\n正文。\n第1章 乙\n \n", "书", None, None).unwrap();
        book.title = String::new();
        let lines = preflight(PreflightInput {
            book: &book,
            image_base: None,
            dir: &tmp.path().join("out"),
            formats: &[],
            converter: None,
            epub_version: crate::epub::EpubVersion::V2,
            font_missing: false,
            risky_rules: 0,
        });
        assert!(lines.iter().any(|(lv, t)| *lv == 2 && t.contains("书名")));
        assert!(lines.iter().any(|(lv, t)| *lv == 1 && t.contains("空章")));
        assert!(lines.iter().any(|(lv, t)| *lv == 1 && t.contains("重号")));
        // 上级目录不存在 → 阻断。
        let lines = preflight(PreflightInput {
            book: &book,
            image_base: None,
            dir: &tmp.path().join("不存在").join("out"),
            formats: &[],
            converter: None,
            epub_version: crate::epub::EpubVersion::V2,
            font_missing: false,
            risky_rules: 0,
        });
        assert!(lines
            .iter()
            .any(|(lv, t)| *lv == 2 && t.contains("上级目录")));
    }

    /// origin/main 回归：process 统一装配方案/规则/去重/重编号开关。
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
            id: crate::rulelib::fresh_rule_id(),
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
