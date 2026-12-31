//! CLI 旗标解析与执行链集成测试：--split-mode 矩阵、--encoding utf16、
//! --reset-volume 组合、--rules JSON、--audit 报告、--embed-font 端到端、
//! 输出目录冲突变体与管道 SIGPIPE 语义。仅自造文本；除标注外不调用 Calibre。
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn command(src: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ng-book"));
    cmd.arg(src);
    cmd
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn write_txt(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, text).unwrap();
    p
}

fn report_json(out: &Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(out.join("report.json")).unwrap()).unwrap()
}

/// 管道消费方提前关闭后不得 panic（退出码 101）。恢复 SIGPIPE 默认语义后，
/// 输出未写完即被关闭时进程以信号 13 终止（shell 显示 141）；输出已全部写入
/// 管道缓冲时正常退出 0。两种都合法，唯独不允许 Rust panic。
#[test]
#[cfg(unix)]
fn piped_stdout_closed_early_never_panics() {
    use std::process::Stdio;
    let tmp = tempfile::tempdir().unwrap();
    let src = write_txt(tmp.path(), "管道.txt", "第1章 甲\n　　正文。\n");
    let out = tmp.path().join("管道输出");
    let mut child = command(&src)
        .arg(&out)
        .args(["--format", "epub"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // 子进程启动远慢于这里，读端在第一行 println! 前已关闭。
    drop(child.stdout.take());
    let status = child.wait().unwrap();
    if status.code().is_none() {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(13), "非 SIGPIPE 信号终止：{status:?}");
    } else {
        assert_ne!(status.code(), Some(101), "管道断裂被当成 panic：{status:?}");
    }
}

/// --split-mode 四个合法值行为可区分且逐字保留；非法值与缺 --split-length 报错。
#[test]
fn split_mode_matrix_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    // 单物理行、无空行：行/段落边界切不开，句子与严格模式可以。
    let text = "第1章 一句话。第二句。第三句。第四句。第五句。\n";
    let src = write_txt(tmp.path(), "均分.txt", text);

    let chapters = |mode: &str| -> serde_json::Value {
        let out = tmp.path().join(format!("均分-{mode}"));
        let output = command(&src)
            .arg(&out)
            .args([
                "--format",
                "epub",
                "--split-length",
                "8",
                "--split-mode",
                mode,
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "{mode} 失败：{}", stderr(&output));
        let txt = fs::read_to_string(out.join("book.txt")).unwrap();
        assert_eq!(txt, text, "{mode} 未逐字保留");
        report_json(&out)["processing"]["after"]["chapters"].clone()
    };
    let lines = chapters("lines");
    let paragraphs = chapters("paragraphs");
    let sentences = chapters("sentences");
    let strict = chapters("strict");
    assert_eq!(lines.as_u64(), Some(1), "单行输入行边界不应切分：{lines}");
    assert_eq!(
        paragraphs.as_u64(),
        Some(1),
        "单段输入段落边界不应切分：{paragraphs}"
    );
    assert!(
        sentences.as_u64().unwrap_or(0) >= 3,
        "句子边界应切出多章：{sentences}"
    );
    assert!(
        strict.as_u64().unwrap_or(0) >= 3,
        "严格字数应硬切多章：{strict}"
    );

    // 非法值 → 用法报错；缺 --split-length → 明确错误。
    let out = tmp.path().join("均分-坏");
    let bad = command(&src)
        .arg(&out)
        .args([
            "--format",
            "epub",
            "--split-length",
            "8",
            "--split-mode",
            "bogus",
        ])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let no_len = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--split-mode", "sentences"])
        .output()
        .unwrap();
    assert!(!no_len.status.success());
    assert!(
        stderr(&no_len).contains("--split-mode 须配合 --split-length"),
        "缺 --split-length 的错误说明：{}",
        stderr(&no_len)
    );
}

/// --encoding utf16le/utf16be 显式声明读入并按 UTF-8 输出 book.txt。
#[test]
fn utf16_encoding_flags_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let text = "第一章 起\n　　宽字符正文。\n";
    for (name, conv) in [
        ("utf16le", u16::to_le_bytes as fn(u16) -> [u8; 2]),
        ("utf16be", u16::to_be_bytes),
    ] {
        let bytes: Vec<u8> = text.encode_utf16().flat_map(conv).collect();
        let src = tmp.path().join(format!("{name}.txt"));
        fs::write(&src, bytes).unwrap();
        let out = tmp.path().join(format!("输出-{name}"));
        let output = command(&src)
            .arg(&out)
            .args(["--format", "epub", "--encoding", name])
            .output()
            .unwrap();
        assert!(output.status.success(), "{name} 失败：{}", stderr(&output));
        assert_eq!(fs::read_to_string(out.join("book.txt")).unwrap(), text);
    }
    let bad = command(&tmp.path().join("utf16le.txt"))
        .arg(tmp.path().join("输出-坏编码"))
        .args(["--format", "epub", "--encoding", "latin1"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
}

/// --reset-volume 须配合 --renumber；配合时每卷重置编号，全书连续模式不重置。
#[test]
fn reset_volume_requires_renumber_and_resets_per_volume() {
    let tmp = tempfile::tempdir().unwrap();
    let text = "第一章 甲\n正文甲\n第二章 乙\n正文乙\n第一卷 下卷\n第三章 丙\n正文丙\n";
    let src = write_txt(tmp.path(), "分卷.txt", text);

    let alone = command(&src)
        .arg(tmp.path().join("卷-单独"))
        .args(["--format", "epub", "--reset-volume"])
        .output()
        .unwrap();
    assert!(!alone.status.success());
    assert!(
        stderr(&alone).contains("--reset-volume 须配合 --renumber"),
        "缺 --renumber 的错误说明：{}",
        stderr(&alone)
    );

    let per_volume = tmp.path().join("卷-重置");
    let output = command(&src)
        .arg(&per_volume)
        .args(["--format", "epub", "--renumber", "1", "--reset-volume"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let txt = fs::read_to_string(per_volume.join("book.txt")).unwrap();
    // 卷标题保持原文；卷内第一章在卷标题之后重置为第1章。
    assert!(txt.contains("第一卷 下卷\n第1章 丙"), "每卷重置结果：{txt}");

    let continuous = tmp.path().join("卷-连续");
    let output = command(&src)
        .arg(&continuous)
        .args(["--format", "epub", "--renumber", "1"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let txt = fs::read_to_string(continuous.join("book.txt")).unwrap();
    assert!(txt.contains("第一卷 下卷\n第3章 丙"), "全书连续结果：{txt}");
}

/// --rules 按文件内启用标记执行；JSON 无效与文件缺失给出明确错误。
#[test]
fn rules_json_applies_enabled_only_and_reports_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let src = write_txt(
        tmp.path(),
        "规则.txt",
        "第一章 起\n　　他叫李逍，别不替换我。\n",
    );
    let json = r#"{"rules":[
        {"name":"错词","pattern":"李逍","replacement":"李逍遥","enabled":true},
        {"name":"未启用","pattern":"不替换我","replacement":"已替换","enabled":false}
    ]}"#;
    let rules = tmp.path().join("规则库.json");
    fs::write(&rules, json).unwrap();

    let out = tmp.path().join("规则-输出");
    let output = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--rules"])
        .arg(&rules)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let txt = fs::read_to_string(out.join("book.txt")).unwrap();
    assert!(txt.contains("李逍遥"), "启用规则未应用：{txt}");
    assert!(txt.contains("不替换我"), "未启用规则不应应用：{txt}");

    let invalid = tmp.path().join("规则-坏.json");
    fs::write(&invalid, "{\"rules\":}").unwrap();
    let bad = command(&src)
        .arg(tmp.path().join("规则-坏1"))
        .args(["--format", "epub", "--rules"])
        .arg(&invalid)
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(
        stderr(&bad).contains("--rules JSON 无效"),
        "无效 JSON 错误说明：{}",
        stderr(&bad)
    );

    let missing = command(&src)
        .arg(tmp.path().join("规则-坏2"))
        .args(["--format", "epub", "--rules"])
        .arg(tmp.path().join("不存在.json"))
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(
        stderr(&missing).contains("读取 --rules 失败"),
        "缺失文件错误说明：{}",
        stderr(&missing)
    );
}

/// --audit 输出 18 项审计报告；与 --check-only 组合时不写任何文件。
#[test]
fn audit_reports_findings_and_check_only_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let src = write_txt(
        tmp.path(),
        "审核.txt",
        "第一章 起\n　　半角,逗号与\"半角引号\"。\n",
    );

    let out = tmp.path().join("审核-输出");
    let output = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--audit"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("审核 · 半角标点符号："), "审计类别行：{text}");
    assert!(out.join("book.epub").is_file(), "审计不阻断成书");

    // 仅要报告：--check-only 不创建目录、不写任何文件（独立临时目录验证）。
    let check_dir = tempfile::tempdir().unwrap();
    let check_src = write_txt(check_dir.path(), "审核.txt", "第一章 起\n　　半角,逗号。\n");
    let check = command(&check_src)
        .args(["--check-only", "--audit"])
        .output()
        .unwrap();
    assert!(check.status.success(), "{}", stderr(&check));
    assert!(stdout(&check).contains("审核 · "), "check-only 下仍应审计");
    assert_eq!(
        fs::read_dir(check_dir.path()).unwrap().count(),
        1,
        "check-only 只留源 TXT，不写任何文件"
    );
}

/// --embed-font 端到端：真字体子集写入 EPUB 且 report.json 记录 fonts 字段；
/// 垃圾字体明确失败。系统字体缺失的机器打印说明后跳过（同 tests/font.rs）。
#[test]
fn embed_font_e2e_subset_and_report_fonts() {
    const CJK_FONTS: &[&str] = &[
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/Library/Fonts/Arial Unicode.ttf",
    ];
    let Some(font) = CJK_FONTS.iter().find_map(|p| fs::read(p).ok()) else {
        eprintln!("跳过：未找到系统 CJK 字体，候选路径: {CJK_FONTS:?}");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let font_path = tmp.path().join("字体.ttc");
    fs::write(&font_path, &font).unwrap();
    let src = write_txt(tmp.path(), "字体内嵌.txt", "第一章 起\n　　正文用字。\n");

    let out = tmp.path().join("字体-输出");
    let output = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--embed-font"])
        .arg(&font_path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));

    // EPUB 内确有 font.ttf，且是按用字裁剪后的子集（远小于源字体）。
    let epub = fs::read(out.join("book.epub")).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&epub)).unwrap();
    let entry = archive
        .by_name("OEBPS/font.ttf")
        .expect("EPUB 应包含子集字体");
    assert!(entry.size() > 0);
    assert!(
        (entry.size() as usize) < font.len() / 100,
        "子集应远小于源字体：{} vs {}",
        entry.size(),
        font.len()
    );

    // report.json 的 fonts 字段与实际一致。
    let report = report_json(&out);
    assert_eq!(report["fonts"]["embedded"].as_u64(), Some(1));
    assert_eq!(
        report["fonts"]["source_bytes"].as_u64(),
        Some(font.len() as u64)
    );
    let subset_bytes = report["fonts"]["subset_bytes"].as_u64().unwrap();
    assert_eq!(subset_bytes, entry.size() as u64, "子集字节数与 EPUB 一致");
}

