//! R10 EPUB 成品结构实测：导出器与回读器复用同一行内解析器，回读绿不代表原稿
//! 结构保住。这里直接解包成品 XHTML/NCX 断言：每处预期插图都渲染为 <img>、
//! 强调标签不被分句拆散、大小写 URL 协议都受保护、卷首正文目录指向自身。
use novel_genius_core::{
    automation::Plan,
    epub::ExportOptions,
    model::{OwnedBook, OwnedChapter},
    rulelib::RuleLibrary,
    workflow::Workflow,
};
use std::io::Read;

const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5, 0x1c, 0x0c,
    0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0xf8, 0xcf, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

fn read_part(dir: &std::path::Path, name: &str) -> String {
    let mut zip =
        zip::ZipArchive::new(std::fs::File::open(dir.join("book.epub")).unwrap()).unwrap();
    let mut s = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

/// 2a：同一张图引用两次（普通 + <em> 内），两处都须渲染为 <img>，而非字面。
#[test]
fn image_inside_emphasis_renders_as_img() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("res");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("map.svg"), PNG).unwrap();
    let text = "第1章\n![图](map.svg)\n<em>![图](map.svg)</em>\n";
    let b = OwnedBook::from_text(text, "书", None, None).unwrap();
    let out = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(b)
        .unwrap();
    let dir = tmp.path().join("out");
    let opts = ExportOptions {
        image_base: Some(src),
        ..ExportOptions::default()
    };
    out.publish(&dir, &[], None, &opts).unwrap();
    let html = read_part(&dir, "OEBPS/chapter0.html");
    assert_eq!(html.matches("<img").count(), 2, "两处引用都须渲染：{html}");
    assert!(!html.contains("![图]"), "不得残留字面图片引用：{html}");
    assert!(html.contains("<em><img"), "强调内插图须嵌套渲染：{html}");
}

/// 2b：对 <em>甲。乙</em> 开启句号分段，强调不得被拆散成字面标签。
#[test]
fn split_sentences_keeps_emphasis_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let b = OwnedBook::from_text("第1章\n<em>甲。乙</em>\n", "书", None, None).unwrap();
    let plan = Plan {
        split_sentences: true,
        ..Plan::default()
    };
    let out = Workflow::new(&plan, &RuleLibrary::default(), vec![])
        .unwrap()
        .run(b)
        .unwrap();
    let text = out.book.to_text();
    assert!(
        text.contains("<em>甲。乙</em>"),
        "标签内不得被分句断行：{text}"
    );
    let dir = tmp.path().join("out");
    out.publish(&dir, &[], None, &ExportOptions::default())
        .unwrap();
    let html = read_part(&dir, "OEBPS/chapter0.html");
    assert!(html.contains("<em>甲。乙</em>"), "成品强调须保留：{html}");
    assert!(!html.contains("&lt;em&gt;"), "强调不得被转义为字面：{html}");
}

/// 2c：大写 HTTPS:// 与小写 https:// 的中文路径都受保护，简繁不改实际地址。
#[test]
fn uppercase_url_protocol_path_is_protected() {
    use novel_genius_core::epub::transform_preserving_structure;
    let body = "汉HTTPS://例.com/汉字和https://例.com/汉字";
    let out = transform_preserving_structure(body, |s| s.replace("汉", "漢"));
    assert_eq!(
        out, "漢HTTPS://例.com/汉字和https://例.com/汉字",
        "大小写协议 URL 路径都须保护，普通正文照常转换：{out}"
    );
}

