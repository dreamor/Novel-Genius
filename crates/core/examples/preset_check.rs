//! 自检固定预设编译和半自定义模板的字面实例化；逐条功能样本见 preset 单测。
//!
//! 用法：`cargo run -p novel-genius-core --example preset_check`

use std::process::ExitCode;

use novel_genius_core::preset::{builtin_presets, catalog_entries, BuiltInPreset, PairStatus};

fn check(p: &BuiltInPreset) -> Result<(), Box<dyn std::error::Error>> {
    if !p.is_template() {
        p.try_to_rule()?.compile()?;
        return Ok(());
    }
    let args: &[&str] = if p.id == 26 {
        &["[更新]", "(完)"]
    } else {
        &["[更新]"]
    };
    let rule = p.instantiate(args)?.compile()?;
    if !rule.is_match("[更新]今日(完)\n\n")? || rule.is_match("更新今日完\n\n")? {
        return Err("字面参数样本不符".into());
    }
    Ok(())
}

fn main() -> ExitCode {
    let ps = builtin_presets();
    let templates = ps.iter().filter(|p| p.is_template()).count();
    let mut failures = 0;
    for p in ps {
        if let Err(e) = check(p) {
            failures += 1;
            eprintln!("#{} {}: {e}", p.id, p.name);
        }
    }
    println!(
        "内置预设（帮助文档）: {} 条，固定规则编译 {} 条，模板字面实例化 {templates} 条，失败 {failures} 条",
        ps.len(),
        ps.len() - templates
    );
    let c = catalog_entries();
    let help = c.iter().filter(|e| e.status == PairStatus::HelpDoc).count();
    let pend = c.len() - help;
    println!(
        "下拉候选名: {} 条（帮助文档同名 {help} / 待关联 {pend}），非完整清单，未完成名称、正则与替换的配对。",
        c.len()
    );
    if failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