/// 垃圾字体明确失败而非静默跳过（不依赖系统字体，跨平台可跑）。
#[test]
fn embed_font_garbage_fails_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let font_path = tmp.path().join("坏字体.bin");
    fs::write(&font_path, b"definitely not a font").unwrap();
    let src = write_txt(tmp.path(), "坏字体书.txt", "第一章 起\n　　正文。\n");
    let out = tmp.path().join("坏字体-输出");
    let output = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--embed-font"])
        .arg(&font_path)
        .output()
        .unwrap();
    assert!(!output.status.success(), "垃圾字体不应成书");
    assert!(
        stderr(&output).contains("字体子集化失败"),
        "错误说明：{}",
        stderr(&output)
    );
}

/// 输出目录冲突变体：路径被文件占用时报错；上级目录缺失时明确拦截（仅自动
/// 创建末级目录，深层父目录须调用方先行创建——预检查口径，避免静默铺路）。
#[test]
fn output_path_conflict_and_missing_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let src = write_txt(tmp.path(), "路径.txt", "第一章 起\n　　正文。\n");

    // 已存在同名文件（非目录）→ 明确报错，不覆盖不崩溃。
    let occupied = tmp.path().join("被占用");
    fs::write(&occupied, "这是一个文件").unwrap();
    let output = command(&src)
        .arg(&occupied)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("输出目录已存在"),
        "冲突错误说明：{}",
        stderr(&output)
    );
    assert_eq!(
        fs::read_to_string(&occupied).unwrap(),
        "这是一个文件",
        "原文件不得被改动"
    );

    // 上级目录不存在 → 制作前检查明确阻断，而非自动递归创建。
    let deep = tmp.path().join("a/b/c/深路径");
    let output = command(&src)
        .arg(&deep)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("上级目录不存在"),
        "上级目录缺失错误说明：{}",
        stderr(&output)
    );
    assert!(!deep.exists(), "不应自动铺出深层目录");

    // 上级目录存在时，仅自动创建末级输出目录。
    let parent = tmp.path().join("已存在父目录");
    fs::create_dir(&parent).unwrap();
    let out = parent.join("末级");
    let output = command(&src)
        .arg(&out)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(out.join("book.epub").is_file());
}

/// book.txt 回读与 report.json 存在性由其他测试覆盖；本文件最后统一确认
/// 无 Calibre 依赖：所有用例均传 --format epub。
#[test]
fn no_calibre_invocation_by_default_flags() {
    let tmp = tempfile::tempdir().unwrap();
    let src = write_txt(tmp.path(), "无转换.txt", "第一章 起\n　　正文。\n");
    let out = tmp.path().join("无转换-输出");
    let output = command(&src)
        .arg(&out)
        .args(["--format", "epub"])
        .env_remove("NOVEL_GENIUS_EBOOK_CONVERT")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(out.join("book.epub").is_file());
    assert!(!out.join("book.mobi").exists());
}