/// 2d：有卷首正文、无物理标题的卷，目录须指向自身章节文件（卷首正文可达）。
#[test]
fn volume_with_intro_body_toc_points_to_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let mut b = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
    b.chapters.insert(
        0,
        OwnedChapter {
            id: 900,
            title: "卷首".into(),
            heading: None,
            body: "卷首正文\n".into(),
            level: 0,
        },
    );
    let out = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(b)
        .unwrap();
    let dir = tmp.path().join("out");
    out.publish(&dir, &[], None, &ExportOptions::default())
        .unwrap();
    let ncx = read_part(&dir, "OEBPS/toc.ncx");
    let volume_line = ncx
        .lines()
        .find(|l| l.contains("<text>卷首</text>"))
        .expect("目录须有卷首项");
    assert!(
        volume_line.contains("src=\"chapter0.html\""),
        "卷首目录须指向自身 chapter0：{volume_line}"
    );
    let chapter_line = ncx
        .lines()
        .find(|l| l.contains("<text>第1章</text>"))
        .expect("目录须有第1章项");
    assert!(
        chapter_line.contains("src=\"chapter1.html\""),
        "第1章目录须指向 chapter1：{chapter_line}"
    );
    let html0 = read_part(&dir, "OEBPS/chapter0.html");
    assert!(
        html0.contains("卷首正文"),
        "卷首正文须写入 chapter0：{html0}"
    );
}

/// R11 反向测试：同样文字、不同强调范围必须校验失败。
/// <em>甲</em>乙 的成品按 <em>甲乙</em> 的书稿回读须 Err（元素树相同但强调范围不同）。
#[test]
fn verify_rejects_same_text_different_emphasis_range() {
    let tmp = tempfile::tempdir().unwrap();
    let book_a = OwnedBook::from_text("第1章\n<em>甲</em>乙\n", "书", None, None).unwrap();
    let out_a = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(book_a)
        .unwrap();
    let dir = tmp.path().join("out");
    out_a
        .publish(&dir, &[], None, &ExportOptions::default())
        .unwrap();
    let epub = dir.join("book.epub");
    // 同文字「甲乙」、但全部落在 em 内的书稿：强调范围不同，须失败。
    let book_b = OwnedBook::from_text("第1章\n<em>甲乙</em>\n", "书", None, None).unwrap();
    assert!(
        novel_genius_core::verify::epub(&epub, &book_b, &ExportOptions::default()).is_err(),
        "同文字不同强调范围须校验失败"
    );
    // 正向对照：原书稿（甲在 em 内、乙在外）校验通过。
    let book_a2 = OwnedBook::from_text("第1章\n<em>甲</em>乙\n", "书", None, None).unwrap();
    assert!(
        novel_genius_core::verify::epub(&epub, &book_a2, &ExportOptions::default()).is_ok(),
        "原书稿强调范围一致须通过"
    );
}

/// R11：数字全角转换不得改写 URL 内的 ASCII 括号与数字（保护区含括号）。
#[test]
fn digit_fullwidth_conversion_preserves_url_parens() {
    use novel_genius_core::preset::format::Punctuation;
    let book =
        OwnedBook::from_text("第1章\n看9HTTPS://e.test/x(42)乙\n", "书", None, None).unwrap();
    let plan = Plan {
        digits: Punctuation::Chinese,
        ..Plan::default()
    };
    let out = Workflow::new(&plan, &RuleLibrary::default(), vec![])
        .unwrap()
        .run(book)
        .unwrap();
    let text = out.book.to_text();
    assert!(
        text.contains("HTTPS://e.test/x(42)"),
        "URL 含括号与数字须逐字保护：{text}"
    );
    assert!(text.contains('９'), "URL 外的数字须照常全角化：{text}");
}

/// R12 P1-03：插图位置变化（同文字、同图，位置不同）回读须失败。
#[test]
fn verify_rejects_image_position_change() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("res");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("p.png"), PNG).unwrap();
    let opts = ExportOptions {
        image_base: Some(src),
        ..ExportOptions::default()
    };
    // 甲<图>乙 与 甲乙<图>：纯文本都是「甲乙」，图属性相同，但位置不同。
    let book1 = OwnedBook::from_text("第1章\n甲![图](p.png)乙\n", "书", None, None).unwrap();
    let book2 = OwnedBook::from_text("第1章\n甲乙![图](p.png)\n", "书", None, None).unwrap();
    let out1 = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(book1)
        .unwrap();
    let dir = tmp.path().join("out");
    out1.publish(&dir, &[], None, &opts).unwrap();
    assert!(
        novel_genius_core::verify::epub(&dir.join("book.epub"), &book2, &opts).is_err(),
        "插图位置变化须回读失败"
    );
}

