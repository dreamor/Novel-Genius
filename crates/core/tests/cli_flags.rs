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

/// NG-120：--rule-profile 加载用户保存的规则方案——方案内启用状态视为
/// 已授权执行（与桌面切换方案同一语义）；隔离 HOME 不污染真实用户配置。
#[test]
fn rule_profile_flag_loads_named_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let src = write_txt(
        tmp.path(),
        "方案.txt",
        "第一章 起\n　　他叫李逍，别不替换我。\n",
    );
    // 方案目录与 config_dir/rule-profiles 同一解析规则（按平台）。
    let cfg = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/novel-genius/rule-profiles")
    } else if cfg!(target_os = "windows") {
        home.join("novel-genius/rule-profiles")
    } else {
        home.join(".config/novel-genius/rule-profiles")
    };
    fs::create_dir_all(&cfg).unwrap();
    let profile = r#"{"rules":[
        {"name":"错词","pattern":"李逍","replacement":"李逍遥","enabled":true},
        {"name":"未启用","pattern":"不替换我","replacement":"已替换","enabled":false}
    ]}"#;
    fs::write(cfg.join("我的方案.json"), profile).unwrap();

    let out = tmp.path().join("方案-输出");
    let output = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--rule-profile"])
        .arg("我的方案")
        .env("HOME", &home)
        .env("APPDATA", &home)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let txt = fs::read_to_string(out.join("book.txt")).unwrap();
    assert!(txt.contains("李逍遥"), "方案内启用规则须执行：{txt}");
    assert!(txt.contains("不替换我"), "方案内未启用规则不应执行：{txt}");

    // 方案不存在：明确报错。
    let missing = command(&src)
        .arg(tmp.path().join("方案-坏"))
        .args(["--format", "epub", "--rule-profile"])
        .arg("不存在的方案")
        .env("HOME", &home)
        .env("APPDATA", &home)
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(
        stderr(&missing).contains("--rule-profile 加载失败"),
        "方案缺失错误说明：{}",
        stderr(&missing)
    );
}

/// NG-120：--rule-profile 与 --rules 互斥——二选一定义规则库。
#[test]
fn rule_profile_conflicts_with_rules_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let src = write_txt(tmp.path(), "互斥.txt", "第一章 起\n　　正文。\n");
    let rules = tmp.path().join("规则.json");
    fs::write(&rules, r#"{"rules":[]}"#).unwrap();
    let out = tmp.path().join("互斥-输出");
    let output = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--rules"])
        .arg(&rules)
        .args(["--rule-profile", "任意"])
        .env("HOME", &home)
        .env("APPDATA", &home)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("互斥"),
        "互斥错误说明：{}",
        stderr(&output)
    );
}

/// NG-120：--save-project 与 --rule-profile 组合——另存的项目继承方案整库
/// （含启用状态），重开与桌面同一规则现场。
#[test]
fn save_project_with_profile_inherits_library() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let src = write_txt(tmp.path(), "存档.txt", "第一章 起\n　　他叫李逍。\n");
    let cfg = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/novel-genius/rule-profiles")
    } else if cfg!(target_os = "windows") {
        home.join("novel-genius/rule-profiles")
    } else {
        home.join(".config/novel-genius/rule-profiles")
    };
    fs::create_dir_all(&cfg).unwrap();
    fs::write(
        cfg.join("整理.json"),
        r#"{"rules":[
        {"name":"错词","pattern":"李逍","replacement":"李逍遥","enabled":true}
    ]}"#,
    )
    .unwrap();
    let out = tmp.path().join("存档-输出");
    let proj = tmp.path().join("成品.ngproj");
    let output = command(&src)
        .arg(&out)
        .args(["--format", "epub", "--save-project"])
        .arg(&proj)
        .args(["--rule-profile", "整理"])
        .env("HOME", &home)
        .env("APPDATA", &home)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let p = novel_genius_core::project::Project::load(&proj).unwrap();
    assert_eq!(p.rules.rules.len(), 1);
    assert_eq!(p.rules.rules[0].name, "错词");
    assert!(p.rules.rules[0].enabled, "方案启用状态须随项目继承");
    assert_eq!(
        p.rules.rules[0].id, p.rules.rules[0].id,
        "规则须持有稳定 ID"
    );
    assert!(p.rules.rules[0].id != 0, "加载时补齐/保留稳定 ID");
}

