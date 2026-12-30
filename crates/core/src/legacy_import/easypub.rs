//! EasyPub `config.xml` / `ereaders.xml` 的**只读**解析（规格见 docs/reference/txtformat-easypub.md）。
//!
//! 仅提取事实性数据（预定义正则、上次选项、高级选项、阅读器字体）供报告与
//! **显式**映射使用：不解释 .NET 正则方言、不自动应用到正文或分章。
//! 若日后要把 `FullReg` 当我方分章正则编译，须先警告方言差异（锚点/`\s`/命名组），
//! 并经预览确认——本模块不做任何自动改写。

use crate::{Error, Result};
use roxmltree::{Document, Node};
use std::collections::BTreeMap;

/// EasyPub 主配置的事实性快照。选项以「元素名→修剪后文本」保存，空元素为 ""。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EasyPubConfig {
    pub xml_version: Option<String>,
    pub ereaders_config: Option<String>,
    /// 「预定义标题→附加表达式」下拉项（AdditionalReg/data）。
    pub additional_reg: Vec<String>,
    /// 「正则表达式」下拉项（FullReg/data）。
    pub full_reg: Vec<String>,
    pub recent: BTreeMap<String, String>,
    pub advanced: BTreeMap<String, String>,
}

/// 一个阅读器型号及其字体路径（允许多个并列）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EreaderModel {
    pub name: String,
    pub fonts: Vec<String>,
}

fn parse_doc(xml: &str) -> Result<Document<'_>> {
    // 实物文件带 UTF-8 BOM；roxmltree 不接受 BOM，先剥离。
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    Document::parse(xml).map_err(|e| Error::Book(format!("EasyPub XML 解析失败：{e}")))
}

fn child<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name(tag))
}

fn text_of(node: Node) -> String {
    node.text().unwrap_or("").trim().to_owned()
}

fn collect_data(node: Node) -> Vec<String> {
    node.children()
        .filter(|n| n.has_tag_name("data"))
        .map(text_of)
        .filter(|s| !s.is_empty())
        .collect()
}

fn flatten_options(node: Node) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for c in node.children().filter(|n| n.is_element()) {
        map.entry(c.tag_name().name().to_owned())
            .or_insert_with(|| text_of(c));
    }
    map
}

/// 解析 `config.xml`。根元素须为 `EasyPubConfig`；缺失的节按空处理。
pub fn parse_config(xml: &str) -> Result<EasyPubConfig> {
    let doc = parse_doc(xml)?;
    let root = doc.root_element();
    if !root.has_tag_name("EasyPubConfig") {
        return Err(Error::Book(
            "EasyPub config.xml 根元素须为 EasyPubConfig".into(),
        ));
    }
    let mut cfg = EasyPubConfig {
        xml_version: child(root, "XMLVersion").map(text_of),
        ereaders_config: child(root, "eReadersConfig").map(text_of),
        ..Default::default()
    };
    if let Some(re) = child(root, "MyRegExp") {
        if let Some(a) = child(re, "AdditionalReg") {
            cfg.additional_reg = collect_data(a);
        }
        if let Some(f) = child(re, "FullReg") {
            cfg.full_reg = collect_data(f);
        }
    }
    if let Some(r) = child(root, "RecentOptions") {
        cfg.recent = flatten_options(r);
    }
    if let Some(a) = child(root, "AdvancedOptions") {
        cfg.advanced = flatten_options(a);
    }
    Ok(cfg)
}

/// 解析 `ereaders.xml`（根同为 `EasyPubConfig`，内含 `eReaders/model`）。
pub fn parse_ereaders(xml: &str) -> Result<Vec<EreaderModel>> {
    let doc = parse_doc(xml)?;
    let root = doc.root_element();
    if !root.has_tag_name("EasyPubConfig") {
        return Err(Error::Book(
            "EasyPub ereaders.xml 根元素须为 EasyPubConfig".into(),
        ));
    }
    let mut out = Vec::new();
    if let Some(readers) = child(root, "eReaders") {
        for model in readers.children().filter(|n| n.has_tag_name("model")) {
            let name = child(model, "name").map(text_of).unwrap_or_default();
            let fonts = model
                .children()
                .filter(|n| n.has_tag_name("font"))
                .map(text_of)
                .filter(|s| !s.is_empty())
                .collect();
            out.push(EreaderModel { name, fonts });
        }
    }
    Ok(out)
}