/// R12 P1-03：强调位置变化（同文字，强调包裹不同字）回读须失败。
#[test]
fn verify_rejects_emphasis_position_change() {
    let tmp = tempfile::tempdir().unwrap();
    let opts = ExportOptions::default();
    // <em>甲</em>甲 与 甲<em>甲</em>：纯文本都是「甲甲」，强调内文字相同，位置不同。
    let book1 = OwnedBook::from_text("第1章\n<em>甲</em>甲\n", "书", None, None).unwrap();
    let book2 = OwnedBook::from_text("第1章\n甲<em>甲</em>\n", "书", None, None).unwrap();
    let out1 = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(book1)
        .unwrap();
    let dir = tmp.path().join("out");
    out1.publish(&dir, &[], None, &opts).unwrap();
    assert!(
        novel_genius_core::verify::epub(&dir.join("book.epub"), &book2, &opts).is_err(),
        "强调位置变化须回读失败"
    );
}

/// R12 P1-01：非 Done 恢复有历史身份时先比历史 EPUB 摘要——同文字但封面不同
/// （结构回读可通过）须拒绝接管，不得仅凭结构验证覆盖可信摘要。
#[test]
fn reconcile_rejects_epub_with_changed_cover_same_text() {
    use novel_genius_core::{epub::Cover, workflow::PublishProgress};
    let tmp = tempfile::tempdir().unwrap();
    let book = OwnedBook::from_text("第1章\n正文。\n", "书", None, None).unwrap();
    let out = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(book)
        .unwrap();
    let mut cover2 = PNG.to_vec();
    cover2.push(0xFF); // 不同封面字节
    let opts1 = ExportOptions {
        cover: Cover::Image {
            bytes: PNG.to_vec(),
            mime: "image/png".into(),
        },
        ..ExportOptions::default()
    };
    let opts2 = ExportOptions {
        cover: Cover::Image {
            bytes: cover2,
            mime: "image/png".into(),
        },
        ..ExportOptions::default()
    };
    let dir1 = tmp.path().join("d1");
    let mut prog = PublishProgress::default();
    out.publish_staged(
        &dir1,
        &[],
        None,
        &opts1,
        &mut prog,
        None,
        None,
        Some(("书", 1)),
    )
    .unwrap();
    let dir2 = tmp.path().join("d2");
    out.publish(&dir2, &[], None, &opts2).unwrap();
    // 同文字、不同封面的 EPUB 覆盖 dir1 的 EPUB。
    std::fs::copy(dir2.join("book.epub"), dir1.join("book.epub")).unwrap();
    let mut prog2 = PublishProgress::default();
    out.reconcile_progress(&mut prog2, &dir1, &[], true, &opts1, "书", 1);
    assert!(
        !prog2.epub_done,
        "封面变化（同文字）须拒绝接管 EPUB，不得仅凭结构回读覆盖历史摘要"
    );
}

/// R13 P2-02：正文本身含规范串特殊组合（甲)BT(乙）与 甲<br/>乙 不得误判相同。
/// 强类型树形比较消除拼接字符串歧义。
#[test]
fn verify_distinguishes_text_that_looks_like_inline_encoding() {
    let tmp = tempfile::tempdir().unwrap();
    let opts = ExportOptions::default();
    // 纯文本「甲)BT(乙」与「甲<br/>乙」结构不同，旧规范串都会序列化成 T(甲)BT(乙)。
    let book1 = OwnedBook::from_text("第1章\n甲)BT(乙\n", "书", None, None).unwrap();
    let book2 = OwnedBook::from_text("第1章\n甲<br/>乙\n", "书", None, None).unwrap();
    let out1 = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(book1)
        .unwrap();
    let dir = tmp.path().join("out");
    out1.publish(&dir, &[], None, &opts).unwrap();
    assert!(
        novel_genius_core::verify::epub(&dir.join("book.epub"), &book2, &opts).is_err(),
        "纯文本与真实换行结构须区分，不得误判相同"
    );
}

