//! EasyPub `config.xml` → 本项目 Plan / 导出样式的**显式映射**（报告 §8.2、第四阶段）。
//!
//! 只映射语义已确认的选项，生成建议与警告；调用端（CLI `--easypub-migrate`、
//! 桌面「迁移 EasyPub 配置」）显式应用，且只覆盖映射到的项。
//! `FullReg`/`AdditionalReg` 为 .NET 方言：此处仅试编译暴露方言错误，
//! **不自动应用**到分章；实际使用须走我方分章入口并预览确认。

use super::easypub::EasyPubConfig;
use crate::automation::Plan;
use crate::epub_style::StyleOptions;
use crate::rules::Rule;

/// 一条分章正则候选在我方引擎的试编译结果（编译通过 ≠ 语义等价）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitCandidate {
    /// 来源节：`FullReg` 或 `AdditionalReg`。
    pub source: &'static str,
    pub pattern: String,
    /// None=编译通过；Some=我方引擎编译错误（方言差异或非法正则）。
    pub compile_error: Option<String>,
    /// 检出的 .NET 特有语法/方言差异提示。
    pub dialect_notes: Vec<&'static str>,
}

/// 显式映射结果：建议 + 警告 + 未映射清单，不携带任何自动改写。
#[derive(Debug, Clone, PartialEq)]
pub struct EasyPubMapping {
    /// 排版建议：默认全关，仅含已映射项。
    pub plan: Plan,
    /// 样式建议：默认样式 + 已映射的行高/字号。
    pub style: StyleOptions,
    /// 实际映射的 RecentOptions 键（调用端据此增量覆盖）。
    pub mapped_keys: Vec<String>,
    pub split_candidates: Vec<SplitCandidate>,
    pub warnings: Vec<String>,
    /// 未映射选项（键, 值），原样保留供报告。
    pub unmapped: Vec<(String, String)>,
}

impl EasyPubMapping {
    fn mapped(&self, key: &str) -> bool {
        self.mapped_keys.iter().any(|k| k == key)
    }

    /// 把已映射的排版项覆盖到目标方案（显式迁移入口调用）；未映射项不动。
    pub fn apply_to_plan(&self, plan: &mut Plan) {
        if self.mapped("addspace") {
            plan.indent = self.plan.indent.clone();
        }
        if self.mapped("removeblankline") {
            plan.paragraph_blank_lines = self.plan.paragraph_blank_lines;
        }
    }

    /// 已映射的样式覆盖（行高, 字号）；None=未映射，调用端保持原值。
    pub fn style_overrides(&self) -> (Option<u32>, Option<u32>) {
        (
            self.mapped("lineheight")
                .then_some(self.style.line_height_percent),
            self.mapped("fontsize")
                .then_some(self.style.font_size_percent),
        )
    }
}

/// 检出 .NET 特有语法与方言差异（事实性提示，不做翻译）。
fn dotnet_notes(pattern: &str) -> Vec<&'static str> {
    let mut notes = Vec::new();
    if pattern.contains(r"\s") || pattern.contains(r"\S") {
        notes.push(".NET \\s 含 Unicode 空白；本引擎行终止符按 LF 识别，CRLF 视图行为须预览确认");
    }
    // 平衡组 (?<name1-name2>) 与条件表达式 (?(id)…)：PCRE2 不支持。
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'(' && bytes[i + 1] == b'?' {
            if bytes[i + 2] == b'(' {
                notes.push("条件表达式 (?(…))：PCRE2 支持但语法有差异，语义等价须预览确认");
            } else if bytes[i + 2] == b'<'
                && i + 3 < bytes.len()
                && bytes[i + 3] != b'='
                && bytes[i + 3] != b'!'
            {
                if let Some(end) = pattern[i + 3..].find('>') {
                    let name = &pattern[i + 3..i + 3 + end];
                    if name.contains('-') {
                        notes.push("平衡组 (?<a-b>)：PCRE2 不支持，须人工改写");
                    }
                }
            } else if bytes[i + 2] == b'<'
                && i + 3 < bytes.len()
                && (bytes[i + 3] == b'=' || bytes[i + 3] == b'!')
            {
                // 变长后顾：PCRE2 有长度上限，.NET 无限制。
                let start = i + 4;
                let mut depth = 1;
                let mut j = start;
                let mut quantified = false;
                while j < bytes.len() && depth > 0 {
                    match bytes[j] {
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        b'*' | b'+' | b'{' if depth == 1 => quantified = true,
                        _ => {}
                    }
                    j += 1;
                }
                if quantified {
                    notes.push("变长后顾断言：.NET 无长度限制，PCRE2 有上限，须预览确认");
                }
            }
        }
        i += 1;
    }
    notes.sort_unstable();
    notes.dedup();
    notes
}

