//! 自动章节整理核心链路逐项验证（自造脏样本，打印真实结果供核对）。
use novel_genius_core::{heading, model::OwnedBook};

const DIRTY: &str = "第3章 转\n丙内容\n第1章 起\n甲内容\n第02章 承\n乙内容\n第2章 承\n乙重复内容\n第１章 起\n甲重复\n第5章 合\n戊内容\n\n第零三二章 格式化测试\n格式内容\n第10章 尾\n己内容\n";

fn titles(b: &OwnedBook) -> Vec<String> {
    b.chapters.iter().map(|c| c.title.clone()).collect()
}

#[test]
fn chapter_organize_pipeline_prints_results() {
    let mut b = OwnedBook::from_text(DIRTY, "章节测试", None, None).unwrap();
    println!("\n[1] 初始分章（{} 章）:", b.chapters.len());
    for (i, t) in titles(&b).iter().enumerate() {
        println!("  {i}: {t}");
    }

    println!("\n[2] 诊断 analyze:");
    for issue in heading::analyze(&b) {
        println!(
            "  第{}项 {:?}: {}",
            issue.index + 1,
            issue.kind,
            issue.message
        );
    }

    println!("\n[3] 完全重复章 duplicate_exact:");
    for g in heading::duplicate_exact(&b) {
        println!("  组: {g:?}");
    }

    let moved = heading::reorder(&mut b).unwrap();
    println!("\n[4] 按章号重排 reorder（移动 {moved} 章）:");
    for (i, t) in titles(&b).iter().enumerate() {
        println!("  {i}: {t}");
    }

    println!("\n[5] 导出章节清单 export_list:");
    println!("{}", heading::export_list(&b));

    // 规范化为中文数字（保留副标题）。
    let mut c = b.clone();
    heading::normalize(&mut c, heading::NumberStyle::Chinese).unwrap();
    println!("\n[6] 规范化中文数字 normalize:");
    for t in titles(&c) {
        println!("  {t}");
    }

    // 重编号（从 1 连续）。
    let mut d = b.clone();
    heading::renumber(&mut d, 1, false).unwrap();
    println!("\n[7] 重编号 renumber(1, 全书连续):");
    for t in titles(&d) {
        println!("  {t}");
    }
}

#[test]
fn tree_edit_set_level_and_insert_volume_preserve_text() {
    let text = "第1章 起\n甲内容\n第2章 承\n乙内容\n";
    let mut b = OwnedBook::from_text(text, "测试", None, None).unwrap();
    let before = b.to_text();
    // 重父级：把第1章升为卷（level 0），只改层级，不动文本。
    b.set_level(0, 0).unwrap();
    assert_eq!(b.chapters[0].level, 0);
    assert_eq!(b.to_text(), before);
    // 非法层级/越界报错。
    assert!(b.set_level(0, 3).is_err());
    assert!(b.set_level(99, 1).is_err());
    // 插入卷节点：新增标题行，既有正文逐字保留。
    b.insert_volume(0, "第一卷").unwrap();
    assert_eq!(b.chapters[0].level, 0);
    assert_eq!(b.chapters[0].title, "第一卷");
    assert!(b.chapters[0].body.is_empty());
    assert_eq!(b.chapters.len(), 3);
    // 去掉新增卷标题行后，原正文仍在。
    assert!(b.to_text().contains("甲内容"));
    assert!(b.to_text().contains("乙内容"));
    assert!(b.to_text().starts_with("第一卷\n"));
    // 非法卷标题报错。
    assert!(b.insert_volume(0, "").is_err());
    assert!(b.insert_volume(0, "多\n行").is_err());
    assert!(b.insert_volume(99, "卷").is_err());
}