/// 按设备名查字体清单（大小写不敏感、去首尾空白匹配）。供导出参考设备用字。
/// 注意：本项目导出按用户选定字体子集化嵌入；设备专属字体映射的完整应用
/// 须 EasyPub 行为差分确认语义（见 docs/history/completeness-gap-analysis.md），此处仅提供只读查询。
pub fn device_fonts<'a>(models: &'a [EreaderModel], name: &str) -> Option<&'a [String]> {
    let key = name.trim();
    models
        .iter()
        .find(|m| m.name.trim().eq_ignore_ascii_case(key))
        .map(|m| m.fonts.as_slice())
}

/// 设备→字体映射的只读报告（供 CLI/桌面展示，不应用到导出）。
pub fn font_mapping_report(models: &[EreaderModel]) -> String {
    use std::fmt::Write;
    let mut s = String::from("阅读设备字体映射（只读，未应用到导出）\n");
    if models.is_empty() {
        s.push_str("  （无设备型号）\n");
    }
    for m in models {
        let _ = writeln!(s, "  {}：{}", m.name, m.fonts.join("、"));
    }
    s
}

/// 人类可读报告（只读，明确标注未应用）。供 CLI `--easypub-config` 与桌面展示。
pub fn report(cfg: &EasyPubConfig) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(s, "EasyPub 配置（只读解析，未应用到任何文本）");
    if let Some(v) = &cfg.xml_version {
        let _ = writeln!(s, "XMLVersion: {v}");
    }
    if let Some(f) = &cfg.ereaders_config {
        let _ = writeln!(s, "阅读器字体配置: {f}");
    }
    let _ = writeln!(s, "附加标题正则 {} 条:", cfg.additional_reg.len());
    for r in &cfg.additional_reg {
        let _ = writeln!(s, "  {r}");
    }
    let _ = writeln!(
        s,
        "分章正则 {} 条（.NET 方言，未经我方引擎验证）:",
        cfg.full_reg.len()
    );
    for r in &cfg.full_reg {
        let _ = writeln!(s, "  {r}");
    }
    let _ = writeln!(s, "RecentOptions（{} 项）:", cfg.recent.len());
    for (k, v) in &cfg.recent {
        let _ = writeln!(s, "  {k} = {v}");
    }
    let _ = writeln!(s, "AdvancedOptions（{} 项）:", cfg.advanced.len());
    for (k, v) in &cfg.advanced {
        let _ = writeln!(s, "  {k} = {v}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<EasyPubConfig>
  <XMLVersion>2</XMLVersion>
  <eReadersConfig>ereaders.xml</eReadersConfig>
  <MyRegExp>
    <AdditionalReg>
      <data>^\\s*(简介|序言)</data>
      <data>^\\s*(前言|自序)</data>
    </AdditionalReg>
    <FullReg>
      <data>^\\s*第[0-9]+章</data>
      <data>^\\s*Chapter\\s*[0-9]*</data>
    </FullReg>
  </MyRegExp>
  <RecentOptions>
    <splitmode>0</splitmode>
    <lineheight>125</lineheight>
    <fontsize>120</fontsize>
    <indent>0</indent>
    <removeblankline>1</removeblankline>
    <addspace>1</addspace>
    <addspacecount>2</addspacecount>
    <simple_reg_p1>第</simple_reg_p1>
    <simple_reg_p2>2</simple_reg_p2>
    <simple_reg_p3>章</simple_reg_p3>
    <font_customized>
    </font_customized>
    <outputfolder>D:\\Download</outputfolder>
  </RecentOptions>
  <AdvancedOptions>
    <forceemptychapter>1</forceemptychapter>
    <mobistrip>1</mobistrip>
    <mobisync>1</mobisync>
    <mobiformat>0</mobiformat>
    <tempdir>
    </tempdir>
  </AdvancedOptions>
</EasyPubConfig>";

    const EREADERS: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<EasyPubConfig>
  <eReaders>
    <model>
      <name>Nook</name>
      <font>res:///system/fonts/DroidSansFallback.ttf</font>
      <font>res:///ebook/fonts/zw.ttf</font>
    </model>
    <model>
      <name>SONY PRS-505</name>
      <font>res:///Data/FONT/tt0003m_.ttf</font>
    </model>
  </eReaders>
</EasyPubConfig>";

    #[test]
    fn parse_config_extracts_facts() {
        let cfg = parse_config(CONFIG).unwrap();
        assert_eq!(cfg.xml_version.as_deref(), Some("2"));
        assert_eq!(cfg.ereaders_config.as_deref(), Some("ereaders.xml"));
        assert_eq!(cfg.additional_reg.len(), 2);
        assert_eq!(cfg.full_reg.len(), 2);
        assert!(cfg.full_reg[0].contains("第[0-9]+章"));
        assert_eq!(cfg.recent.get("splitmode").map(String::as_str), Some("0"));
        assert_eq!(
            cfg.recent.get("lineheight").map(String::as_str),
            Some("125")
        );
        assert_eq!(
            cfg.recent.get("addspacecount").map(String::as_str),
            Some("2")
        );
        assert_eq!(
            cfg.recent.get("simple_reg_p1").map(String::as_str),
            Some("第")
        );
        // 空元素修剪为 ""。
        assert_eq!(
            cfg.recent.get("font_customized").map(String::as_str),
            Some("")
        );
        assert_eq!(
            cfg.recent.get("outputfolder").map(String::as_str),
            Some("D:\\Download")
        );
        assert_eq!(cfg.advanced.get("mobistrip").map(String::as_str), Some("1"));
        assert_eq!(
            cfg.advanced.get("mobiformat").map(String::as_str),
            Some("0")
        );
        assert_eq!(cfg.advanced.get("tempdir").map(String::as_str), Some(""));
    }

    #[test]
    fn parse_ereaders_extracts_models_and_fonts() {
        let models = parse_ereaders(EREADERS).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name, "Nook");
        assert_eq!(models[0].fonts.len(), 2);
        assert_eq!(models[1].name, "SONY PRS-505");
        assert_eq!(models[1].fonts.len(), 1);
        // 设备字体查询（大小写不敏感）。
        assert_eq!(device_fonts(&models, "nook").map(<[String]>::len), Some(2));
        assert_eq!(
            device_fonts(&models, "SONY PRS-505").map(<[String]>::len),
            Some(1)
        );
        assert!(device_fonts(&models, "不存在").is_none());
        let r = font_mapping_report(&models);
        assert!(r.contains("未应用"));
        assert!(r.contains("Nook"));
    }

    #[test]
    fn report_is_read_only_and_lists_regexes() {
        let cfg = parse_config(CONFIG).unwrap();
        let r = report(&cfg);
        assert!(r.contains("未应用"));
        assert!(r.contains("分章正则 2 条"));
        assert!(r.contains("splitmode = 0"));
        assert!(r.contains(".NET 方言"));
    }

    #[test]
    fn wrong_root_and_malformed_rejected() {
        assert!(parse_config("<Other/>").is_err());
        assert!(parse_config("<EasyPubConfig>").is_err());
        assert!(parse_ereaders("<Other/>").is_err());
        // 缺失节按空处理，不报错。
        let cfg = parse_config("<EasyPubConfig></EasyPubConfig>").unwrap();
        assert!(cfg.full_reg.is_empty());
        assert!(cfg.recent.is_empty());
        assert_eq!(cfg.xml_version, None);
    }

    /// 实物对照（本地 reference/EasyPub，gitignored，仅本机运行）。
    #[test]
    #[ignore = "需本地 reference/EasyPub 实物文件"]
    fn real_easypub_files() {
        let base = concat!(env!("CARGO_MANIFEST_DIR"), "/../../reference/EasyPub/");
        let config = std::fs::read_to_string(format!("{base}config.xml")).unwrap();
        let cfg = parse_config(&config).unwrap();
        assert_eq!(cfg.xml_version.as_deref(), Some("2"));
        assert_eq!(cfg.additional_reg.len(), 2);
        assert_eq!(cfg.full_reg.len(), 2);
        assert_eq!(cfg.recent.get("splitmode").map(String::as_str), Some("0"));
        assert_eq!(
            cfg.recent.get("lineheight").map(String::as_str),
            Some("125")
        );
        assert_eq!(
            cfg.recent.get("addspacecount").map(String::as_str),
            Some("2")
        );
        assert_eq!(cfg.advanced.get("mobistrip").map(String::as_str), Some("1"));
        let ereaders = std::fs::read_to_string(format!("{base}ereaders.xml")).unwrap();
        let models = parse_ereaders(&ereaders).unwrap();
        assert_eq!(models.len(), 3);
        assert!(models[0].name.contains("Nook"));
        assert!(models[2].fonts.len() > 10);
    }
}