fn unmapped_note(key: &str) -> &'static str {
    match key {
        "splitmode" => "分章策略（0/1/2 语义未核实，需行为差分）",
        "simple_reg_p1" | "simple_reg_p2" | "simple_reg_p3" => {
            "简单分章参数，可人工组合为我方分章正则"
        }
        "outputfolder" => "Windows 输出目录，本项目由 --directory/桌面导出面板指定",
        "font_customized" => "自定义字体路径，本项目须显式选择字体文件（--embed-font/桌面）",
        "indent" => "语义未核实（疑似样式缩进），不映射",
        "mobistrip" | "mobisync" | "mobiformat" => "MOBI 后处理由 Calibre 转换承担，语义未核实",
        "forceemptychapter" => "强制空章语义未核实，不映射",
        "tempdir" => "临时目录，本项目自行管理",
        _ => "语义未核实，不映射",
    }
}

/// 显式映射：只取语义已确认的选项；其余原样列入 unmapped 并附原因。
pub fn map_config(cfg: &EasyPubConfig) -> EasyPubMapping {
    let mut m = EasyPubMapping {
        plan: Plan::default(),
        style: StyleOptions::default(),
        mapped_keys: Vec::new(),
        split_candidates: Vec::new(),
        warnings: Vec::new(),
        unmapped: Vec::new(),
    };
    // removeblankline=1 → 正文段间 0 空行（近似语义；0=保留与默认一致）。
    match cfg.recent.get("removeblankline").map(String::as_str) {
        Some("1") => {
            m.plan.paragraph_blank_lines = Some(0);
            m.mapped_keys.push("removeblankline".into());
            m.warnings.push(
                "removeblankline=1 近似为正文段间 0 空行；标题周围与手工切点不受影响（语义近似，需差分确认）".into(),
            );
        }
        Some("0") | None => {}
        Some(_) => m.unmapped.push((
            "removeblankline".into(),
            cfg.recent["removeblankline"].clone(),
        )),
    }
    // addspace=1 + addspacecount → 全角空格段首缩进（近似字符集）。
    match cfg.recent.get("addspace").map(String::as_str) {
        Some("1") => {
            let raw = cfg.recent.get("addspacecount").map(String::as_str);
            let count = raw.and_then(|v| v.trim().parse::<usize>().ok());
            let n = count.unwrap_or(2);
            if raw.is_some() && count.is_none() {
                m.warnings.push(format!(
                    "addspacecount 非数字（{}），按默认 2 处理",
                    raw.unwrap_or("")
                ));
            }
            let clamped = n.clamp(1, 8);
            if clamped != n {
                m.warnings
                    .push(format!("addspacecount={n} 超出 1–8，按 {clamped} 处理"));
            }
            m.plan.indent = Some("　".repeat(clamped));
            m.mapped_keys.push("addspace".into());
            if raw.is_some() {
                m.mapped_keys.push("addspacecount".into());
            }
            m.warnings
                .push("addspace 近似为全角空格段首缩进（EasyPub 实际缩进字符需差分确认）".into());
        }
        Some("0") | None => {}
        Some(_) => m
            .unmapped
            .push(("addspace".into(), cfg.recent["addspace"].clone())),
    }
    // lineheight / fontsize → 样式百分比（与桌面自定义样式同一钳制范围）。
    for (key, lo, hi) in [("lineheight", 100u32, 400u32), ("fontsize", 50, 400)] {
        let Some(v) = cfg.recent.get(key) else {
            continue;
        };
        match v.trim().parse::<u32>() {
            Ok(n) => {
                let c = n.clamp(lo, hi);
                if c != n {
                    m.warnings
                        .push(format!("{key}={n} 超出 {lo}–{hi}，按 {c} 处理"));
                }
                if key == "lineheight" {
                    m.style.line_height_percent = c;
                } else {
                    m.style.font_size_percent = c;
                }
                m.mapped_keys.push(key.into());
            }
            Err(_) => {
                m.warnings.push(format!("{key} 非数字（{v:?}），不映射"));
                m.unmapped.push((key.into(), v.clone()));
            }
        }
    }
    // 其余 recent/advanced 选项原样保留并附原因。
    let handled = [
        "removeblankline",
        "addspace",
        "addspacecount",
        "lineheight",
        "fontsize",
    ];
    for (k, v) in &cfg.recent {
        if handled.contains(&k.as_str()) || m.mapped(k) {
            continue;
        }
        m.unmapped.push((k.clone(), v.clone()));
        let note = unmapped_note(k);
        if k == "font_customized" && !v.trim().is_empty() {
            m.warnings.push(format!(
                "EasyPub 自定义字体路径 {v}；本项目须显式选择字体文件后嵌入"
            ));
        }
        if note != "语义未核实，不映射" {
            m.warnings.push(format!("{k}：{note}"));
        }
    }
    for (k, v) in &cfg.advanced {
        m.unmapped.push((k.clone(), v.clone()));
        let note = unmapped_note(k);
        if note != "语义未核实，不映射" {
            m.warnings.push(format!("{k}：{note}"));
        }
    }
    // 分章正则：试编译暴露方言错误，不应用。
    for (source, list) in [
        ("FullReg", &cfg.full_reg),
        ("AdditionalReg", &cfg.additional_reg),
    ] {
        for p in list {
            let compile_error = Rule::highlight(format!("EasyPub {source}"), p.clone())
                .compile()
                .err()
                .map(|e| e.to_string());
            m.split_candidates.push(SplitCandidate {
                source,
                pattern: p.clone(),
                compile_error,
                dialect_notes: dotnet_notes(p),
            });
        }
    }
    if !m.split_candidates.is_empty() {
        m.warnings.push(
            "分章正则为 .NET 方言：锚点、\\s 与多行语义与本引擎不同；即使编译通过也须预览确认后使用，本映射不自动应用".into(),
        );
    }
    m
}