/// NG-124（二轮，EPUB 实测）：规则替换把换行插进图片描述（alt）会破坏引用
/// 语法——结构识别与逐行渲染须同一语法（alt 不跨行），结构指纹捕获丢失，
/// 且**拒绝成书**（不得只提示、把损坏结果写成正式成品）。
#[test]
fn newline_in_image_alt_is_detected_and_blocks_publish() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("res");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("x.svg"), PNG).unwrap();
    let text = "第1章\n见 ![甲。乙](x.svg)\n";
    let b = OwnedBook::from_text(text, "书", None, None).unwrap();
    let mut lib = RuleLibrary::default();
    let mut e = novel_genius_core::rulelib::RuleEntry::from(
        novel_genius_core::rules::Rule::replace("句号换行", "。", "。\n"),
    );
    e.enabled = true;
    lib.rules.push(e);
    let out = Workflow::new(&Plan::default(), &lib, vec![])
        .unwrap()
        .run(b)
        .unwrap();
    assert!(
        out.report.structure_violations >= 1,
        "描述被插入换行破坏引用语法须计入结构校验（summary: {}）",
        out.report.summary()
    );
    // 损坏结果不得进入正式制作：publish 拒绝并说明原因。
    let opts = ExportOptions {
        image_base: Some(src),
        ..ExportOptions::default()
    };
    let dir = tmp.path().join("out");
    let err = out.publish(&dir, &[], None, &opts).unwrap_err();
    assert!(
        err.to_string().contains("结构校验"),
        "结构损坏须拒绝成书：{err}"
    );
    assert!(!dir.join("book.epub").is_file(), "不得写出损坏成品");
}

/// NG-124（二轮）：上一行的未闭合图片前缀（`![甲`）不得吞并下一行的合法
/// 引用——逐行语法下两者各自处理，下一行引用正常嵌入为 <img>。
#[test]
fn unclosed_image_prefix_does_not_break_next_line() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("res");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("map.svg"), PNG).unwrap();
    let text = "第1章\n![甲\n![好](map.svg)\n";
    let b = OwnedBook::from_text(text, "书", None, None).unwrap();
    let out = Workflow::new(&Plan::default(), &RuleLibrary::default(), vec![])
        .unwrap()
        .run(b)
        .unwrap();
    let opts = ExportOptions {
        image_base: Some(src),
        ..ExportOptions::default()
    };
    let dir = tmp.path().join("out");
    out.publish(&dir, &[], None, &opts).unwrap();
    let html = read_part(&dir, "OEBPS/chapter0.html");
    assert_eq!(
        html.matches("<img").count(),
        1,
        "下一行合法引用须正常嵌入：{html}"
    );
}

/// NG-124（二轮，CLI 实测）：IPv6 字面量 URL（https://[2001:db8::1]/old）
/// 与普通 URL 同受结构保护——替换规则不得改写其中的任何部分。
#[test]
fn ipv6_url_is_protected_from_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let text = "第1章\n见 https://[2001:db8::1]/old 甲\n";
    let b = OwnedBook::from_text(text, "书", None, None).unwrap();
    let mut lib = RuleLibrary::default();
    let mut e = novel_genius_core::rulelib::RuleEntry::from(
        novel_genius_core::rules::Rule::replace("改词", "old", "new"),
    );
    e.enabled = true;
    lib.rules.push(e);
    let out = Workflow::new(&Plan::default(), &lib, vec![])
        .unwrap()
        .run(b)
        .unwrap();
    let text = out.book.to_text();
    assert!(
        text.contains("https://[2001:db8::1]/old"),
        "IPv6 URL 须原样保留：{text}"
    );
    assert!(!text.contains("/new"), "URL 内不得被替换：{text}");
    let dir = tmp.path().join("out");
    out.publish(&dir, &[], None, &ExportOptions::default())
        .unwrap();
    let html = read_part(&dir, "OEBPS/chapter0.html");
    assert!(
        html.contains("https://[2001:db8::1]/old"),
        "成品内 IPv6 URL 须原样：{html}"
    );
}
