//! 仅用自造文本；不调用 Calibre，不在断言失败时打印书籍或归档内容。
use novel_genius_core::{automation::Plan, epub, heading::NumberStyle, model::OwnedBook};
use std::{
    fs,
    io::Cursor,
    path::Path,
    process::{Command, Output},
};

fn command(src: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ng-book"));
    cmd.arg(src);
    cmd
}

fn check_report(output: &Output) -> &str {
    for stream in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(stream);
        assert!(!text.contains("私有正文") && !text.contains("私有标题"));
    }
    std::str::from_utf8(&output.stdout).unwrap()
}

#[test]
fn export_matches_direct_plan_and_preserves_custom_boundaries_without_a_plan_too() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    let json = tmp.path().join("整理 方案.json");
    // 半角章号是正文；整理后的首标题也不再匹配自定义切点。两种重切都会出错。
    let text = "第００１章：私有标题\n私有正文 甲 #28783;  \n第9章\n@终点\n甲 乙  ";
    let pattern = "^(@|第[０-９]+章)";
    fs::write(&src, text).unwrap();
    let plan = Plan {
        numbers: Some(NumberStyle::Arabic),
        blank_lines: Some(1),
        ..Plan::standard()
    };
    fs::write(&json, serde_json::to_vec(&plan).unwrap()).unwrap();
    let mut book = OwnedBook::from_text(text, "书名", Some("笔名"), Some(pattern)).unwrap();
    assert_eq!(book.chapters.len(), 2);
    assert!(book.to_text() == text);
    for with_plan in [false, true] {
        let dir = tmp.path().join(if with_plan { "整理" } else { "原样" });
        let mut cmd = command(&src);
        cmd.arg(&dir)
            .args(["--heading", pattern, "--title", "书名", "--author", "笔名"]);
        if with_plan {
            cmd.arg("--plan").arg(&json);
            assert_eq!(plan.apply(&mut book).unwrap(), 2);
        }
        let result = cmd.args(["--format", "epub"]).output().unwrap();
        assert!(result.status.success());
        assert!(check_report(&result).contains("识别标题 2"));
        let mut expected = Vec::new();
        epub::write_epub2(Cursor::new(&mut expected), &book.as_book()).unwrap();
        assert!(fs::read(dir.join("book.epub")).unwrap() == expected);
        assert!(fs::read_to_string(&src).unwrap() == text);
    }
}

#[test]
fn check_only_summarizes_original_and_normalized_issues_without_publishing() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    let dir = tmp.path().join("不应创建");
    let json = tmp.path().join("方案.json");
    let text = "第1章：私有标题\n私有正文\n第4章\n第3章\n第3章\n末行";
    fs::write(&src, text).unwrap();
    fs::write(&json, r#"{"numbers":"Arabic"}"#).unwrap();
    let result = command(&src)
        .arg(&dir)
        .args(["--check-only", "--plan"])
        .arg(&json)
        .args(["--format", "all", "--converter"])
        .arg(tmp.path().join("不存在的转换器"))
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(!dir.exists());
    let (before, after) = check_report(&result).split_once("归一化后").unwrap();
    for item in [
        "归一化前",
        "标题不规范 1",
        "重号 1",
        "倒序 1",
        "缺号区间 1",
        "重复标题 1",
        "空章 2",
    ] {
        assert!(before.contains(item), "缺少统计：{item}");
    }
    assert!(!after.contains("标题不规范"));
    assert!(after.contains("变更 1 章"));
    assert!(fs::read_to_string(&src).unwrap() == text);

    let result = command(&src).arg("--check-only").output().unwrap();
    assert!(result.status.success());
    let report = check_report(&result);
    assert_eq!(report.matches("标题不规范 1").count(), 2);
    assert!(report.contains("变更 0 章"));
}

#[test]
fn missing_malformed_or_invalid_plan_never_creates_output() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("输入.txt");
    let json = tmp.path().join("方案.json");
    let dir = tmp.path().join("不应创建");
    fs::write(&src, "第一章 私有标题\n私有正文").unwrap();
    for content in [
        None,
        Some("{"),
        Some(r#"{"未知字段":true}"#),
        Some(r#"{"blank_lines":17}"#),
    ] {
        if let Some(content) = content {
            fs::write(&json, content).unwrap();
        }
        let result = command(&src)
            .arg(&dir)
            .args(["--format", "epub", "--plan"])
            .arg(&json)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(!dir.exists());
        check_report(&result);
    }
}