/// 人类可读映射报告（明确标注未自动应用）。
pub fn mapping_report(m: &EasyPubMapping) -> String {
    use std::fmt::Write;
    let mut s = String::from("EasyPub 显式映射（建议，未自动应用到正文/分章）\n");
    let _ = writeln!(s, "已映射 {} 项：", m.mapped_keys.len());
    for k in &m.mapped_keys {
        let target = match k.as_str() {
            "addspace" | "addspacecount" => {
                format!("正文缩进 {:?}", m.plan.indent.as_deref().unwrap_or(""))
            }
            "removeblankline" => "正文段间空行 0".to_owned(),
            "lineheight" => format!("行高 {}%", m.style.line_height_percent),
            "fontsize" => format!("字号 {}%", m.style.font_size_percent),
            _ => k.clone(),
        };
        let _ = writeln!(s, "  {k} → {target}");
    }
    let _ = writeln!(
        s,
        "分章正则候选 {} 条（不应用）：",
        m.split_candidates.len()
    );
    for c in &m.split_candidates {
        let status = match &c.compile_error {
            None => "编译通过（语义未验证）".to_owned(),
            Some(e) => format!("编译失败：{e}"),
        };
        let _ = writeln!(s, "  [{}] {} → {status}", c.source, c.pattern);
        for n in &c.dialect_notes {
            let _ = writeln!(s, "    方言提示：{n}");
        }
    }
    let _ = writeln!(s, "警告 {} 条：", m.warnings.len());
    for w in &m.warnings {
        let _ = writeln!(s, "  {w}");
    }
    let _ = writeln!(s, "未映射 {} 项：", m.unmapped.len());
    for (k, v) in &m.unmapped {
        let _ = writeln!(s, "  {k} = {v}（{}）", unmapped_note(k));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::legacy_import::easypub::parse_config;

    const CONFIG: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<EasyPubConfig>
  <MyRegExp>
    <AdditionalReg><data>^\\s*(简介|序言)</data></AdditionalReg>
    <FullReg>
      <data>^\\s*第[0-9]+章</data>
      <data>^(?&lt;a-b&gt;甲)[^乙]*乙</data>
    </FullReg>
  </MyRegExp>
  <RecentOptions>
    <splitmode>0</splitmode>
    <lineheight>125</lineheight>
    <fontsize>120</fontsize>
    <removeblankline>1</removeblankline>
    <addspace>1</addspace>
    <addspacecount>2</addspacecount>
    <outputfolder>D:\\Download</outputfolder>
  </RecentOptions>
  <AdvancedOptions><mobistrip>1</mobistrip></AdvancedOptions>
</EasyPubConfig>";

    #[test]
    fn maps_known_options_and_keeps_rest() {
        let cfg = parse_config(CONFIG).unwrap();
        let m = map_config(&cfg);
        assert_eq!(m.plan.indent.as_deref(), Some("　　"));
        assert_eq!(m.plan.paragraph_blank_lines, Some(0));
        assert_eq!(m.style.line_height_percent, 125);
        assert_eq!(m.style.font_size_percent, 120);
        // 未映射项不进入建议方案。
        assert!(!m.plan.compact_han && !m.plan.restore_mask);
        for k in [
            "addspace",
            "addspacecount",
            "removeblankline",
            "lineheight",
            "fontsize",
        ] {
            assert!(m.mapped_keys.iter().any(|x| x == k), "{k}");
        }
        assert!(m.unmapped.iter().any(|(k, _)| k == "splitmode"));
        assert!(m.unmapped.iter().any(|(k, _)| k == "outputfolder"));
        assert!(m.unmapped.iter().any(|(k, _)| k == "mobistrip"));
        assert!(m.warnings.iter().any(|w| w.contains(".NET 方言")));
        // 分章候选只试编译，不应用。
        assert_eq!(m.split_candidates.len(), 3);
        assert!(m.split_candidates[0].compile_error.is_none());
        assert_eq!(m.split_candidates[0].source, "FullReg");
        assert_eq!(m.split_candidates[2].source, "AdditionalReg");
        // 平衡组被检出且编译失败（PCRE2 不支持）。
        let cond = &m.split_candidates[1];
        assert!(cond.dialect_notes.iter().any(|n| n.contains("平衡组")));
        assert!(cond.compile_error.is_some());
    }

    #[test]
    fn clamps_and_rejects_bad_numbers() {
        let xml = "<EasyPubConfig><RecentOptions>\
            <lineheight>999</lineheight><fontsize>abc</fontsize>\
            <addspace>1</addspace><addspacecount>99</addspacecount>\
            </RecentOptions></EasyPubConfig>";
        let m = map_config(&parse_config(xml).unwrap());
        assert_eq!(m.style.line_height_percent, 400);
        assert_eq!(m.plan.indent.as_deref(), Some("　".repeat(8).as_str()));
        assert!(!m.mapped_keys.iter().any(|k| k == "fontsize"));
        assert!(m.unmapped.iter().any(|(k, _)| k == "fontsize"));
        assert!(m.warnings.iter().any(|w| w.contains("999")));
        assert!(m.warnings.iter().any(|w| w.contains("99")));
    }

    #[test]
    fn empty_config_maps_nothing() {
        let m = map_config(&parse_config("<EasyPubConfig/>").unwrap());
        assert_eq!(m.plan, Plan::default());
        assert_eq!(m.style, StyleOptions::default());
        assert!(m.mapped_keys.is_empty());
        assert!(m.split_candidates.is_empty());
        assert!(m.unmapped.is_empty());
        assert_eq!(m.style_overrides(), (None, None));
    }

    #[test]
    fn apply_only_overrides_mapped_items() {
        let m = map_config(&parse_config(CONFIG).unwrap());
        let mut plan = Plan {
            indent: Some("\t".into()),
            paragraph_blank_lines: Some(2),
            compact_han: true,
            ..Plan::default()
        };
        m.apply_to_plan(&mut plan);
        assert_eq!(plan.indent.as_deref(), Some("　　"));
        assert_eq!(plan.paragraph_blank_lines, Some(0));
        assert!(plan.compact_han);
        // 仅行高映射时，排版项不动。
        let only = map_config(
            &parse_config("<EasyPubConfig><RecentOptions><lineheight>150</lineheight></RecentOptions></EasyPubConfig>")
                .unwrap(),
        );
        let mut keep = plan.clone();
        only.apply_to_plan(&mut keep);
        assert_eq!(keep, plan);
        assert_eq!(only.style_overrides(), (Some(150), None));
    }

    #[test]
    fn dialect_notes_detect_balancing_and_lookbehind() {
        let n = dotnet_notes(r"(?<a-b>x)(?(a)y)");
        assert!(n.iter().any(|s| s.contains("平衡组")));
        assert!(n.iter().any(|s| s.contains("条件表达式")));
        let n = dotnet_notes(r"(?<=甲{2,})乙");
        assert!(n.iter().any(|s| s.contains("变长后顾")));
        let n = dotnet_notes(r"(?<=甲)乙");
        assert!(!n.iter().any(|s| s.contains("变长后顾")));
        let n = dotnet_notes(r"^\s*第[0-9]+章");
        assert!(n.iter().any(|s| s.contains("\\s")));
    }

    #[test]
    fn report_marks_not_applied() {
        let m = map_config(&parse_config(CONFIG).unwrap());
        let r = mapping_report(&m);
        assert!(r.contains("未自动应用"));
        assert!(r.contains("lineheight → 行高 125%"));
        assert!(r.contains("编译失败"));
        assert!(r.contains("splitmode"));
    }
}
