//! R12 P0-02：EPUB 制作期间被替换→依赖它的 Kindle 一并失效隔离，身份不记录错误
//! Kindle，续跑重新制作正确成品。需真实 Calibre（ebook-convert）；无则跳过。
use novel_genius_core::{
    automation::Plan,
    batch::publication_identity,
    epub::ExportOptions,
    kindle::KindleFormat,
    model::OwnedBook,
    rulelib::RuleLibrary,
    workflow::{PublishProgress, PublishSnapshot, Workflow},
};

fn calibre_exe() -> Option<std::path::PathBuf> {
    let exe = novel_genius_core::kindle::calibre::executable(None);
    let ok = std::process::Command::new(&exe)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    ok.then_some(exe)
}

#[test]
fn epub_swapped_during_kindle_invalidates_kindle_and_retry_regenerates() {
    let Some(exe) = calibre_exe() else {
        eprintln!("跳过：无可用 Calibre ebook-convert");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let opts = ExportOptions::default();
    let mk = |text: &str, title: &str| {
        Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(OwnedBook::from_text(text, title, None, None).unwrap())
            .unwrap()
    };
    // A 正常制作，取 A 的 EPUB 字节用于替换。
    let out_a = mk("第1章\nA。\n", "A书");
    let dir_a = tmp.path().join("a");
    out_a.publish(&dir_a, &[], None, &opts).unwrap();
    let a_epub = std::fs::read(dir_a.join("book.epub")).unwrap();

    // E 制作 EPUB+AZW3；回调在 E 的 EPUB 验证后把它替换成 A 的 EPUB。
    let out_e = mk("第1章\nE。\n", "E书");
    let dir_e = tmp.path().join("e");
    let swap_dir = dir_e.clone();
    let swapped = std::cell::Cell::new(false);
    let cb = |snap: &PublishSnapshot| {
        if snap.epub_done && !swapped.get() {
            std::fs::write(swap_dir.join("book.epub"), &a_epub).unwrap();
            swapped.set(true);
        }
    };
    let mut prog = PublishProgress::default();
    let res = out_e.publish_staged(
        &dir_e,
        &[KindleFormat::Kf8],
        Some(&exe),
        &opts,
        &mut prog,
        None,
        Some(&cb),
        Some(("E", 111)),
    );
    assert!(res.is_err(), "EPUB 被替换须判失败");
    assert!(
        !dir_e.join("book.azw3").exists(),
        "基于错误 EPUB 的 AZW3 须隔离"
    );
    let id = publication_identity(&dir_e).unwrap();
    assert!(
        !id.files.contains_key("book.azw3"),
        "身份不得把错误 AZW3 记录为可信成品"
    );

    // 续跑：reconcile 失效 EPUB/Kindle，重新制作正确的 E 成品。
    let mut prog2 = PublishProgress::default();
    assert!(out_e.reconcile_progress(
        &mut prog2,
        &dir_e,
        &[KindleFormat::Kf8],
        true,
        &opts,
        "E",
        111
    ));
    out_e
        .publish_staged(
            &dir_e,
            &[KindleFormat::Kf8],
            Some(&exe),
            &opts,
            &mut prog2,
            None,
            None,
            Some(("E", 111)),
        )
        .unwrap();
    // 反向读取最终 AZW3 正文，须为 E 而非 A（不只凭字节相同判断）。
    let back = tmp.path().join("back.txt");
    let st = std::process::Command::new(&exe)
        .arg(dir_e.join("book.azw3"))
        .arg(&back)
        .output()
        .unwrap();
    assert!(st.status.success(), "AZW3 反向转换失败");
    let text = std::fs::read_to_string(&back).unwrap();
    assert!(text.contains("E。"), "续跑后 AZW3 须为 E 正文：{text}");
    assert!(!text.contains("A。"), "AZW3 不得含 A 正文：{text}");
}

/// R13 P0-01：EPUB 在 Calibre 实际读取期间被替换、最终复查前又恢复——Kindle 仍须
/// 来自已验证的不可变快照（E），而非被替换的公开文件（A）。用包装转换器在转换期间
/// 替换公开 EPUB、转换后恢复，真实 Calibre 反向读取 AZW3 核对。
/// 仅 Unix：包装转换器为 sh 脚本（Windows 无 /bin/sh，且 Calibre 门控跳过）。
#[cfg(unix)]
#[test]
fn epub_swapped_during_conversion_then_restored_kindle_still_correct() {
    use std::os::unix::fs::PermissionsExt;
    let Some(exe) = calibre_exe() else {
        eprintln!("跳过：无可用 Calibre ebook-convert");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let opts = ExportOptions::default();
    let mk = |text: &str, title: &str| {
        Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
            .unwrap()
            .run(OwnedBook::from_text(text, title, None, None).unwrap())
            .unwrap()
    };
    // A 的 EPUB 字节（用于转换期间替换）。
    let out_a = mk("第1章\nA。\n", "A书");
    let dir_a = tmp.path().join("a");
    out_a.publish(&dir_a, &[], None, &opts).unwrap();
    let a_epub = tmp.path().join("a.epub");
    std::fs::write(&a_epub, std::fs::read(dir_a.join("book.epub")).unwrap()).unwrap();
    // E 的原始 EPUB 字节（用于转换后恢复）。
    let out_e = mk("第1章\nE。\n", "E书");
    let dir_e = tmp.path().join("e");
    out_e.publish(&dir_e, &[], None, &opts).unwrap();
    let e_orig = tmp.path().join("e_orig.epub");
    std::fs::write(&e_orig, std::fs::read(dir_e.join("book.epub")).unwrap()).unwrap();
    std::fs::remove_dir_all(&dir_e).unwrap();
    // 包装转换器：转换前把公开 EPUB 换成 A，调用真实 Calibre（输入为不可变快照），
    // 转换后恢复 E。模拟文件同步/外部程序在制作期间改动并恢复成品。
    let wrapper = tmp.path().join("wrapper.sh");
    std::fs::write(
        &wrapper,
        "#!/bin/sh\ncp \"$NG_SWAP_EPUB\" \"$NG_PUBLIC_EPUB\"\n\"$NG_REAL_CALIBRE\" \"$@\"\nst=$?\ncp \"$NG_ORIG_EPUB\" \"$NG_PUBLIC_EPUB\"\nexit $st\n",
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("NG_SWAP_EPUB", &a_epub);
    std::env::set_var("NG_PUBLIC_EPUB", dir_e.join("book.epub"));
    std::env::set_var("NG_ORIG_EPUB", &e_orig);
    std::env::set_var("NG_REAL_CALIBRE", &exe);
    let mut prog = PublishProgress::default();
    let res = out_e.publish_staged(
        &dir_e,
        &[KindleFormat::Kf8],
        Some(&wrapper),
        &opts,
        &mut prog,
        None,
        None,
        Some(("E", 222)),
    );
    std::env::remove_var("NG_SWAP_EPUB");
    std::env::remove_var("NG_PUBLIC_EPUB");
    std::env::remove_var("NG_ORIG_EPUB");
    std::env::remove_var("NG_REAL_CALIBRE");
    res.unwrap(); // 公开 EPUB 已恢复 E，最终复查通过
                  // 反向读取 AZW3：须为 E（来自不可变快照），不得为 A。
    let back = tmp.path().join("back.txt");
    let st = std::process::Command::new(&exe)
        .arg(dir_e.join("book.azw3"))
        .arg(&back)
        .output()
        .unwrap();
    assert!(st.status.success(), "AZW3 反向转换失败");
    let text = std::fs::read_to_string(&back).unwrap();
    assert!(text.contains("E。"), "Kindle 须来自已验证快照 E：{text}");
    assert!(!text.contains("A。"), "Kindle 不得混用被替换的 A：{text}");
}
