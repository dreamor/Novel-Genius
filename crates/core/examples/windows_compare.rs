//! 为 Windows txtFormat 生成独立实验，或将本地实测文件与本版本输出进行字节和文本对照。
use novel_genius_core::{
    legacy_import::{parse_custreg, parse_remove},
    rules::LiteralRemover,
    text::{
        decode_strict_with_meta, detect_newline, encode, normalize_to_lf, restore_newline,
        Encoding, EncodingMeta, Newline,
    },
};
use std::{env, fs, path::Path};

const SOURCE: &str = include_str!("../tests/fixtures/txtformat/input.txt");
const RULES: &str = include_str!("../tests/fixtures/txtformat/custreg.txt");
const TERMS: &str = include_str!("../tests/fixtures/txtformat/remove.txt");
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn windows_bytes(text: &str) -> Result<Vec<u8>> {
    Ok(encode(
        &restore_newline(&normalize_to_lf(text), Newline::CrLf),
        EncodingMeta {
            encoding: Encoding::Gb18030,
            has_bom: false,
        },
    )?)
}

/// 单条规则单独从源文开始，避免上一项修改影响下一项。
fn cases() -> Result<Vec<(String, String, usize)>> {
    let source = normalize_to_lf(SOURCE);
    let mut cases = Vec::new();
    for (n, rule) in parse_custreg(RULES)?.iter().enumerate() {
        let id = format!("r{:02}", n + 1);
        if rule.name.split_whitespace().next() != Some(&id) {
            return Err("样本规则编号与顺序不符".into());
        }
        let compiled = rule.compile()?;
        let count = compiled.find_ranges(&source)?.len();
        cases.push((id, compiled.apply(&source)?, count));
    }
    let remover = LiteralRemover::new(&parse_remove(TERMS));
    cases.push((
        "remove".into(),
        remover.remove_all(&source),
        remover.count(&source),
    ));
    Ok(cases)
}

fn prepare(root: &Path) -> Result<()> {
    let outputs = cases()?;
    if let Some(parent) = root.parent() {
        fs::create_dir_all(parent)?;
    }
    // 不覆盖之前的实验或用户保存的结果。
    fs::create_dir(root).map_err(|e| format!("不能新建 {}，请使用新目录：{e}", root.display()))?;
    for sub in ["input", "expected", "actual"] {
        fs::create_dir(root.join(sub))?;
    }
    for (file, text) in [
        ("input.txt", SOURCE),
        ("custreg.txt", RULES),
        ("remove.txt", TERMS),
    ] {
        fs::write(root.join("input").join(file), windows_bytes(text)?)?;
    }
    for (id, output, hits) in outputs {
        fs::write(
            root.join("expected").join(format!("{id}.txt")),
            windows_bytes(&output)?,
        )?;
        println!("{id}: {hits} 处命中");
    }
    println!(
        "{} 已准备。expected 是本项目输出，不是 Windows 实测；将老工具输出放在 actual/。",
        root.display()
    );
    Ok(())
}

fn compare(expected: &[u8], actual: &[u8]) -> Result<String> {
    let (actual_text, meta) = decode_strict_with_meta(actual)?;
    let nl = detect_newline(&actual_text);
    let description = format!("{:?}, BOM={}, {nl:?}", meta.encoding, meta.has_bom);
    if expected == actual {
        return Ok(description);
    }
    let old = normalize_to_lf(&decode_strict_with_meta(expected)?.0);
    let new = normalize_to_lf(&actual_text);
    if old == new {
        return Err(format!("正文一致，编码/BOM/换行或字节不同（{description}）").into());
    }
    let same = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let (mut line, mut column) = (1, 1);
    for ch in old.chars().take(same) {
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    Err(format!(
        "首处差异 {line}:{column}，本项目 {:?}，实测 {:?}（{description}）",
        old.chars().nth(same),
        new.chars().nth(same)
    )
    .into())
}

fn check(root: &Path) -> Result<()> {
    let mut failed = 0;
    for (id, output, _) in cases()? {
        let name = format!("{id}.txt");
        let expected = windows_bytes(&output)?;
        if fs::read(root.join("expected").join(&name))? != expected {
            return Err(format!("{id}: expected 已变更或版本过期，请换新目录重新生成").into());
        }
        let actual = root.join("actual").join(&name);
        match fs::read(actual)
            .map_err(Into::into)
            .and_then(|bytes| compare(&expected, &bytes))
        {
            Ok(info) => println!("{id}: 完全一致（{info}）"),
            Err(e) => {
                failed += 1;
                eprintln!("{id}: {e}");
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} 项未通过或未提供 Windows 输出").into());
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mode = args.next();
    let root = args.next().unwrap_or_else(|| "reference/windows".into());
    match (mode.as_deref().and_then(|s| s.to_str()), args.next()) {
        (Some("prepare"), None) => prepare(Path::new(&root)),
        (Some("check"), None) => check(Path::new(&root)),
        _ => Err("用法：windows_compare prepare|check [目录]".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_cases_cover_expected_hits() {
        let cases = cases().unwrap();
        assert_eq!(
            cases.iter().map(|c| c.2).collect::<Vec<_>>(),
            [2, 1, 2, 1, 1, 1, 2, 5, 6]
        );
        assert_eq!(cases[3].1, cases[4].1);
        assert!(cases[3].1.contains("别忘了那盏灯还在岸边。"));
        for (_, out, _) in cases {
            let encoded = windows_bytes(&out).unwrap();
            assert_eq!(
                normalize_to_lf(&decode_strict_with_meta(&encoded).unwrap().0),
                out
            );
        }
    }
    #[test]
    fn distinguishes_missing_content_from_byte_differences() {
        let expected = windows_bytes("甲\n乙").unwrap();
        assert!(compare(&expected, &expected).is_ok());
        assert!(compare(&expected, "甲\n乙".as_bytes())
            .unwrap_err()
            .to_string()
            .contains("正文一致"));
        assert!(compare(&expected, "甲\n丙".as_bytes())
            .unwrap_err()
            .to_string()
            .contains("2:1"));
    }
}