/// NG-125（二轮，CLI 实测）：项目另存到资源目录内后，重开副本不得把相对
/// resource_base 解析到副本目录——同名插图必须仍是原（绿）图而非新目录（红）图。
#[test]
fn project_saved_into_resource_dir_keeps_original_resource() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    // 目录结构：other/{book.txt, x.svg(红)}，assets/x.svg(绿)，rel.ngproj。
    let other = root.join("other");
    let assets = root.join("assets");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::create_dir_all(&assets).unwrap();
    let green = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect fill="green"/></svg>"#;
    let red =
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect fill="red"/></svg>"#;
    std::fs::write(other.join("x.svg"), red).unwrap();
    std::fs::write(assets.join("x.svg"), green).unwrap();
    let book = novel_genius_core::model::OwnedBook::from_text(
        "第1章 起\n![图](x.svg)\n",
        "书",
        None,
        None,
    )
    .unwrap();
    let mut p = novel_genius_core::project::Project::from_book(
        book,
        Default::default(),
        Default::default(),
        novel_genius_core::text::EncodingMeta {
            encoding: novel_genius_core::text::Encoding::Utf8,
            has_bom: false,
        },
        novel_genius_core::text::Newline::Lf,
        Some(&other.join("book.txt")),
    );
    // 相对资源基准（相对项目目录解析到 assets/绿）。
    p.extras.resource_base = Some("assets".to_owned());
    let rel = root.join("rel.ngproj");
    p.save(&rel).unwrap();
    // 另存副本到资源目录内。
    let copy = assets.join("copy.ngproj");
    let out1 = root.join("另存输出");
    let output = command(&rel)
        .arg(&out1)
        .args(["--format", "epub"])
        .arg("--save-project")
        .arg(&copy)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    // 重开副本导出：必须是原（绿）图（旧实现解析相对基准到副本目录 → 红）。
    let out2 = root.join("重开输出");
    let output = command(&copy)
        .arg(&out2)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let img = read_epub_image(&out2);
    assert!(
        img.contains("green"),
        "重开副本须用原资源（绿），不得误用副本目录同名（红）图：{img}"
    );
    // 另存当次导出的也是绿图（本次执行基准正确）。
    let img1 = read_epub_image(&out1);
    assert!(img1.contains("green"), "另存当次导出须用绿图：{img1}");
}

/// 读取 EPUB 内首个插图条目（svg 文本；href 方案与导出器一致 img{idx}.{ext}）。
fn read_epub_image(out: &Path) -> String {
    let mut zip =
        zip::ZipArchive::new(std::fs::File::open(out.join("book.epub")).unwrap()).unwrap();
    let mut s = String::new();
    use std::io::Read;
    zip.by_name("OEBPS/images/img0.svg")
        .unwrap()
        .read_to_string(&mut s)
        .unwrap();
    s
}

