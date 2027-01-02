//! §7.4 场景验收：不只测自动整理速度，覆盖桌面真实使用链路。
//! 默认测试用中等规模合成数据（CI 可跑）；100MB 级重基准标记 #[ignore]，
//! release 下显式运行：
//! cargo test --release -p novel-genius-core --test scenarios -- --ignored --nocapture
//! 计时上限刻意宽松（debug 亦可通过），实测数字打印供人工记录（docs/STATUS.md）。

use novel_genius_core::{
    automation::Plan,
    batch::{
        run_controlled_with_hooks, BatchControl, BatchHooks, BatchJob, BatchSession, BookProgress,
        BookStage,
    },
    diff,
    document::Document,
    epub::ExportOptions,
    heading,
    model::OwnedBook,
    project::{Recovery, RecoveryParts},
    rulelib::{RuleEntry, RuleLibrary},
    search::{self, SearchScope},
    text::normalize_to_lf,
};
use std::{
    fs,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

/// 合成小说：n 章，每章约 chars_per_chapter 字。
fn synthetic(n_chapters: usize, chars_per_chapter: usize) -> String {
    let sentence = "他走进房间，看见桌上放着一封信。窗外下着雨，光透过玻璃照进来……\n";
    let per = sentence.chars().count();
    let reps = (chars_per_chapter / per).max(1);
    let mut s = String::with_capacity(n_chapters * chars_per_chapter * 3);
    for i in 1..=n_chapters {
        s.push_str(&format!("第{i}章 标题{i}\n"));
        for _ in 0..reps {
            s.push_str(sentence);
        }
    }
    s
}

fn literal_rule(pattern: &str) -> novel_genius_core::rules::CompiledRule {
    RuleEntry {
        id: novel_genius_core::rulelib::fresh_rule_id(),
        name: "查找".into(),
        pattern: pattern.into(),
        replacement: None,
        enabled: true,
        legacy: false,
        group: String::new(),
    }
    .to_rule()
    .compile()
    .unwrap()
}

/// 场景：自动恢复存档——保存耗时与内存峰值。
/// 零克隆以 Arc 强引用数确定性验证：保存期间快照持有者不增加，
/// 即后台保存没有复制整本书（内存峰值不随书稿大小翻倍）。
#[test]
fn recovery_autosave_is_zero_clone_and_within_budget() {
    let text = synthetic(300, 3000); // ≈2.7MB
    let book = OwnedBook::from_text(&text, "恢复样书", None, None).unwrap();
    let doc = Document::new(book);
    let snapshot = doc.snapshot();
    assert_eq!(Arc::strong_count(&snapshot), 2); // doc + snapshot
    let parts = RecoveryParts {
        source_path: None,
        encoding: "utf-8".into(),
        newline: "lf".into(),
        rules: RuleLibrary::default(),
        plan: Plan::default(),
        view_state: Some(serde_json::json!({"selected": 0})),
        extras: Default::default(),
    };
    let dir = tempfile::tempdir().unwrap();
    let recovery = Recovery::in_dir(Some(dir.path().to_owned()));
    let start = Instant::now();
    for seq in 0..10 {
        recovery.save_parts(seq, &snapshot, &parts).unwrap();
        // 每次保存后仍只有 doc + snapshot 两个持有者：全程零克隆。
        assert_eq!(Arc::strong_count(&snapshot), 2);
    }
    let elapsed = start.elapsed();
    eprintln!("恢复存档 ×10（≈2.7MB 书稿）：{elapsed:?}");
    assert!(elapsed.as_secs() < 120, "恢复存档超时：{elapsed:?}");
    // 存档可完整读回，书稿逐字一致。
    let paths = novel_genius_core::project::recoveries_in(dir.path());
    assert_eq!(paths.len(), 1);
    let back = novel_genius_core::project::Project::load(&paths[0]).unwrap();
    assert_eq!(back.book.to_text(), text);
}

/// 场景：连续修改正文——输入延迟。每次 replace_body 代表一次稳定上屏。
#[test]
fn continuous_body_edits_keep_per_edit_latency_bounded() {
    let text = synthetic(100, 3000); // ≈900KB
    let mut doc = Document::new(OwnedBook::from_text(&text, "编辑样书", None, None).unwrap());
    let base = doc.book().chapters[50].body.clone();
    let start = Instant::now();
    for i in 0..200 {
        let value = format!("{base}第{i}次追加。\n");
        assert!(doc.replace_body(50, &value).unwrap());
    }
    let elapsed = start.elapsed();
    eprintln!(
        "连续修改 ×200（100 章 ≈900KB）：{elapsed:?}，平均 {:?}/次",
        elapsed / 200
    );
    assert!(elapsed.as_secs() < 120, "连续修改超时：{elapsed:?}");
    assert!(doc.book().chapters[50].body.ends_with("第199次追加。\n"));
    // 撤销链完整：最后一次修改可撤销。
    assert!(doc.undo());
    assert!(doc.book().chapters[50].body.ends_with("第198次追加。\n"));
}

/// 场景：十万处查找命中——查找列表内存占用与耗时。
/// 命中结构只存字节区间 + 短摘录（不复制整章），内存随命中数线性增长。
#[test]
fn hundred_thousand_search_hits_are_bounded() {
    let body = "命中\n".repeat(100_000); // ≈400KB，单章
    let book = OwnedBook::from_text(&body, "查找样书", None, None).unwrap();
    let rule = literal_rule("命中");
    let start = Instant::now();
    let hits = search::find(&book, &rule).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(hits.len(), 100_000);
    let bytes: usize = hits
        .iter()
        .map(|h| h.matched.len() + h.excerpt.len() + std::mem::size_of::<search::SearchMatch>())
        .sum();
    eprintln!("十万命中：{elapsed:?}，列表 ≈{} MB", bytes / 1_000_000);
    assert!(elapsed.as_secs() < 120, "查找超时：{elapsed:?}");
    assert!(bytes < 200_000_000, "命中列表内存失控：{bytes}");
    // 单章范围与全书结果一致（本书只有一章），且不越界。
    let scoped = search::find_scoped(&book, &rule, &SearchScope::Chapter(0)).unwrap();
    assert_eq!(scoped.len(), hits.len());
    assert!(search::find_scoped(&book, &rule, &SearchScope::Chapter(1))
        .unwrap()
        .is_empty());
}

/// 场景：一万章目录——分章保真、告警分析与标题过滤响应。
#[test]
fn ten_thousand_chapter_catalog_stays_responsive() {
    let text = synthetic(10_000, 60);
    let start = Instant::now();
    let book = OwnedBook::from_text(&text, "目录样书", None, None).unwrap();
    let split = start.elapsed();
    assert_eq!(book.chapters.len(), 10_000);
    assert_eq!(book.to_text(), text, "分章丢字");

    let start = Instant::now();
    let issues = heading::analyze(&book);
    let analyze = start.elapsed();
    eprintln!(
        "一万章：分章 {split:?}，告警分析 {analyze:?}（{} 条）",
        issues.len()
    );

    // 目录过滤（标题子串）模拟界面搜索：全量扫描也须瞬时。
    let start = Instant::now();
    let filtered: Vec<usize> = book
        .chapters
        .iter()
        .enumerate()
        .filter(|(_, c)| c.title.contains("第1"))
        .map(|(i, _)| i)
        .collect();
    let filter = start.elapsed();
    assert!(!filtered.is_empty());
    eprintln!("标题过滤：{filter:?}（{} 章命中）", filtered.len());
    assert!(split.as_secs() < 120 && analyze.as_secs() < 120 && filter.as_secs() < 30);
}

/// 场景：全书差异预览——行级 diff 的耗时与修改段统计。
#[test]
fn whole_book_diff_preview_is_bounded() {
    let old = synthetic(200, 3000);
    // 每章改一行：200 处分散修改。
    let new = old.replace("他走进房间", "他缓步走进房间");
    let start = Instant::now();
    let changes = diff::diff_lines(&old, &new);
    let stat = diff::stat(&changes);
    let elapsed = start.elapsed();
    eprintln!("全书 diff（≈1.8MB，200 处修改）：{elapsed:?}，{stat:?}");
    assert!(elapsed.as_secs() < 120, "diff 超时：{elapsed:?}");
    assert!(stat.inserted > 0 && stat.deleted > 0);
    // 逐字覆盖：Equal+Delete 拼回旧文，Equal+Insert 拼回新文。
    let mut rebuilt_old = String::new();
    let mut rebuilt_new = String::new();
    for c in &changes {
        match c.tag {
            diff::ChangeTag::Equal => {
                rebuilt_old.push_str(&c.value);
                rebuilt_new.push_str(&c.value);
            }
            diff::ChangeTag::Delete => rebuilt_old.push_str(&c.value),
            diff::ChangeTag::Insert => rebuilt_new.push_str(&c.value),
        }
    }
    assert_eq!(rebuilt_old, old);
    assert_eq!(rebuilt_new, new);
}

/// 场景：百本批处理——长时间运行、运行中取消、中断后按会话续跑与资源释放。
/// 会话用 JSON 往返模拟「关闭软件再打开」（不触碰真实配置目录）。
#[test]
fn hundred_book_batch_cancel_and_resume_across_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let in_dir = tmp.path().join("in");
    fs::create_dir_all(&in_dir).unwrap();
    let mut inputs = Vec::new();
    for i in 0..100 {
        let p = in_dir.join(format!("书{i:03}.txt"));
        fs::write(&p, format!("第1章 起\n甲{i}\n第2章 承\n乙{i}\n")).unwrap();
        inputs.push(p);
    }
    let out_dir = tmp.path().join("out");
    let job = BatchJob {
        inputs: inputs.clone(),
        rules: RuleLibrary::default(),
        out_dir: out_dir.clone(),
        formats: vec![],
        export_epub: true,
    };
    let saved: Arc<Mutex<Vec<BookProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = saved.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let trigger = cancel.clone();
    let hooks = BatchHooks {
        resume: vec![],
        persist: Some(Arc::new(move |books: &[BookProgress]| {
            *sink.lock().unwrap() = books.to_vec();
        })),
    };
    let control = BatchControl {
        cancel: cancel.clone(),
        ..Default::default()
    };
    let start = Instant::now();
    let reports = run_controlled_with_hooks(
        &job,
        None,
        &Plan::default(),
        &ExportOptions::default(),
        vec![],
        &control,
        &hooks,
        move |i, _, _| {
            // progress 在第 i 本通过取消检查后回调：在第 10 本（i=9）
            // 开始处置位取消，恰好完成 10 本，其余记为已取消。
            if i == 9 {
                trigger.store(true, Ordering::Relaxed);
            }
        },
    );
    let run = start.elapsed();
    assert_eq!(reports.len(), 100);
    assert!(reports[..10].iter().all(|r| r.ok), "{:?}", &reports[..10]);
    assert!(reports[10..].iter().all(|r| !r.ok && r.message == "已取消"));
    let books = saved.lock().unwrap().clone();
    assert_eq!(
        books[..10]
            .iter()
            .filter(|b| b.stage == BookStage::Done)
            .count(),
        10
    );
    assert!(books[10..].iter().all(|b| b.stage == BookStage::Cancelled));
    eprintln!("百本批处理（10 本后取消）：{run:?}");

    // 「关闭软件」：会话序列化落盘再读回（等价 save_session/load_session，
    // 但写入临时目录，不污染真实配置）。
    let session = BatchSession {
        inputs: inputs.clone(),
        out_dir: out_dir.clone(),
        recursive: false,
        reports: reports.clone(),
        config: None,
        books: books.clone(),
        finished: false,
    };
    let json = serde_json::to_string(&session).unwrap();
    let back: BatchSession = serde_json::from_str(&json).unwrap();
    assert!(!back.finished);
    assert_eq!(back.books.len(), 100);

    // 「重新打开软件继续」：已完成的书跳过，不产生 -2 目录；其余全部完成。
    let hooks = BatchHooks {
        resume: back.books,
        persist: None,
    };
    let mut seen = Vec::new();
    let reports = run_controlled_with_hooks(
        &job,
        None,
        &Plan::default(),
        &ExportOptions::default(),
        vec![],
        &BatchControl::default(),
        &hooks,
        |i, _, file| seen.push((i, file.to_owned())),
    );
    assert_eq!(seen.len(), 90, "续跑只应处理未完成的 90 本");
    assert!(reports.iter().all(|r| r.ok), "{reports:?}");
    for i in 0..100 {
        let stem = format!("书{i:03}");
        assert!(
            out_dir.join(&stem).join("book.epub").exists(),
            "{stem} 缺成品"
        );
        assert!(
            !out_dir.join(format!("{stem}-2")).exists(),
            "{stem} 重复输出"
        );
    }
    // 资源释放：输入目录文件数不变，输出目录恰有 100 个书目录。
    assert_eq!(fs::read_dir(&in_dir).unwrap().count(), 100);
    assert_eq!(fs::read_dir(&out_dir).unwrap().count(), 100);
}

