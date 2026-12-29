//! 自检固定预设编译和半自定义模板的字面实例化；逐条功能样本见 preset 单测。
//!
//! 用法：`cargo run -p novel-genius-core --example preset_check`

use std::process::ExitCode;

use novel_genius_core::preset::{
    all_presets, catalog_entries, BuiltInPreset, PairStatus, VerdictClass,
};

fn check(p: &BuiltInPreset) -> Result<(), Box<dyn std::error::Error>> {
    if !p.is_template() {
        p.try_to_rule()?.compile()?;
        return Ok(());
    }
    let (args, hit, miss): (&[&str], &str, &str) = match p.id {
        26 => (&["[更新]", "(完)"], "[更新]今日(完)\n\n", "更新今日完\n\n"),
        51 => (&["甲", "乙"], "甲行\n", "甲乙行\n"),
        _ => (&["[更新]"], "[更新]今日(完)\n\n", "更新今日完\n\n"),
    };
    let rule = p.instantiate(args)?.compile()?;
    if !rule.is_match(hit)? || rule.is_match(miss)? {
        return Err("字面参数样本不符".into());
    }
    Ok(())
}

fn main() -> ExitCode {
    let ps = all_presets();
    let templates = ps.iter().filter(|p| p.is_template()).count();
    let mut failures = 0;
    for p in &ps {
        if let Err(e) = check(p) {
            failures += 1;
            eprintln!("#{} {}: {e}", p.id, p.name);
        }
    }
    println!(
        "内置预设（帮助文档 2–32 + 核实补全 33–51）: {} 条，固定规则编译 {} 条，模板字面实例化 {templates} 条，失败 {failures} 条",
        ps.len(),
        ps.len() - templates
    );
    let c = catalog_entries();
    let help = c.iter().filter(|e| e.status == PairStatus::HelpDoc).count();
    let pend = c.len() - help;
    let covered = c
        .iter()
        .filter(|e| e.verdict.class == VerdictClass::Covered)
        .count();
    let implemented = c
        .iter()
        .filter(|e| e.verdict.class == VerdictClass::Implemented)
        .count();
    let deferred = c
        .iter()
        .filter(|e| e.verdict.class == VerdictClass::Deferred)
        .count();
    println!(
        "下拉候选名: {} 条（帮助文档同名 {help} / 待关联 {pend}）；核实结论：等价覆盖 {covered} / 新增实现 {implemented} / 暂缓 {deferred}。非逐字配对。",
        c.len()
    );
    if failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