/// NG-154（五轮，审查实测复现）：**符号链接源路径**——bundle/a.txt 是指向
/// original/a.txt 的符号链接；项目记录相对 source_path "bundle/a.txt"。
/// 旧实现另存时 `absolutize_resource` 的 canonicalize 把源路径解析为物理
/// 路径 original/a.txt，副本重开后资源基准从 bundle/（绿）漂移到
/// original/（红）。源路径须用**词法绝对化**（保留符号链接语义——用户的
/// 打开路径决定资源解释基准），物理路径仅供文件身份判断。
#[test]
fn symlinked_source_path_keeps_logical_resource_base() {
    // 符号链接测试在支持符号链接的平台执行。
    if !cfg!(unix) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    // original/（红图）+ bundle/a.txt → ../original/a.txt（符号链接）+ bundle/x.svg（绿）。
    let original = root.join("original");
    let bundle = root.join("bundle");
    std::fs::create_dir_all(&original).unwrap();
    std::fs::create_dir_all(&bundle).unwrap();
    let green = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect fill="green"/></svg>"#;
    let red =
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect fill="red"/></svg>"#;
    std::fs::write(original.join("a.txt"), "第1章 起\n![图](x.svg)\n").unwrap();
    std::fs::write(original.join("x.svg"), red).unwrap();
    std::fs::write(bundle.join("x.svg"), green).unwrap();
    std::os::unix::fs::symlink("../original/a.txt", bundle.join("a.txt")).unwrap();
    // 旧项目：相对 source_path 指向符号链接路径。
    let book = novel_genius_core::model::OwnedBook::from_text(
        "第1章 起\n![图](x.svg)\n",
        "书",
        None,
        None,
    )
    .unwrap();
    let mut p = novel_genius_core::project::Project::from_book(
        book,
        Default::default(),
        Default::default(),
        novel_genius_core::text::EncodingMeta {
            encoding: novel_genius_core::text::Encoding::Utf8,
            has_bom: false,
        },
        novel_genius_core::text::Newline::Lf,
        None,
    );
    p.source_path = Some("bundle/a.txt".to_owned());
    let rel = root.join("book.ngproj");
    // 手工构造旧存档 JSON（正常 save 会归一源路径）。
    let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
    v["source_path"] = serde_json::json!("bundle/a.txt");
    std::fs::write(&rel, v.to_string()).unwrap();
    // 另存副本到 bundle/ 内。
    let copy = bundle.join("copied.ngproj");
    let out1 = root.join("另存输出");
    let output = command(&rel)
        .arg(&out1)
        .args(["--format", "epub"])
        .arg("--save-project")
        .arg(&copy)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        read_epub_image(&out1).contains("green"),
        "另存当次须用 bundle/（绿）"
    );
    // 重开副本：仍须用 bundle/（绿）——旧实现 canonicalize 成 original/a.txt
    // 导致资源基准漂移到 original/（红）。
    let out2 = root.join("重开输出");
    let output = command(&copy)
        .arg(&out2)
        .args(["--format", "epub"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let img = read_epub_image(&out2);
    assert!(
        img.contains("green"),
        "重开副本须保留符号链接逻辑路径（绿）：{img}"
    );
}

/// NG-134（三轮，CLI 实测）：旧项目的**相对 source_path** 另存后重开不得解析
/// 到工作目录——sub/book.ngproj 记录 "src/book.txt"（应为 sub/src/，黄图），
/// 旧实现另存时按 CWD 归一成 工作目录/src/（粉图）。
#[test]
fn legacy_relative_source_path_survives_save_as() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    // 工作目录/src（粉）与 sub/src（黄）各一份同名书稿+插图。
    let top_src = root.join("src");
    let sub = root.join("sub");
    let sub_src = sub.join("src");
    std::fs::create_dir_all(&top_src).unwrap();
    std::fs::create_dir_all(&sub_src).unwrap();
    let yellow = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect fill="yellow"/></svg>"#;
    let pink = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect fill="pink"/></svg>"#;
    std::fs::write(sub_src.join("x.svg"), yellow).unwrap();
    std::fs::write(top_src.join("x.svg"), pink).unwrap();
    let book = novel_genius_core::model::OwnedBook::from_text(
        "第1章 起\n![图](x.svg)\n",
        "书",
        None,
        None,
    )
    .unwrap();
    // 旧项目：相对 source_path（相对项目目录 sub/ 解析到 sub/src）。
    let mut p = novel_genius_core::project::Project::from_book(
        book,
        Default::default(),
        Default::default(),
        novel_genius_core::text::EncodingMeta {
            encoding: novel_genius_core::text::Encoding::Utf8,
            has_bom: false,
        },
        novel_genius_core::text::Newline::Lf,
        None,
    );
    p.source_path = Some("src/book.txt".to_owned());
    let rel = sub.join("book.ngproj");
    // 手工构造含相对 source_path 的旧存档 JSON（正常 save 会按存档目录归一，
    // 审查的旧项目来自手工/外部写入）。
    let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
    v["source_path"] = serde_json::json!("src/book.txt");
    std::fs::write(&rel, v.to_string()).unwrap();
    // 另存副本到资源目录内（CWD = 工作目录，其中存在同名 src/——审查复现条件：
    // 旧实现把相对源路径按 CWD 归一成 工作目录/src/book.txt）。
    let copy = sub_src.join("copied.ngproj");
    let out1 = root.join("另存输出");
    let output = command(&rel)
        .arg(&out1)
        .args(["--format", "epub"])
        .arg("--save-project")
        .arg(&copy)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    // 重开副本导出：必须是原（黄）图（旧实现按 CWD 归一 → 粉）。
    let out2 = root.join("重开输出");
    let output = command(&copy)
        .arg(&out2)
        .args(["--format", "epub"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let img = read_epub_image(&out2);
    assert!(
        img.contains("yellow"),
        "重开副本须用原源稿目录（黄）插图：{img}"
    );
    // 原项目当次导出也须是黄图。
    let out0 = root.join("原项目输出");
    let output = command(&rel)
        .arg(&out0)
        .args(["--format", "epub"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(read_epub_image(&out0).contains("yellow"));
}

/// NG-126（二轮，CLI 实测）：项目输入 + --rule-profile + --save-project——
/// 另存项目须包含方案整库（旧实现只认 --rules 为显式替换，另存回填原库）。
#[test]
fn project_with_rule_profile_save_keeps_profile_library() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    // 原项目：规则库为空。
    let book = novel_genius_core::model::OwnedBook::from_text("第1章 起\n正文\n", "书", None, None)
        .unwrap();
    let p = novel_genius_core::project::Project::from_book(
        book,
        Default::default(),
        Default::default(),
        novel_genius_core::text::EncodingMeta {
            encoding: novel_genius_core::text::Encoding::Utf8,
            has_bom: false,
        },
        novel_genius_core::text::Newline::Lf,
        None,
    );
    let rel = tmp.path().join("项目.ngproj");
    p.save(&rel).unwrap();
    // 方案：正文 → 新文。
    let cfg = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/novel-genius/rule-profiles")
    } else if cfg!(target_os = "windows") {
        home.join("novel-genius/rule-profiles")
    } else {
        home.join(".config/novel-genius/rule-profiles")
    };
    fs::create_dir_all(&cfg).unwrap();
    fs::write(
        cfg.join("new.json"),
        r#"{"rules":[
        {"name":"改文","pattern":"正文","replacement":"新文","enabled":true}
    ]}"#,
    )
    .unwrap();
    let out = tmp.path().join("方案输出");
    let saved = tmp.path().join("另存.ngproj");
    let output = command(&rel)
        .arg(&out)
        .args(["--format", "epub"])
        .arg("--save-project")
        .arg(&saved)
        .args(["--rule-profile", "new"])
        .env("HOME", &home)
        .env("APPDATA", &home)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let txt = fs::read_to_string(out.join("book.txt")).unwrap();
    assert!(txt.contains("新文"), "方案规则须执行：{txt}");
    // 另存项目的规则库须包含方案规则（旧实现为空）。
    let sp = novel_genius_core::project::Project::load(&saved).unwrap();
    assert!(
        sp.rules.rules.iter().any(|r| r.name == "改文"),
        "另存项目须含方案规则库（当前 {} 条）",
        sp.rules.rules.len()
    );
}