/// 重基准：100MB 小说打开——首次可交互时间（分章 + 快照 + 告警分析）。
#[test]
#[ignore = "100MB 重基准：cargo test --release -p novel-genius-core --test scenarios -- --ignored --nocapture"]
fn open_100mb_time_to_interactive() {
    let chars = 100_000_000 / 3;
    let per = 3000;
    let text = synthetic(chars / per, per);
    eprintln!("样本 {:.1} MB", text.len() as f64 / 1e6);
    let start = Instant::now();
    let book = OwnedBook::from_text(&text, "百兆样书", None, None).unwrap();
    let doc = Document::new(book);
    let snap = doc.snapshot(); // 首次可交互：O(1) 快照
    let interactive = start.elapsed();
    eprintln!("首次可交互（分章 + 快照）：{interactive:?}");
    assert_eq!(Arc::strong_count(&snap), 2);
    assert_eq!(snap.to_text(), normalize_to_lf(&text));
    let start = Instant::now();
    let _ = heading::analyze(&snap);
    eprintln!("告警分析：{:?}", start.elapsed());
    assert!(
        interactive.as_secs() < 300,
        "首次可交互超时：{interactive:?}"
    );
}

/// 重基准：100MB 单章文本——阅读访问 O(1)，整章替换一次提交的耗时上限。
#[test]
#[ignore = "100MB 重基准：cargo test --release -p novel-genius-core --test scenarios -- --ignored --nocapture"]
fn single_chapter_100mb_read_and_edit() {
    let sentence = "这是超长单章小说的一行文字，用于验证阅读与编辑不卡顿。\n";
    let reps = 100_000_000 / (sentence.len());
    let body = sentence.repeat(reps);
    let book = OwnedBook::split_by_length(&body, "单章书", None, usize::MAX / 2).unwrap();
    assert_eq!(book.chapters.len(), 1);
    let mut doc = Document::new(book);
    // 阅读：直接借用正文，无复制。
    let start = Instant::now();
    let read = doc.book().chapters[0].body.len();
    assert!(read > 90_000_000);
    assert!(start.elapsed().as_millis() < 100);
    // 编辑：整章替换一次（桌面稳定上屏路径）。
    let mut value = doc.book().chapters[0].body.clone();
    value.push_str("追加一行。\n");
    let start = Instant::now();
    assert!(doc.replace_body(0, &value).unwrap());
    let edit = start.elapsed();
    eprintln!("100MB 单章整章替换：{edit:?}");
    assert!(edit.as_secs() < 300, "单章替换超时：{edit:?}");
    assert!(doc.book().chapters[0].body.ends_with("追加一行。\n"));
}
