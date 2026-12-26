//! `cargo run -p novel-genius-core --example clean_demo -- [custreg.txt [remove.txt]] [--apply]`
//! 只读配置，清洗对象始终是内联样本。外部配置默认只预览，--apply 也只在内存中应用。

use novel_genius_core::diff::{diff_lines, stat, UndoStack};
use novel_genius_core::legacy_import::{parse_custreg, parse_remove};
use novel_genius_core::preset::builtin_presets;
use novel_genius_core::rules::{LiteralRemover, Pipeline, Rule};
use novel_genius_core::text::decode_strict;

const DIRTY: &str =
    "他说：“今天\n天气不错。”\n\n第一章 归乡\n正文 内容\nuu看书.uukanshu\n第二章 进城\n";

fn config(path: &std::ffi::OsStr) -> novel_genius_core::Result<String> {
    let (text, _) = decode_strict(&std::fs::read(path)?)?;
    Ok(text)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut paths = Vec::new();
    let mut apply = false;
    for arg in std::env::args_os().skip(1) {
        if arg == "--apply" && !apply {
            apply = true;
        } else if arg.to_string_lossy().starts_with('-') || paths.len() == 2 {
            return Err("用法: clean_demo [custreg.txt [remove.txt]] [--apply]".into());
        } else {
            paths.push(arg);
        }
    }

    let rules = if let Some(path) = paths.first() {
        parse_custreg(&config(path)?)?
    } else {
        let mut rules: Vec<_> = builtin_presets()
            .iter()
            .filter(|p| p.id == 29 || p.id == 19)
            .map(|p| p.to_rule())
            .collect();
        rules.push(Rule::replace(
            "缺章字",
            r"(第[一二三四五六七八九十]+)([ \t]+)(?!章)",
            "$1章$2",
        ));
        rules.push(Rule::replace(
            "引号双行合并",
            r"(“[^”“\n]+)\n([^”“\n]+”)",
            "$1$2",
        ));
        rules
    };
    let literals = if let Some(path) = paths.get(1) {
        parse_remove(&config(path)?)
    } else if paths.is_empty() {
        vec!["uu看书.uukanshu".to_owned()]
    } else {
        Vec::new()
    };
    let mut pipe = Pipeline::new().with_literal(LiteralRemover::new(&literals));
    for rule in rules {
        pipe = pipe.push(rule.compile()?);
    }

    let preview = pipe.preview(DIRTY)?;
    println!("=== 样本 ===\n{DIRTY}=== 预览 ===\n{}", preview.text());
    println!("=== 先字面删除，再扫描正则；字节坐标相对各阶段输入 ===");
    for (i, c) in preview.candidates().iter().enumerate() {
        let risks: Vec<_> = [
            c.risks.single_char.then_some("单字"),
            c.risks.high_frequency.then_some("高频"),
            c.risks.empty_replacement.then_some("空替换"),
            c.risks.zero_width.then_some("零宽"),
        ]
        .into_iter()
        .flatten()
        .collect();
        let decision = match c.conflict_with {
            Some(winner) => format!("冲突，保留 #{winner}"),
            None => "拟应用".to_owned(),
        };
        println!(
            "#{i} {:?} 命中 {} 次，{:?}，{decision}，风险：{:?}",
            c.source, c.hits, c.edit, risks
        );
    }
    println!(
        "{:?}，{:?}",
        preview.stats(),
        stat(&diff_lines(DIRTY, preview.text()))
    );
    if !paths.is_empty() && !apply {
        println!("仅预览。核对删除及替换风险后，可加 --apply 在内存中应用到样本。");
        return Ok(());
    }

    let mut stack = UndoStack::new();
    let applied = preview.confirm_apply(DIRTY, &mut stack)?;
    assert_eq!(applied, preview.text());
    if let Some(undone) = stack.undo(&applied) {
        let undone = undone?;
        assert_eq!(undone, DIRTY);
        assert_eq!(stack.redo(&undone).expect("可重做")?, applied);
        println!("内存应用 → 单次撤销 → 重做：OK");
    } else {
        println!("没有编辑，无需撤销。");
    }
    Ok(())
}
