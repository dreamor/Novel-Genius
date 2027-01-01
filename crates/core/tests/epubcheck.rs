//! EPUBCheck 结构回归：仅在提供 W3C EPUBCheck jar 与 Java 后显式运行。
//! cargo test -p novel-genius-core --test epubcheck -- --ignored --nocapture
//! 环境变量：
//!   NOVEL_GENIUS_EPUBCHECK_JAR  指向 epubcheck.jar（必填，否则测试跳过）
//!   JAVA_HOME                   可选，定位 java；否则尝试 Homebrew openjdk 与 PATH
//! 仅使用自造样本，不读取 reference/ 实书，不输出原文。

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn java() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("JAVA_HOME") {
        let p = Path::new(&home).join("bin/java");
        if p.is_file() {
            return Some(p);
        }
    }
    let brew = PathBuf::from("/opt/homebrew/opt/openjdk/bin/java");
    if brew.is_file() {
        return Some(brew);
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join("java"))
            .find(|p| p.is_file())
    })
}

const SAMPLE: &str = "第1章 起点\n这是自造样本的第一章正文，仅用于校验导出结构。\n甲乙丙丁，戊己庚辛。\n\n第2章 转折\n第二章正文，包含标点与短句。\n壬癸子丑，寅卯辰巳。\n\n第3章 收束\n第三章正文，结束全篇。\n午未申酉，戌亥圆满。\n";

fn check(variant: &str, epub3: bool, jar: &Path, java: &Path) {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("样本.txt");
    fs::write(&src, SAMPLE).unwrap();
    let out = tmp.path().join(variant);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ng-book"));
    cmd.arg(&src).arg(&out).args([
        "--format",
        "epub",
        "--title",
        "校验样本",
        "--author",
        "自造",
    ]);
    if epub3 {
        cmd.arg("--epub3");
    }
    let export = cmd.output().unwrap();
    assert!(
        export.status.success(),
        "{variant} 导出失败：{}",
        String::from_utf8_lossy(&export.stderr)
    );
    let epub = out.join("book.epub");
    assert!(epub.is_file(), "{variant} 未生成 book.epub");
    let result = Command::new(java)
        .arg("-jar")
        .arg(jar)
        .arg(&epub)
        .output()
        .unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(result.status.success(), "{variant} EPUBCheck 报错：\n{log}");
    assert!(
        log.contains("No errors or warnings detected")
            || log.contains("0 fatals / 0 errors / 0 warnings"),
        "{variant} EPUBCheck 未达零错误：\n{log}"
    );
}

/// 解析 NOVEL_GENIUS_EPUBCHECK_JAR：相对路径先按进程 CWD，再按工作区根
/// （`CARGO_MANIFEST_DIR/../..`）。cargo test 的 CWD 是包目录（crates/core），
/// scripts/epubcheck.sh 文档中的 `target/tools/...` 形式若按 CWD 直接解析必失败。
fn resolve_jar(raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_file() {
        return p;
    }
    if p.is_relative() {
        let candidate = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(&p);
        if candidate.is_file() {
            return candidate;
        }
    }
    p
}

#[test]
#[ignore = "需要 NOVEL_GENIUS_EPUBCHECK_JAR 与 Java（见 scripts/epubcheck.sh）"]
fn epub2_and_epub3_pass_epubcheck() {
    let Ok(jar) = std::env::var("NOVEL_GENIUS_EPUBCHECK_JAR") else {
        eprintln!("跳过：未设置 NOVEL_GENIUS_EPUBCHECK_JAR");
        return;
    };
    let jar = resolve_jar(&jar);
    assert!(jar.is_file(), "EPUBCheck jar 不存在：{}", jar.display());
    let java = java().expect("未找到 java，请安装 JDK 或设置 JAVA_HOME");
    check("epub2", false, &jar, &java);
    check("epub3", true, &jar, &java);
}