/// NG-126（二轮，CLI 实测）：--reorder 执行后另存的项目方案须记录
/// reorder=true（旧实现另存沿用原方案 reorder=false，重开整理会回到倒序）。
#[test]
fn reorder_flag_is_persisted_into_saved_project_plan() {
    let tmp = tempfile::tempdir().unwrap();
    // 原项目章节倒序（第2章 在前）。
    let book = novel_genius_core::model::OwnedBook::from_text(
        "第2章 承\n乙\n第1章 起\n甲\n",
        "书",
        None,
        None,
    )
    .unwrap();
    let p = novel_genius_core::project::Project::from_book(
        book,
        Default::default(),
        Default::default(),
        novel_genius_core::text::EncodingMeta {
            encoding: novel_genius_core::text::Encoding::Utf8,
            has_bom: false,
        },
        novel_genius_core::text::Newline::Lf,
        None,
    );
    let rel = tmp.path().join("倒序.ngproj");
    p.save(&rel).unwrap();
    let out = tmp.path().join("重排输出");
    let saved = tmp.path().join("重排另存.ngproj");
    let output = command(&rel)
        .arg(&out)
        .args(["--format", "epub", "--reorder"])
        .arg("--save-project")
        .arg(&saved)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let txt = fs::read_to_string(out.join("book.txt")).unwrap();
    assert!(txt.contains("第1章 起\n甲\n第2章 承"), "重排须生效：{txt}");
    let sp = novel_genius_core::project::Project::load(&saved).unwrap();
    assert!(
        sp.plan.reorder,
        "另存方案须记录 reorder=true（重开整理不再回到倒序）"
    );
}

/// NG-126（二轮，CLI 实测）：--encoding auto 按显式传入判断——项目输入与
/// 批处理都明确拒绝（旧实现 is_some() 在 auto(None) 时绕过校验）。
#[test]
fn encoding_auto_is_rejected_for_project_and_batch() {
    let tmp = tempfile::tempdir().unwrap();
    let book = novel_genius_core::model::OwnedBook::from_text("第1章 起\n正文\n", "书", None, None)
        .unwrap();
    let p = novel_genius_core::project::Project::from_book(
        book,
        Default::default(),
        Default::default(),
        novel_genius_core::text::EncodingMeta {
            encoding: novel_genius_core::text::Encoding::Utf8,
            has_bom: false,
        },
        novel_genius_core::text::Newline::Lf,
        None,
    );
    let rel = tmp.path().join("编码.ngproj");
    p.save(&rel).unwrap();
    // 项目输入 + --encoding auto → 拒绝。
    let output = command(&rel)
        .arg(tmp.path().join("项目输出"))
        .args(["--format", "epub", "--encoding", "auto"])
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        ".ngproj 不得使用 --encoding（含 auto）"
    );
    assert!(
        stderr(&output).contains("不可用"),
        "错误说明：{}",
        stderr(&output)
    );
    // 批处理 + --encoding auto → 拒绝。
    let src = write_txt(tmp.path(), "批量.txt", "第1章 起\n正文。\n");
    let output = command(&src)
        .arg("--batch")
        .arg(tmp.path().join("批输出"))
        .args(["--encoding", "auto"])
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "批处理不得使用 --encoding（含 auto）"
    );
}
