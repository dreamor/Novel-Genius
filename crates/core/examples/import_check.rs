//! 只读检查：cargo run -p novel-genius-core --example import_check -- <custreg.txt> [remove.txt]
use novel_genius_core::legacy_import::{parse_custreg, parse_remove};
use novel_genius_core::rules::Mode;
use novel_genius_core::text::decode_strict;
use std::{env, fs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let path = args
        .next()
        .ok_or("用法: import_check <custreg.txt> [remove.txt]")?;
    let (text, enc) = decode_strict(&fs::read(path)?)?;
    let rules = parse_custreg(&text)?;
    let mut failures = 0;
    for rule in &rules {
        if let Err(e) = rule.compile() {
            eprintln!("{e}");
            failures += 1;
        }
    }
    let empty = rules.iter().filter(|r| r.mode == Mode::Delete).count();
    println!(
        "custreg: {enc:?}，{} 条，空替换 {empty} 条（执行会删除），编译失败 {failures} 条",
        rules.len()
    );
    if let Some(path) = args.next() {
        let (text, _) = decode_strict(&fs::read(path)?)?;
        let terms = parse_remove(&text);
        let single = terms.iter().filter(|s| s.chars().count() == 1).count();
        let spaces = terms.iter().filter(|s| s.trim() != s.as_str()).count();
        println!(
            "remove: {} 条，{spaces} 条带首尾空白，{single} 条单字符；请先预览，本命令未执行删除。",
            terms.len()
        );
    }
    if failures > 0 {
        return Err("部分规则无法编译".into());
    }
    Ok(())
}
