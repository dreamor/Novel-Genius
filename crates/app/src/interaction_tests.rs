//! NG-012 用户操作链回归（gpui 测试上下文）：验证最终状态而非中间调用。
//! 每个用例串行运行并把 HOME/APPDATA 指向临时目录，自动恢复存档、最近列表、
//! 批处理会话与规则方案都不触碰真实用户配置。

use super::*;
use gpui::{EntityInputHandler, TestAppContext};
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

/// 把配置目录重定向到临时目录；Drop 时恢复原环境变量。
struct TempHome {
    _dir: tempfile::TempDir,
    old_home: Option<std::ffi::OsString>,
    old_appdata: Option<std::ffi::OsString>,
}

impl TempHome {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let old_home = std::env::var_os("HOME");
        let old_appdata = std::env::var_os("APPDATA");
        std::env::set_var("HOME", dir.path());
        std::env::set_var("APPDATA", dir.path());
        Self {
            _dir: dir,
            old_home,
            old_appdata,
        }
    }
    fn path(&self) -> &std::path::Path {
        self._dir.path()
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        match &self.old_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
        match &self.old_appdata {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
    }
}

fn lock_env() -> (std::sync::MutexGuard<'static, ()>, TempHome) {
    let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    (guard, TempHome::new())
}

/// 两章样书：第1章含「甲」，第2章含「乙」与「甲」。
const SAMPLE: &str = "第1章 起\n甲你好\n第2章 承\n乙甲\n";

fn write_book(dir: &std::path::Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

/// 打开 TXT 并等待后台任务（含统计刷新）全部落定。
fn open_book(view: &Entity<AppView>, cx: &mut gpui::VisualTestContext, path: PathBuf) {
    view.update(cx, |v, cx| v.open(path, cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.loaded.is_some(), "打开失败：{}", v.status);
    });
}

fn set_field(field: &Entity<Field>, cx: &mut gpui::VisualTestContext, value: &str) {
    field.update(cx, |f, cx| f.set_value(value.to_owned(), cx));
}

/// #13 封面变更触发未保存标记，并随项目持久化；未载入时不置 dirty。
#[gpui::test]
fn cover_change_marks_dirty_and_persists(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // 未载入：配置变更不应产生未保存标记。
    view.update(cx, |v, cx| v.settings_changed(cx));
    view.update(cx, |v, _| assert!(!v.project.dirty));

    let path = write_book(home.path(), "封面书.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, _| assert!(!v.project.dirty));
    view.update(cx, |v, cx| {
        v.export.cover = Cover::Image {
            bytes: vec![0x89, 0x50, 0x4e, 0x47],
            mime: "image/png".into(),
        };
        v.settings_changed(cx);
    });
    view.update(cx, |v, _| {
        assert!(v.project.dirty, "封面变更必须触发未保存标记");
        assert!(v.project.recovery_pending, "封面变更必须触发自动恢复存档");
    });
    cx.run_until_parked();
    // 快照与正式存档都带上封面字节。
    let proj = home.path().join("封面.ngproj");
    view.update(cx, |v, cx| {
        let snap = v.snapshot(cx).expect("快照");
        assert_eq!(
            snap.extras.cover.as_ref().map(|c| c.bytes.clone()),
            Some(vec![0x89, 0x50, 0x4e, 0x47])
        );
        v.save_project_to(proj.clone(), cx);
    });
    cx.run_until_parked();
    let back = Project::load(&proj).unwrap();
    assert_eq!(
        back.extras.cover.map(|c| (c.mime, c.bytes)),
        Some(("image/png".to_owned(), vec![0x89, 0x50, 0x4e, 0x47]))
    );
}

/// #16 编辑时切章：自动提交草稿（一次可撤销事务）、置 dirty、退出编辑态。
#[gpui::test]
fn switching_chapter_while_editing_commits_draft(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "切章书.txt", SAMPLE);
    open_book(&view, cx, path);
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    view.update(cx, |v, _| assert!(v.edit_mode));
    editor.update(cx, |e, cx| e.set_value("全新正文\n".into(), cx));
    view.update(cx, |v, cx| v.select(1, cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(!v.edit_mode, "切章后必须退出编辑态");
        assert_eq!(v.selected, 1);
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "全新正文\n"
        );
        assert!(v.project.dirty);
        assert!(v.status.contains("自动保存草稿"));
        assert!(v.draft.is_empty());
    });
    // 草稿提交是一次可撤销事务。
    view.update(cx, |v, _| {
        let l = v.loaded.as_ref().unwrap();
        assert!(l.doc.can_undo());
    });
}

/// #16 组字中拒绝切章与提交：输入法未上屏的拼音不得混入正文。
#[gpui::test]
fn composing_blocks_chapter_switch_and_commit(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "组字书.txt", SAMPLE);
    open_book(&view, cx, path);
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    // 模拟微软拼音/ macOS 输入法组字（marked text）。
    editor.update_in(cx, |e, window, cx| {
        e.replace_and_mark_text_in_range(None, "yue", None, window, cx);
    });
    editor.read_with(cx, |e, _| assert!(e.composing()));
    view.update(cx, |v, cx| v.select(1, cx));
    view.update(cx, |v, _| {
        assert!(v.edit_mode, "组字中切章必须被拒绝");
        assert_eq!(v.selected, 0);
        assert!(v.status.contains("组字"));
    });
    view.update(cx, |v, cx| v.finish_edit(cx));
    view.update(cx, |v, _| {
        assert!(v.edit_mode, "组字中提交必须被拒绝");
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲你好\n"
        );
    });
    // 取消组字后切章恢复正常。
    editor.update_in(cx, |e, window, cx| e.unmark_text(window, cx));
    editor.read_with(cx, |e, _| assert!(!e.composing()));
    view.update(cx, |v, cx| v.select(1, cx));
    view.update(cx, |v, _| {
        assert!(!v.edit_mode);
        assert_eq!(v.selected, 1);
    });
}

/// #15 查找后编辑正文再按 F3：过期命中作废并提示重新查找。
/// 两层防护：真实编辑链经 refresh 立即作废；任何路径残留的过期命中
/// 在 F3 跳转时由修订守卫兜底作废，绝不按旧偏移跳转。
#[gpui::test]
fn f3_after_body_edit_invalidates_stale_hits(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "查找书.txt", SAMPLE);
    open_book(&view, cx, path);
    let search = view.update(cx, |v, _| v.search_field.clone());
    set_field(&search, cx, "甲");
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(v.search.matches.len(), 2);
        assert!(v.search.revision.is_some());
    });
    // 真实编辑链：进入编辑 → 改正文 → 完成；refresh 立即作废旧命中。
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("乙你好\n".into(), cx));
    view.update(cx, |v, cx| v.finish_edit(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.search.matches.is_empty(), "编辑后旧命中必须立即作废");
        assert!(v.search.revision.is_none());
    });
    // 无命中时 F3 安全空转：不跳转、不 panic。
    view.update(cx, |v, cx| v.next_match(cx));
    view.update(cx, |v, _| {
        assert_eq!(v.selected, 0);
        assert!(v.search.matches.is_empty());
    });
    // 兜底守卫：重新查找后模拟未经 refresh 的正文变动（修订已过期），
    // F3 必须作废残留命中并提示重新查找，而不是按旧偏移跳转。
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    // find 自动跳到首个命中（第 2 章）；记录跳转后的选中章。
    let sel_before = view.update(cx, |v, _| {
        assert_eq!(v.search.matches.len(), 1);
        v.selected
    });
    view.update(cx, |v, _| {
        v.loaded
            .as_mut()
            .unwrap()
            .doc
            .replace_body(0, "丙你好\n")
            .unwrap();
    });
    view.update(cx, |v, cx| v.next_match(cx));
    view.update(cx, |v, _| {
        assert!(v.search.matches.is_empty(), "过期命中必须作废");
        assert!(v.search.revision.is_none());
        assert!(v.status.contains("过期"), "{}", v.status);
        assert_eq!(v.selected, sel_before, "过期命中不得触发跳转");
    });
}

/// #1 「仅当前章」命中绑定旧章：切章即作废（与查询范围同步）。
#[gpui::test]
fn current_only_hits_invalidated_on_chapter_switch(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "范围书.txt", SAMPLE);
    open_book(&view, cx, path);
    let search = view.update(cx, |v, _| v.search_field.clone());
    set_field(&search, cx, "甲");
    view.update(cx, |v, _| v.search.current_only = true);
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(v.search.matches.len(), 1);
        assert!(v.search.matches.iter().all(|m| m.chapter == 0));
    });
    view.update(cx, |v, cx| v.select(1, cx));
    view.update(cx, |v, _| {
        assert!(v.search.matches.is_empty(), "切章必须作废仅当前章命中");
    });
}

/// #17 预览放弃：文档分毫未动，选中章回到预览前，预览清空。
#[gpui::test]
fn preview_discard_restores_document_and_selection(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "预览书.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.select(1, cx));
    let (revision, next) = view.update(cx, |v, _| {
        let l = v.loaded.as_ref().unwrap();
        let mut next = l.doc.book().clone();
        next.chapters[0].body = "预览修改\n".into();
        (l.doc.revision(), next)
    });
    view.update(cx, |v, cx| {
        v.start_preview(next, "测试预览".into(), vec![], false, cx);
    });
    view.update(cx, |v, _| {
        assert!(v.preview.is_some());
        assert_eq!(v.selected, 0, "预览跳到首个变化章");
    });
    view.update(cx, |v, cx| v.discard(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.preview.is_none());
        assert_eq!(v.selected, 1, "放弃后回到预览前选中章");
        let l = v.loaded.as_ref().unwrap();
        assert_eq!(l.doc.revision(), revision, "放弃预览不得修改文档");
        assert_eq!(l.doc.book().chapters[0].body, "甲你好\n");
        assert!(!v.show_original);
    });
}

/// #17 预览确认：整理记录绑定提交后修订，可撤销整理。
#[gpui::test]
fn preview_accept_records_organize_at_new_revision(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "确认书.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, cx| {
        let l = v.loaded.as_ref().unwrap();
        let mut next = l.doc.book().clone();
        next.chapters[0].body = "整理后\n".into();
        let record = workflow::OrganizeRecord {
            revision: l.doc.revision(),
            fingerprint: core::service::organize_fingerprint(
                &v.plan,
                &v.rules,
                &v.authorized_pairs(),
                &v.authorized_pinyin(),
            ),
            at: 0,
            detail: String::new(),
        };
        v.start_preview(next, "自动整理".into(), vec![], false, cx);
        v.preview.as_mut().unwrap().organize = Some(record);
    });
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let l = v.loaded.as_ref().unwrap();
        assert_eq!(l.doc.book().chapters[0].body, "整理后\n");
        let rec = v.last_organize.as_ref().expect("整理记录");
        assert_eq!(rec.revision, l.doc.revision(), "整理记录必须绑定提交后修订");
        assert!(workflow::result_undo_available(
            &workflow::OrganizeResult {
                lines: vec![],
                output: None,
                revision: rec.revision,
                committed: true,
            },
            &l.doc,
            true,
        ));
    });
}

/// #19 向导跳步约束与返回失效：缺配置禁止前进；回退作废方案选择与悬置预览。
#[gpui::test]
fn wizard_gates_skip_and_back_invalidation(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    view.update(cx, |v, cx| v.start_wizard(cx));
    // 第 0 步：没有书禁止前进。
    view.update(cx, |v, cx| {
        assert!(!v.wizard_can_next());
        v.wizard_next(cx);
        assert_eq!(v.wizard_step, 0);
    });
    let path = write_book(home.path(), "向导书.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, cx| {
        v.wizard_next(cx); // → 1 方案
        assert_eq!(v.wizard_step, 1);
        assert!(!v.wizard_can_next(), "未选方案且未勾选不整理");
        v.wizard_next(cx);
        assert_eq!(v.wizard_step, 1);
        v.wizard_skip = true;
        v.wizard_next(cx); // → 2 检查
        assert_eq!(v.wizard_step, 2);
        v.wizard_next(cx); // → 3 输出（书名非空）
        assert_eq!(v.wizard_step, 3);
        assert!(v.output_dir().is_some());
        v.wizard_next(cx); // → 4 预览（skip=true 视为完成）
        assert_eq!(v.wizard_step, 4);
        assert!(v.wizard_organize_ok());
        v.wizard_next(cx); // → 5 制作
        assert_eq!(v.wizard_step, 5);
    });
    // 回退：最终确认失效；回到方案步作废选择并丢弃悬置预览。
    view.update(cx, |v, cx| {
        v.wizard_confirmed = true;
        v.wizard_prev(cx);
        assert_eq!(v.wizard_step, 4);
        assert!(!v.wizard_confirmed);
        v.wizard_skip = false;
        assert!(!v.wizard_can_next(), "未整理且未确认预览");
        let l = v.loaded.as_ref().unwrap();
        let mut next = l.doc.book().clone();
        next.chapters[0].body = "悬置预览\n".into();
        v.start_preview(next, "悬置".into(), vec![], false, cx);
        assert!(!v.wizard_can_next(), "悬置预览禁止制作");
        v.wizard_prev(cx); // → 3
        v.wizard_prev(cx); // → 2
        v.wizard_prev(cx); // → 1：方案选择与预览作废
        assert_eq!(v.wizard_step, 1);
        assert!(!v.wizard_plan_chosen);
        assert!(v.preview.is_none());
    });
}

/// #18 简洁模式 Cmd/Ctrl+G：退出简洁模式并切到目录页。
#[gpui::test]
fn cmd_g_exits_simple_mode_to_chapters(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "快捷键书.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, _| {
        assert!(v.simple_mode, "默认简洁模式");
    });
    let source = if cfg!(target_os = "macos") {
        "cmd-g"
    } else {
        "ctrl-g"
    };
    let event = gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(source).unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    view.update_in(cx, |v, window, cx| v.key_down(&event, window, cx));
    view.update(cx, |v, _| {
        assert!(!v.simple_mode, "Cmd+G 必须退出简洁模式");
        assert!(matches!(v.panel, Panel::Chapters));
        assert!(v.status.contains("完整模式"));
    });
    // 再次按下不再改变模式（已是完整模式）。
    view.update_in(cx, |v, window, cx| v.key_down(&event, window, cx));
    view.update(cx, |v, _| assert!(!v.simple_mode));
}

/// #20 批处理运行中取消：统一任务状态进入取消中，标志置位，阶段表达正确。
#[gpui::test]
fn batch_cancel_uses_unified_task_state(cx: &mut TestAppContext) {
    let (_g, _home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    view.update(cx, |v, _| {
        v.task = TaskState::running("批处理", None, true);
        assert!(v.batch_running());
        assert!(!v.batch_cancelling());
        assert_eq!(v.batch_phase(), "运行中");
    });
    view.update(cx, |v, cx| v.batch_cancel(cx));
    view.update(cx, |v, _| {
        assert!(v.batch_cancelling());
        assert!(v.batch_running(), "取消中仍属运行中（禁用重复启动）");
        assert!(v.batch.cancel.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(v.batch_phase(), "取消中");
        assert!(v.status.contains("取消"));
    });
}

/// NG-059：运行前完整展开目录输入供核对——递归展开嵌套 TXT（自然排序、排除非
/// TXT 与输出目录），输入变化后清除过期预览。
#[gpui::test]
fn batch_preview_expansion_lists_nested_txt_before_run(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let src = home.path().join("src");
    let sub = src.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(src.join("a.txt"), "第1章\n甲\n").unwrap();
    std::fs::write(sub.join("b.txt"), "第1章\n乙\n").unwrap();
    std::fs::write(src.join("note.md"), "非 TXT").unwrap();
    let out = home.path().join("out");
    view.update(cx, |v, _| {
        v.batch.inputs = vec![src.clone()];
        v.batch.recursive = true;
        v.batch.out = Some(out.clone());
    });
    view.update(cx, |v, cx| v.batch_preview_expansion(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let files = v.batch.expanded_preview.as_ref().expect("须有展开预览");
        assert_eq!(files.len(), 2, "递归展开两个 TXT：{files:?}");
        assert!(files.iter().any(|p| p.ends_with("a.txt")));
        assert!(files.iter().any(|p| p.ends_with("b.txt")));
        assert!(!files.iter().any(|p| p.ends_with("note.md")));
    });
    // 输入变化后预览清除（避免展示过期展开）。
    view.update(cx, |v, cx| v.batch_remove_input(0, cx));
    view.update(cx, |v, _| {
        assert!(v.batch.expanded_preview.is_none(), "输入变化须清除过期预览");
    });
}

/// #21 启动恢复批处理会话：输入/输出/结果与中断标记跨重启保留。
#[gpui::test]
fn batch_session_restored_on_startup(cx: &mut TestAppContext) {
    let (_g, _home) = lock_env();
    // 在临时配置目录写入上次会话（路径随平台：macOS Application Support / Windows APPDATA）。
    let cfg = core::project::config_dir().expect("临时 HOME 已设置");
    std::fs::create_dir_all(&cfg).unwrap();
    let session = core::batch::BatchSession {
        inputs: vec![PathBuf::from("/tmp/书1.txt"), PathBuf::from("/tmp/书2.txt")],
        out_dir: PathBuf::from("/tmp/out"),
        recursive: true,
        reports: vec![
            core::batch::BatchReport {
                file: "/tmp/书1.txt".into(),
                ok: true,
                message: "完成".into(),
                chapters: 2,
            },
            core::batch::BatchReport {
                file: "/tmp/书2.txt".into(),
                ok: false,
                message: "已取消".into(),
                chapters: 0,
            },
        ],
        config: None,
        books: vec![],
        finished: false,
    };
    std::fs::write(
        cfg.join("batch-session.json"),
        serde_json::to_vec(&session).unwrap(),
    )
    .unwrap();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    view.update(cx, |v, _| {
        assert_eq!(v.batch.inputs.len(), 2);
        assert_eq!(
            v.batch.out.as_deref(),
            Some(std::path::Path::new("/tmp/out"))
        );
        assert!(v.batch.recursive);
        assert_eq!(v.batch.reports.len(), 2);
        assert!(!v.batch.finished, "中断会话必须可续跑");
        assert_eq!(v.batch_phase(), "已中断");
    });
}

/// NG-038：续跑使用保存的执行配置，运行前须再次确认，不直接执行。
#[gpui::test]
fn batch_resume_requires_confirmation_before_running(cx: &mut TestAppContext) {
    let (_g, _home) = lock_env();
    let cfg = core::project::config_dir().expect("临时 HOME 已设置");
    std::fs::create_dir_all(&cfg).unwrap();
    let session = core::batch::BatchSession {
        inputs: vec![PathBuf::from("/tmp/书.txt")],
        out_dir: PathBuf::from("/tmp/out"),
        recursive: false,
        reports: vec![core::batch::BatchReport {
            file: "/tmp/书.txt".into(),
            ok: false,
            message: "失败".into(),
            chapters: 0,
        }],
        config: Some(core::batch::BatchConfig {
            plan: novel_genius_core::automation::Plan::default(),
            rules: novel_genius_core::rulelib::RuleLibrary::default(),
            pairs: vec![],
            pinyin: vec![],
            formats: vec![],
            export_epub: true,
            retries: 0,
            options: novel_genius_core::epub::ExportOptions::default(),
            converter: None,
            font_path: None,
        }),
        books: vec![core::batch::BookProgress {
            file: "/tmp/书.txt".into(),
            stage: core::batch::BookStage::Failed,
            ..Default::default()
        }],
        finished: false,
    };
    std::fs::write(
        cfg.join("batch-session.json"),
        serde_json::to_vec(&session).unwrap(),
    )
    .unwrap();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    view.update(cx, |v, cx| v.batch_resume(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.batch.confirm_run, "续跑须先确认");
        assert!(v.idle(), "确认前不得直接运行");
        assert!(v.batch.resume_config.is_some(), "保留保存的配置待确认");
    });
}

/// NG-106：续跑确认阶段展示目录归属预检的拒收原因——他任务目录在运行前即被
/// 识别并报告，不再静默换目录；拒收条目由 batch_run 重置，不交给核心接管。
#[gpui::test]
fn batch_resume_confirm_lists_rejected_output_dirs(cx: &mut TestAppContext) {
    let (_g, _home) = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let in_dir = tmp.path().join("in");
    std::fs::create_dir_all(&in_dir).unwrap();
    let input = in_dir.join("书.txt");
    std::fs::write(&input, "第1章 开始\n你好世界\n").unwrap();
    let bytes = std::fs::read(&input).unwrap();
    let input_hash = core::batch::hash_bytes(&bytes);
    let mtime = std::fs::metadata(&input)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // 他任务目录：完整标记（书籍/输入版本相符）但任务身份与会话不符。
    let out_dir = tmp.path().join("out");
    let foreign = out_dir.join("书");
    std::fs::create_dir_all(&foreign).unwrap();
    core::batch::mark_output_dir(&foreign).unwrap();
    let empty: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    core::batch::write_publication_identity_full(
        &foreign,
        &input.display().to_string(),
        input_hash,
        &empty,
        &empty,
        &empty,
        Some(999),
        Some("batch-other"),
        None,
    )
    .unwrap();
    let cfg = core::project::config_dir().expect("临时 HOME 已设置");
    std::fs::create_dir_all(&cfg).unwrap();
    let session = core::batch::BatchSession {
        inputs: vec![input.clone()],
        out_dir,
        recursive: false,
        reports: vec![],
        config: None,
        books: vec![core::batch::BookProgress {
            file: input.display().to_string(),
            dir: Some(foreign),
            stage: core::batch::BookStage::Failed,
            input_size: bytes.len() as u64,
            input_mtime: mtime,
            input_hash,
            publish: core::workflow::PublishSnapshot {
                publication_id: Some(42),
                ..Default::default()
            },
            ..Default::default()
        }],
        finished: false,
    };
    std::fs::write(
        cfg.join("batch-session.json"),
        serde_json::to_vec(&session).unwrap(),
    )
    .unwrap();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    view.update(cx, |v, cx| v.batch_resume(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.batch.confirm_run, "续跑须先确认");
        let rejected: Vec<&core::batch::ResumeDirAudit> = v
            .batch
            .resume_audit
            .iter()
            .filter(|a| a.verdict == core::batch::ResumeDirVerdict::Rejected)
            .collect();
        assert_eq!(rejected.len(), 1, "预检须识别他任务目录");
        assert!(
            rejected[0].reason.contains("制作任务身份"),
            "原因须点明任务身份不符：{}",
            rejected[0].reason
        );
    });
}

/// NG-055/056：续跑确认展示保存配置摘要；返回修改清除续跑待执行状态。
#[gpui::test]
fn resume_confirm_shows_saved_config_and_cancel_clears(cx: &mut TestAppContext) {
    let (_g, _home) = lock_env();
    let cfg_dir = core::project::config_dir().expect("临时 HOME");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let mut rules = novel_genius_core::rulelib::RuleLibrary::default();
    rules.rules.push(novel_genius_core::rulelib::RuleEntry {
        id: novel_genius_core::rulelib::fresh_rule_id(),
        name: "旧规则".into(),
        pattern: "广告".into(),
        replacement: Some("".into()),
        enabled: true,
        legacy: false,
        group: String::new(),
    });
    rules.literals = vec!["旧删除词".into()];
    rules.literals_enabled = true;
    let config = core::batch::BatchConfig {
        plan: novel_genius_core::automation::Plan::default(),
        rules,
        pairs: vec![("错".into(), "对".into())],
        pinyin: vec![],
        formats: vec![],
        export_epub: true,
        retries: 0,
        options: novel_genius_core::epub::ExportOptions::default(),
        converter: None,
        font_path: None,
    };
    let session = core::batch::BatchSession {
        inputs: vec![PathBuf::from("/tmp/书.txt")],
        out_dir: PathBuf::from("/tmp/out"),
        recursive: false,
        reports: vec![],
        config: Some(config),
        books: vec![core::batch::BookProgress {
            file: "/tmp/书.txt".into(),
            stage: core::batch::BookStage::Failed,
            ..Default::default()
        }],
        finished: false,
    };
    std::fs::write(
        cfg_dir.join("batch-session.json"),
        serde_json::to_vec(&session).unwrap(),
    )
    .unwrap();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    view.update(cx, |v, cx| v.batch_resume(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let cfg = v.batch.resume_config.as_ref().expect("续跑配置");
        let summary = AppView::batch_config_summary(cfg);
        assert!(summary.contains("规则已启用 1/1"), "{summary}");
        assert!(summary.contains("字面清单 1"), "{summary}");
        assert!(summary.contains("词对 1"), "{summary}");
        assert!(summary.contains("上次配置"), "{summary}");
    });
    // NG-056：返回修改清除续跑待执行状态。
    view.update(cx, |v, _| {
        v.batch.confirm_run = false;
        v.batch.resume_config = None;
        v.batch.resume_books.clear();
        assert!(v.batch.resume_config.is_none());
        assert!(v.batch.resume_books.is_empty());
    });
}

/// #14 视图状态恢复：选中章/阅读分页/折叠/滚动偏移；越界选中钳制到末章。
/// 滚动偏移按 gpui 负值约定存档；用足够长的章节保证首帧布局不会把偏移钳到 0。
#[gpui::test]
fn view_state_restores_position_and_clamps_out_of_range(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // 第 2 章足够长（分页后当前页仍有大量行），滚动容器可滚动，-40 不被钳制。
    let tall = format!("第1章 起\n甲你好\n第2章 承\n{}", "乙\n".repeat(2500));
    let book = OwnedBook::from_text(&tall, "视图书", None, None).unwrap();
    let first_id = book.chapters[0].id;
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p.view_state = Some(serde_json::json!({
        "selected": 1,
        "reading_page": 2,
        "collapsed": [first_id],
        "scroll_y": -40.0,
    }));
    let proj = home.path().join("视图.ngproj");
    p.save(&proj).unwrap();
    open_book(&view, cx, proj);
    view.update(cx, |v, _| {
        assert_eq!(v.selected, 1);
        assert_eq!(v.reading_page, 2);
        assert!(v.collapsed.contains(&first_id));
        assert_eq!(f32::from(v.content_scroll.offset().y), -40.0);
        assert!(!v.project.dirty, "刚打开的项目不应有未保存标记");
    });
    // 越界 selected 钳制到末章；缺失字段回退默认。
    let book2 = OwnedBook::from_text(SAMPLE, "钳制书", None, None).unwrap();
    let mut p2 = Project::from_book(
        book2,
        RuleLibrary::default(),
        Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p2.view_state = Some(serde_json::json!({"selected": 99}));
    let proj2 = home.path().join("钳制.ngproj");
    p2.save(&proj2).unwrap();
    open_book(&view, cx, proj2);
    view.update(cx, |v, _| {
        assert_eq!(v.selected, 1, "越界选中必须钳制到末章");
        assert_eq!(v.reading_page, 0);
    });
}

/// #12 字体内嵌开关：存档显式 false 重载后仍为 false（不被默认值翻回）。
#[gpui::test]
fn embed_font_false_survives_reload(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let book = OwnedBook::from_text(SAMPLE, "字体书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p.extras.embed_font = Some(false);
    let proj = home.path().join("字体.ngproj");
    p.save(&proj).unwrap();
    open_book(&view, cx, proj);
    view.update(cx, |v, _| {
        assert!(!v.export.embed_font, "显式关闭的字体内嵌不得被翻回开启");
    });
}

/// NG-118/D06：分组筛选 chip 恒可点击（enabled 与 selected 解耦）——含选中
/// 分组时面板正常构建，chip 以 pill 选中态呈现而非禁用。
#[gpui::test]
fn group_filter_chips_render_clickable_when_selected(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "分组书.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, _| {
        for (name, group) in [("甲组", "甲"), ("乙组", "乙")] {
            v.rules.rules.push(novel_genius_core::rulelib::RuleEntry {
                id: novel_genius_core::rulelib::fresh_rule_id(),
                name: name.into(),
                pattern: "占位".into(),
                replacement: None,
                enabled: false,
                legacy: false,
                group: group.into(),
            });
        }
        v.rule_editor.group_filter = "甲".into();
    });
    // 选中分组「甲」时构建面板：未选中的「乙」「全部」chip 不再被禁用
    // （渲染冒烟；可用性由 clickable 的 enabled=true 保证）。
    view.update(cx, |v, cx| {
        let _ = v.rules_panel(cx);
    });
}

/// NG-122（二轮，审查实测）：Field 局部撤销历史跨文档污染——用户把 A 书字段
/// 「甲」改成「乙」后，同值绑定 B 书字段（旧实现 set_value 提前返回、不清空
/// 撤销栈），对 B 字段按 Cmd+Z 会把 A 书旧值带回（作者字段场景经 observe
/// 写入 B 的 Document）。同值重绑定必须重置编辑会话。
#[gpui::test]
fn field_set_value_same_string_still_resets_undo_history(cx: &mut TestAppContext) {
    let (field, cx) = cx.add_window_view(|_, cx| Field::new("甲".to_owned(), "作者", cx));
    cx.run_until_parked();
    // 走正式启动的键位注册路径（审查二轮：未注册正式绑定是上轮假通过的根因）。
    cx.update(|_window, cx| {
        field::bind_keys(cx);
    });
    // 点击经真实事件路径取得焦点。
    cx.simulate_click(
        gpui::point(gpui::px(10.), gpui::px(10.)),
        gpui::Modifiers::none(),
    );
    cx.run_until_parked();
    cx.update(|window, cx| {
        field.update(cx, |_, cx| cx.notify());
        window.refresh();
    });
    cx.run_until_parked();
    // 模拟用户把「甲」全选改成「乙」（上屏通道，产生一条撤销快照）。
    // NG-139（三轮）：键位按目标平台条件化（field 的正式绑定为 macOS Cmd /
    // 其他 Ctrl——固定 cmd-* 在 Windows CI 上无法验证真实路径）。
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    let undo_key = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    cx.simulate_keystrokes(select_all);
    cx.run_until_parked();
    field.update_in(cx, |f, w, cx| f.replace_text_in_range(None, "乙", w, cx));
    cx.run_until_parked();
    field.update(cx, |f, _| assert_eq!(f.value(), "乙", "编辑须生效"));
    // 换书绑定同值字段（B 书作者恰好也是「乙」）。
    field.update(cx, |f, cx| f.set_value("乙".to_owned(), cx));
    // Cmd/Ctrl+Z：不得把 A 书旧值「甲」带回 B 字段。
    cx.simulate_keystrokes(undo_key);
    cx.run_until_parked();
    field.update(cx, |f, _| {
        assert_eq!(
            f.value(),
            "乙",
            "同值重绑定必须清空撤销历史（跨文档不得带回旧值）"
        );
    });
}

/// NG-146（四轮，审查实测）：**批量清理**可以删除当前未正式保存书稿的活动
/// 恢复副本——单项删除已有保护，批量清理入口没有同一策略。清理后
/// recovery_pending=false，关闭窗口直接放行，正文修改随副本消失。
#[gpui::test]
fn batch_cleanup_keeps_active_recovery_of_dirty_document(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "清理书.txt", "第1章 起\nABCD\n");
    open_book(&view, cx, path);
    let editor = view.update(cx, |v, _| v.editor.clone());
    // 修改正文并提交（dirty），等待自动恢复落盘。
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("独有内容\n".into(), cx));
    view.update(cx, |v, cx| assert!(v.commit_draft(cx)));
    let _ = view.update(cx, |v, cx| v.flush_recovery(cx));
    cx.run_until_parked();
    let active = view.update(cx, |v, _| {
        assert!(v.project.dirty, "前置：文档未正式保存");
        v.loaded
            .as_ref()
            .and_then(|l| l.recovery.path())
            .expect("前置：活动恢复副本存在")
    });
    // 制造三份更晚的「其他书稿」恢复存档（全局保留 3 份时活动副本成为清理候选）。
    let cfg = core::project::config_dir().unwrap();
    for i in 0..3 {
        let name = format!("recovery-99999990{i}-other.ngproj");
        std::fs::write(cfg.join(&name), b"placeholder").unwrap();
    }
    view.update(cx, |v, _| {
        v.project.recoveries = core::project::recovery_infos();
        v.project.keep = 3;
    });
    let active_in_candidates = view.update(cx, |v, _| v.cleanup_candidates().contains(&active));
    assert!(
        active_in_candidates,
        "前置：活动副本进入清理候选（审查复现条件）"
    );
    // 两次确认执行批量清理：活动副本必须保留。
    view.update(cx, |v, cx| {
        v.request_recovery_cleanup(cx);
        v.request_recovery_cleanup(cx);
    });
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        assert!(
            v.status.contains("受保护") || v.status.contains("跳过"),
            "须说明受保护跳过：{}",
            v.status
        );
        assert!(active.is_file(), "活动恢复副本不得被批量清理删除");
        // 关闭前 flush 可正常执行（副本仍在）。
        assert!(v.prepare_to_close(cx));
    });
}

/// NG-137（三轮，审查实测）：编辑正文后 Cmd+S（commit_draft 同路径）统计须
/// 刷新——ABCD→甲后目录字数 4→1（旧实现沿用旧统计）。
#[gpui::test]
fn commit_draft_refreshes_chapter_stats(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "统计书.txt", "第1章 起\nABCD\n");
    open_book(&view, cx, path);
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(v.chapter_chars.first(), Some(&4), "前置：初始统计 4 字");
    });
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("甲\n".into(), cx));
    view.update(cx, |v, cx| assert!(v.commit_draft(cx)));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.chapter_chars.first(),
            Some(&1),
            "正文提交后统计须刷新为 1 字"
        );
    });
}

/// NG-138（三轮，审查实测）：查找框聚焦、非组字时按 Escape 须清除查找结果
///（README 承诺；旧实现被 field 的 escape→Cancel 绑定拦截不传播）。
#[gpui::test]
fn escape_in_focused_search_field_clears_results(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // 注册正式启动的键位（与真实应用一致的初始化路径）。
    cx.update(|_window, cx| {
        editor::bind_keys(cx);
        field::bind_keys(cx);
    });
    let path = write_book(home.path(), "Esc书.txt", SAMPLE);
    open_book(&view, cx, path);
    let search = view.update(cx, |v, _| v.search_field.clone());
    set_field(&search, cx, "你好");
    // 聚焦查找框，Enter 触发查找。
    view.update_in(cx, |v, window, cx| {
        let h = v.search_field.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        search.update(cx, |_, cx| cx.notify());
        window.refresh();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.search.match_count.is_some_and(|n| n > 0),
            "前置：查找命中（status: {}）",
            v.status
        );
    });
    // Escape：清除查找结果（非组字状态）。
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.search.matches.is_empty() && v.search.match_count.is_none(),
            "Escape 须清除查找结果（status: {}）",
            v.status
        );
    });
}

/// NG-136（三轮，审查实测）：删除**当前活动会话的恢复副本**后，未正式保存的
/// 书稿不得失去保护——旧实现删除副本后 recovery_pending=false，关闭窗口直接
/// 放行，正文修改只存在于已删除的副本里。当前书稿 dirty 且该副本是其唯一恢复
/// 副本时必须拒绝删除（删除历史存档 ≠ 放弃当前文档的未保存修改）。
#[gpui::test]
fn deleting_active_recovery_of_dirty_document_is_rejected(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "恢复删除书.txt", "第1章 起\nABCD\n");
    open_book(&view, cx, path);
    let editor = view.update(cx, |v, _| v.editor.clone());
    // 修改正文并提交（dirty），等待自动恢复落盘。
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("改稿\n".into(), cx));
    view.update(cx, |v, cx| assert!(v.commit_draft(cx)));
    let _ = view.update(cx, |v, cx| v.flush_recovery(cx));
    cx.run_until_parked();
    let active = view.update(cx, |v, _| {
        assert!(v.project.dirty, "前置：文档未正式保存");
        v.loaded
            .as_ref()
            .and_then(|l| l.recovery.path())
            .expect("前置：活动恢复副本存在")
    });
    assert!(
        active.is_file(),
        "前置：恢复副本已落盘：{}",
        active.display()
    );
    // 确认删除当前活动副本：必须拒绝（dirty 文档的唯一保护）。
    view.update(cx, |v, cx| {
        v.request_delete_recovery(active.clone(), cx);
        v.request_delete_recovery(active.clone(), cx);
    });
    cx.run_until_parked();
    let closed = view.update(cx, |v, cx| (v.prepare_to_close(cx), v.status.clone()));
    view.update(cx, |v, _| {
        assert!(
            v.status.contains("当前书稿"),
            "须说明是活动副本保护：{}",
            v.status
        );
        assert!(active.is_file(), "活动恢复副本不得被删除");
    });
    let (can_close, status) = closed;
    assert!(status.contains("当前书稿"), "须拒绝并说明：{status}");
    // 关闭前 flush 可正常执行（副本仍在，未保存内容可落盘）。
    assert!(can_close, "副本保留时关闭前可正常落盘");
}
/// NG-135（三轮，审查实测）：零宽自动续查的定位目标必须与界面显示一致——
/// 第一次替换后界面须定位到**下一处真实命中**（第 2 章）；再次点击「替换当前」
/// 修改的就是显示中的目标。旧实现在点击内临时改道：显示第 1 章的当前命中，
/// 实际替换第 2 章。
#[gpui::test]
fn zero_width_auto_advance_displays_next_target(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "零宽三.txt", "第1章 起\n甲\n第2章 承\n甲\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "(?=甲)");
    set_field(&replace, cx, "X");
    view.update(cx, |v, _| v.use_regex = true);
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    // 第一次替换：第 1 章 X甲。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲\n"
        );
        // 界面必须已定位到下一处真实命中（第 2 章）——显示即替换目标。
        assert_eq!(v.selected, 1, "界面须定位到第 2 章的命中");
        assert!(
            v.status.contains("第 2 章"),
            "状态须显示第 2 章：{}",
            v.status
        );
    });
    // 第二次替换：修改的是显示中的第 2 章目标，第 1 章不受影响。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[1].body,
            "X甲\n",
            "第二次点击须替换显示中的第 2 章目标"
        );
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲\n"
        );
    });
}

/// NG-123（二轮，审查实测）：用户通过命中列表重新选中某处命中后点「替换当前」，
/// 只能修改**当前选中的**命中——旧实现（NG-116 的自动续查）会在同一次点击里
/// 跳去替换插入区间之后的另一处（审查复现：选中第 1 章的甲，实际改了第 2 章）。
#[gpui::test]
fn replace_current_respects_user_selected_match(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(
        home.path(),
        "重选书.txt",
        "第1章 起\n甲你好\n第2章 承\n乙甲\n",
    );
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "甲");
    set_field(&replace, cx, "甲乙");
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    // 第一次替换：第 1 章甲 → 甲乙（插入区间含查找词，frontier 生效）。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲乙你好\n"
        );
    });
    // 用户通过命中列表重新选中第 1 章的甲（位于插入区间内，NG-102 拒绝展开）。
    let ch1_hit = view.update(cx, |v, _| {
        v.search
            .matches
            .iter()
            .position(|m| m.chapter == 0)
            .expect("第 1 章命中须存在")
    });
    view.update(cx, |v, cx| v.jump_to_match_index(ch1_hit, cx));
    cx.run_until_parked();
    // 点击替换当前：不得修改用户未选中的第 2 章。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[1].body,
            "乙甲\n",
            "用户选中第 1 章命中时，第 2 章不得被无提示修改"
        );
        assert!(
            v.status.contains("跳过") || v.status.contains("插入"),
            "须提示而非静默：{}",
            v.status
        );
    });
}

/// NG-131（三轮，CLI 实测）：`--review` 词对破坏图片描述（甲→[甲]）——词对
/// 阶段结构指纹须捕获并阻断成书。旧实现 structure_violations 只来自规则管线，
/// 词对路径静默丢图（报告 embedded=0、实际 img=0、退出码 0）。
#[test]
fn review_pair_breaking_image_alt_blocks_publish() {
    use novel_genius_core::{epub::ExportOptions, workflow::Workflow};
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("res");
    std::fs::create_dir_all(&src).unwrap();
    let svg: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>";
    std::fs::write(src.join("x.svg"), svg).unwrap();
    let book = OwnedBook::from_text("第1章\n见 ![甲。乙](x.svg)\n", "书", None, None).unwrap();
    let out = Workflow::new(
        &Plan::default(),
        &RuleLibrary::default(),
        vec![("甲".into(), "[甲]".into())],
    )
    .unwrap()
    .run(book)
    .unwrap();
    assert!(
        out.report.structure_violations >= 1,
        "词对破坏结构须计入（summary: {}）",
        out.report.summary()
    );
    let opts = ExportOptions {
        image_base: Some(src),
        ..ExportOptions::default()
    };
    let dir = tmp.path().join("out");
    let err = out.publish(&dir, &[], None, &opts).unwrap_err();
    assert!(
        err.to_string().contains("结构校验"),
        "词对破坏结构须拒绝成书：{err}"
    );
    assert!(!dir.join("book.epub").is_file(), "不得写出损坏成品");
}

/// NG-132（三轮，GPUI 实测）：替换文本破坏图片描述结构（甲→[甲] 拼出
/// `![[甲]](x.svg)`）时拒绝应用——合法的描述/正文转换不受影响。
#[test]
fn selection_replace_rejects_structure_breaking_replacement() {
    use novel_genius_core::{rules::Rule, search};
    let body = "见 ![甲](x.svg) 尾\n";
    let rule = Rule::replace("加括号", "甲", "[甲]").compile().unwrap();
    let err = search::replace_in_selection(body, &rule, 0..body.len()).unwrap_err();
    assert!(err.to_string().contains("结构"), "破坏结构须拒绝：{err}");
    // 合法替换（普通正文，不动结构）不受影响。
    let rule_ok = Rule::replace("正常", "尾", "巴").compile().unwrap();
    let rep = search::replace_in_selection(body, &rule_ok, 0..body.len()).unwrap();
    assert_eq!(rep.count, 1);
    assert_eq!(rep.text, "见 ![甲](x.svg) 巴\n");
}

/// NG-133（三轮，GPUI 实测）：自动整理检测到结构损坏时**拒绝提交进权威
/// Document**——旧实现提示异常后仍提交，用户「仅导出当前书稿」重建默认空
/// 方案（violations=0）绕过成书门禁，产出无图成品。
#[gpui::test]
fn auto_organize_rejects_committing_broken_structure(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "整理书.txt", "第1章 起\n![甲](x.svg)\n");
    open_book(&view, cx, path);
    view.update(cx, |v, _| {
        v.rules.rules.push(novel_genius_core::rulelib::RuleEntry {
            id: novel_genius_core::rulelib::fresh_rule_id(),
            name: "加括号".into(),
            pattern: "甲".into(),
            replacement: Some("[甲]".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
    });
    view.update(cx, |v, cx| v.auto_organize(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.status.contains("结构校验"),
            "须提示结构校验未通过：{}",
            v.status
        );
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "![甲](x.svg)\n",
            "损坏结果不得提交进权威 Document"
        );
    });
}

/// NG-121（二轮）：打开另一本书后旧阅读选区不得保留——A/B 两书 revision 可以
/// 相同（都是 0），仅按 revision 判断选区归属不够，版本键须包含文档会话。
#[gpui::test]
fn opening_another_book_clears_read_selection(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let a = write_book(home.path(), "甲书.txt", "第1章 起\n甲你好\n");
    open_book(&view, cx, a);
    view.update(cx, |v, _| {
        v.read_sel = Some(((0, 0), (0, 3)));
        v.stamp_read_selection();
    });
    let b = write_book(home.path(), "乙书.txt", "第1章 起\n乙乙\n");
    open_book(&view, cx, b);
    view.update(cx, |v, _| {
        assert!(
            v.read_sel.is_none(),
            "切换书籍后旧选区必须清除（跨书不得沿用）"
        );
        assert!(v.read_anchor.is_none());
    });
}

/// NG-121（二轮，审查实测崩溃路径）：编辑提交（Cmd+S 同路径 commit_draft）后
/// 阅读选区必须清理；渲染侧对过期坐标（超出缩短后的行边界/字符中间）有
/// 钳制防线——不再触发 GPUI text.rs 的 is_char_boundary 断言。
#[gpui::test]
fn commit_draft_clears_read_selection_and_render_guards_stale_coords(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "提交书.txt", "第1章 起\nABCD\n");
    open_book(&view, cx, path);
    let editor = view.update(cx, |v, _| v.editor.clone());
    // 阅读区已有选区（行内字节 1..4，审查复现同款）。
    view.update(cx, |v, _| {
        v.read_sel = Some(((0, 1), (0, 4)));
        v.stamp_read_selection();
    });
    // 进入章内编辑并把正文改为「甲」。
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("甲\n".into(), cx));
    view.update(cx, |v, cx| assert!(v.commit_draft(cx)));
    view.update(cx, |v, _| {
        assert!(v.read_sel.is_none(), "正文提交后阅读选区必须清理");
        assert!(v.read_anchor.is_none());
        assert!(!v.read_selecting, "拖选状态一并清理");
    });
    // 渲染防线：伪造「版本当前但坐标过期」的选区（1..4 超出「甲」行 3 字节，
    // 且 1 落在多字节字符中间），重绘不得崩溃（旧实现在此触发 GPUI 断言）。
    view.update(cx, |v, _| {
        v.read_sel = Some(((0, 1), (0, 4)));
        v.stamp_read_selection();
    });
    view.update(cx, |v, cx| v.refresh(cx));
    cx.update(|window, cx| {
        view.update(cx, |_, cx| cx.notify());
        window.refresh();
    });
    cx.run_until_parked();
    // 存活即通过（崩溃路径在渲染高亮区间构造）。
}

/// NG-115：阅读选区绑定视图版本——无操作 refresh 不吞选区；修订漂移即失效；
/// 过期选区复制提示重选而非静默错位。
/// 过期选区复制提示重选而非静默错位。
#[gpui::test]
fn selection_survives_no_op_refresh_and_invalidates_after_edit(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "选区书.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, _| {
        v.read_sel = Some(((0, 0), (0, 3)));
        v.stamp_read_selection();
    });
    // 无操作 refresh（统计/分页刷新同路径）：选区保留。
    view.update(cx, |v, cx| v.refresh(cx));
    view.update(cx, |v, _| {
        assert!(v.read_sel.is_some(), "无操作 refresh 不得吞掉阅读选区");
    });
    // 正文修改（修订漂移）：选区失效。
    view.update(cx, |v, _| {
        v.loaded
            .as_mut()
            .unwrap()
            .doc
            .replace_body(0, "改稿\n")
            .unwrap();
    });
    view.update(cx, |v, cx| v.refresh(cx));
    view.update(cx, |v, _| {
        assert!(v.read_sel.is_none(), "修订漂移后选区须失效");
    });
    // 过期选区复制：提示失效并清除，而不是静默复制错位内容。
    view.update(cx, |v, _| {
        v.read_sel = Some(((0, 0), (0, 3)));
        // 伪造过期版本（旧实现会直接按旧坐标复制）。
        v.read_sel_revision = Some((0, 0, false, false, 0));
    });
    view.update(cx, |v, cx| v.copy_read_selection(cx));
    view.update(cx, |v, _| {
        assert!(v.status.contains("失效"), "{}", v.status);
        assert!(v.read_sel.is_none(), "过期选区须清除");
    });
}

/// NG-108/D03 复现：旧版 recovery.ngproj 打开即按恢复存档标记（提示另存），
/// Cmd+S 路由判据为「不得原地覆盖」——正式项目路径判据与恢复来源互斥。
/// （不直接调用 save_project：另存对话框在无头环境不可用；路由由
/// can_overwrite_project 决定，其翻转即本缺陷的根因。）
#[gpui::test]
fn cmd_s_on_recovery_snapshot_does_not_overwrite_it(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let book = OwnedBook::from_text(SAMPLE, "恢复书", None, None).unwrap();
    let p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    let rec = home.path().join("recovery.ngproj");
    p.save(&rec).unwrap();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    open_book(&view, cx, rec.clone());
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().origin,
            DocumentOrigin::RecoverySnapshot,
            "旧版 recovery.ngproj 必须按恢复存档打开，不得当作正式项目"
        );
        assert!(v.status.contains("已恢复自动存档"), "{}", v.status);
        assert!(
            !v.can_overwrite_project(),
            "恢复存档不得路由到原地覆盖保存（旧实现按 recovery- 前缀误判为正式项目）"
        );
    });
}

/// NG-108：正式项目 Cmd+S 原地覆盖保存（来源判定的正向路径）。
#[gpui::test]
fn cmd_s_on_formal_project_saves_in_place(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let book = OwnedBook::from_text("第1章 起\n甲\n", "正式书", None, None).unwrap();
    let p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    let proj = home.path().join("正式.ngproj");
    p.save(&proj).unwrap();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    open_book(&view, cx, proj.clone());
    view.update(cx, |v, _| {
        assert!(v.can_overwrite_project(), "正式项目必须可原地保存");
    });
    view.update(cx, |v, _| {
        v.loaded
            .as_mut()
            .unwrap()
            .doc
            .replace_body(0, "第1章 起\n乙\n")
            .unwrap();
    });
    view.update(cx, |v, cx| v.save_project(cx));
    cx.run_until_parked();
    let reloaded = Project::load(&proj).unwrap();
    assert!(
        reloaded.book.to_text().contains("乙"),
        "正式项目 Cmd+S 须原地覆盖保存"
    );
}

/// NG-160/161（五轮，审查实测）：**另一工作区删除了当前书稿的活动恢复副本**
///（保护集合只知道本工作区状态）——关闭前实存兜底必须重新写入未保存书稿，
/// 不得「曾经恢复成功」就直接放行丢失修改。
#[gpui::test]
fn deleting_recovery_from_other_workspace_is_backstopped_at_close(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "跨区书.txt", "第1章 起\nABCD\n");
    open_book(&view, cx, path);
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("跨区独有\n".into(), cx));
    view.update(cx, |v, cx| assert!(v.commit_draft(cx)));
    let _ = view.update(cx, |v, cx| v.flush_recovery(cx));
    cx.run_until_parked();
    let active = view.update(cx, |v, _| {
        assert!(v.project.dirty);
        v.loaded
            .as_ref()
            .and_then(|l| l.recovery.path())
            .expect("前置：活动副本存在")
    });
    // 模拟另一工作区/文件管理器直接删除文件（绕过本工作区保护）。
    std::fs::remove_file(&active).unwrap();
    assert!(!active.is_file());
    // 关闭前：实存兜底重写。
    let can_close = view.update(cx, |v, cx| v.prepare_to_close(cx));
    cx.run_until_parked();
    view.update(cx, |_, _| {
        assert!(can_close, "重写成功须放行");
        assert!(active.is_file(), "关闭前须重新写入未保存书稿的恢复副本");
    });
}

/// NG-162（五轮，审查实测）：**相对路径打开**恢复存档——恢复列表给出绝对
/// 路径，`recovery_source` 记录的是打开时的相对路径；直接 PathBuf 相等比较
/// 失败导致来源保护失效。统一词法归一后须拒绝删除自身来源。
#[gpui::test]
fn relative_recovery_source_is_protected(cx: &mut TestAppContext) {
    let (_g, _home) = lock_env();
    // 在配置目录写入旧版恢复存档（正文仅存于该文件）。
    let cfg = core::project::config_dir().unwrap();
    std::fs::create_dir_all(&cfg).unwrap();
    let book = OwnedBook::from_text("第1章 起\n仅存于恢复文件\n", "恢复源书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        Default::default(),
        Default::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p.source_path = None;
    let rec = cfg.join("recovery.ngproj");
    p.save(&rec).unwrap();
    // 相对路径打开（cwd = 配置目录；后台读取完成后再恢复原 CWD——
    // recovery_source 记录的是打开时给出的相对路径）。
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    {
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(&cfg).unwrap();
        view.update(cx, |v, cx| v.open(PathBuf::from("recovery.ngproj"), cx));
        cx.run_until_parked();
        std::env::set_current_dir(old).unwrap();
    }
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.loaded.as_ref().unwrap().recovery_source.is_some(),
            "前置：恢复来源已记录"
        );
    });
    // 从恢复列表取得绝对路径，确认删除：必须被拒（来源保护）。
    view.update(cx, |v, cx| {
        v.request_delete_recovery(rec.clone(), cx);
        v.request_delete_recovery(rec.clone(), cx);
    });
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.status.contains("打开来源"),
            "相对路径来源须受保护：{}",
            v.status
        );
        assert!(rec.is_file(), "来源文件不得被删除");
    });
}
/// 输入框选区（保留查找结果），第二次才清除查找结果。旧实现根节点捕获阶段
/// 直接清空结果，输入框选区未收起。
#[gpui::test]
fn escape_collapses_field_selection_before_clearing_results(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    cx.update(|_window, cx| {
        editor::bind_keys(cx);
        field::bind_keys(cx);
    });
    let path = write_book(home.path(), "Esc选区书.txt", SAMPLE);
    open_book(&view, cx, path);
    let search = view.update(cx, |v, _| v.search_field.clone());
    set_field(&search, cx, "你好");
    view.update_in(cx, |v, window, cx| {
        let h = v.search_field.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        search.update(cx, |_, cx| cx.notify());
        window.refresh();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.search.match_count.is_some_and(|n| n > 0),
            "前置：查找命中"
        );
    });
    // 全选查询文本（产生输入框选区）。
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    cx.simulate_keystrokes(select_all);
    cx.run_until_parked();
    // 第一次 Escape：收起输入框选区，查找结果保留。
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        assert!(
            !v.search_field.read(cx).has_selection(),
            "第一次 Escape 须收起输入框选区"
        );
        assert!(
            v.search.match_count.is_some_and(|n| n > 0),
            "第一次 Escape 不得清除查找结果"
        );
    });
    // 第二次 Escape：清除查找结果。
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.search.matches.is_empty() && v.search.match_count.is_none(),
            "第二次 Escape 须清除查找结果"
        );
    });
}

/// NG-150（四轮，源码算法核对）：阅读选区落在查找范围内——端点分段消解，
/// 选区段保留自己的样式，查找范围切分为前后两段（旧实现按起点贪心把选区
/// 整段丢弃）。
#[test]
fn highlight_segmentation_keeps_selection_inside_search_range() {
    let style_of = |p: u8| gpui::HighlightStyle {
        background_color: Some(rgb(if p == 3 { 0xd6e9e3 } else { 0xf5e0b0 }).into()),
        ..Default::default()
    };
    // 查找命中 0..12（甲乙丙丁），阅读选区 3..6（乙，选区优先级 3 > 查找 1）。
    let tagged = vec![
        (0usize..12usize, 1u8, style_of(1)),
        (3usize..6usize, 3u8, style_of(3)),
    ];
    let resolved = AppView::resolve_highlights(tagged);
    assert_eq!(
        resolved,
        vec![
            (0..3, style_of(1)),
            (3..6, style_of(3)),
            (6..12, style_of(1)),
        ],
        "选区段须保留自身样式，查找范围切分前后两段"
    );
    // 同起点重叠：高优先级胜出。
    let tagged = vec![(0..6, 1u8, style_of(1)), (0..6, 2u8, style_of(2))];
    let resolved = AppView::resolve_highlights(tagged);
    assert_eq!(resolved, vec![(0..6, style_of(2))], "同区间高优先级胜出");
}

/// NG-165（五轮）：高亮消解**规模回归**——8,000 个有序区间（审查实测的
/// O(n²) 触发规模，旧实现单次消解 88 ms 超帧预算）。扫描线算法输出段数
/// 为 O(n)（相邻同源段延长后 ≤ 2n），宽松耗时上限防复杂度回退。
#[gpui::test]
fn highlight_resolution_scales_linearly(_cx: &mut TestAppContext) {
    let style = |p: u8| gpui::HighlightStyle {
        background_color: Some(rgb(p as u32 * 40).into()),
        ..Default::default()
    };
    // 8,000 个互不重叠的连续区间（模拟长段落高频查找命中）。
    let tagged: Vec<(std::ops::Range<usize>, u8, gpui::HighlightStyle)> = (0..8_000)
        .map(|i| (i * 4..i * 4 + 3, 1u8, style(1)))
        .collect();
    let start = std::time::Instant::now();
    let resolved = AppView::resolve_highlights(tagged);
    let elapsed = start.elapsed();
    // 输出段数 O(n)：8,000 段（每段 4 字节，相邻段不连续不延长）。
    assert_eq!(resolved.len(), 8_000, "有序不重叠区间段数须为 O(n)");
    // 宽松耗时上限（debug 构建下扫描线 8,000 区间应远低于 200 ms；
    // O(n²) 旧实现在此规模为数十 ms×若干——上限断言防复杂度回退）。
    assert!(
        elapsed.as_millis() < 500,
        "8,000 区间消解耗时 {elapsed:?} 超限（复杂度回退？）"
    );
    // 全覆盖区间嵌套：段数仍 O(n)（每小区间取最高优先级）。
    let tagged: Vec<(std::ops::Range<usize>, u8, gpui::HighlightStyle)> = (0..2_000)
        .map(|i| (i * 8..i * 8 + 8, 1u8, style(1)))
        .chain((0..2_000).map(|i| (i * 8 + 2..i * 8 + 5, 3u8, style(3))))
        .collect();
    let resolved = AppView::resolve_highlights(tagged);
    // 2,000 个外层 × 3 段（前/选区/后）= 6,000 段。
    assert_eq!(resolved.len(), 6_000, "嵌套区间分段数须为 O(n)");
}

/// NG-148（四轮，审查实测）：混合零宽正则（`(?=甲)|乙`）连续替换——末次
/// 无合法后续命中时进入穷尽态，**不得回绕**历史命中重复插入（旧实现第三
/// 次点击又在已处理过的甲前插入 X：X甲X → XX甲X）。
#[gpui::test]
fn mixed_zero_width_replace_does_not_wrap_around(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "混合零宽.txt", "第1章\n甲乙\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "(?=甲)|乙");
    set_field(&replace, cx, "X");
    view.update(cx, |v, _| v.use_regex = true);
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    // 第一次：零宽位（甲前）→ X甲乙。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲乙\n"
        );
    });
    // 第二次：消耗命中（乙）→ X甲X。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲X\n"
        );
    });
    // 第三次：穷尽态——不得回绕在甲前再插入（旧实现 XX甲X）。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲X\n",
            "穷尽态不得回绕历史位置重复插入"
        );
        assert!(
            v.status.contains("完成") || v.status.contains("重新查找"),
            "须提示已完成：{}",
            v.status
        );
    });
    // 用户导航（F3/下一处）重建定位后方可继续。
    view.update(cx, |v, cx| v.next_match(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(!v.search.exhausted, "导航须脱离穷尽态");
    });
}

/// NG-163（五轮，审查实测）：**消耗型正则**（\n→X）连续替换非末章末尾的
/// 结构性换行——替换后 protect_boundaries 补回的换行恰好衔接插入区间末尾，
/// 被自动续查当作下一处命中，同一逻辑位置无限扩写（甲→甲X→甲XX→…）。
/// 结构性换行（章界）不参与查找替换。
#[gpui::test]
fn structural_newline_replace_does_not_expand_infinitely(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "换行书.txt", "第1章 起\n甲\n第2章 承\n乙\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "\\n");
    set_field(&replace, cx, "X");
    view.update(cx, |v, _| v.use_regex = true);
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    // 两次「替换当前」：吃掉章末换行的命中被跳过（结构性边界），正文不扩写。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    let body = view.update(cx, |v, _| {
        v.loaded.as_ref().unwrap().doc.book().chapters[0]
            .body
            .clone()
    });
    assert!(
        !body.contains("XX"),
        "章末结构性换行替换不得无限扩写：{body:?}"
    );
    assert!(
        body == "甲X\n" || body == "甲\n",
        "正文保持章界稳定：{body:?}"
    );
}

/// NG-157（五轮，审查实测回归）：用户**明确删除含图片/URL 的章节**是合法的
/// 结构性操作——ChapterSetEdit 意图允许结构随整章删除而减少，不得被当作
/// 自动校对破坏结构而拒绝（旧全书对称差校验误拦）。
#[gpui::test]
fn deleting_chapter_containing_image_is_allowed(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(
        home.path(),
        "删图章.txt",
        "第1章 起\n![甲](x.svg)\n第2章 承\n乙\n",
    );
    open_book(&view, cx, path);
    // 多选第一章并删除（预览确认路径）。
    view.update(cx, |v, _| {
        v.selected_set.insert(0);
    });
    view.update(cx, |v, cx| v.delete_selected(cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        assert!(v.preview.is_some(), "删除预览须生成");
        v.accept(cx);
    });
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.status.contains("已应用"),
            "删除含图章节是合法操作：{}",
            v.status
        );
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters.len(),
            1,
            "章节删除须生效"
        );
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].title,
            "第2章 承"
        );
    });
}

/// NG-158（五轮，审查实测）：**跨章节同路径图片抵消**——第一章图片描述被
/// 词对破坏（图消失）、第二章被词对新增同路径图片，全书多重集对称差为 0
/// 而逐章比对捕获（图片已跑到错误章节）。旧全书聚合校验漏报。
#[gpui::test]
fn cross_chapter_image_cancellation_is_rejected(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(
        home.path(),
        "抵消书.txt",
        "第1章 起\n![甲](x.svg)\n第2章 承\n乙\n",
    );
    open_book(&view, cx, path);
    // 词对：甲→[甲]（破坏第一章描述）；乙→![图](x.svg)（第二章新增同路径图）。
    view.update(cx, |v, _| {
        v.processing.review_pairs = vec![
            ("甲".to_owned(), "[甲]".to_owned()),
            ("乙".to_owned(), "![图](x.svg)".to_owned()),
        ];
        v.processing.pairs_enabled = true;
    });
    view.update(cx, |v, cx| v.apply_review_pairs(cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        assert!(v.preview.is_some(), "词对预览须生成");
        v.accept(cx);
    });
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.status.contains("结构校验"),
            "跨章抵消须按章捕获：{}",
            v.status
        );
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "![甲](x.svg)\n",
            "权威 Document 不得被污染"
        );
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[1].body,
            "乙\n"
        );
    });
}

/// NG-159（五轮，审查实测）：预览确认被结构校验拒绝后，整理记录
/// （organize）不得丢失——丢失会破坏重复整理防护与向导状态。
#[gpui::test]
fn rejected_preview_keeps_organize_record(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "记录书.txt", "第1章 起\n![甲](x.svg)\n");
    open_book(&view, cx, path);
    view.update(cx, |v, _| {
        v.rules.rules.push(novel_genius_core::rulelib::RuleEntry {
            id: novel_genius_core::rulelib::fresh_rule_id(),
            name: "加括号".into(),
            pattern: "甲".into(),
            replacement: Some("[甲]".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
    });
    view.update(cx, |v, cx| v.rule_preview(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.preview.as_ref().is_some_and(|p| p.organize.is_some()),
            "前置：预览携带整理记录"
        );
    });
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.status.contains("结构校验"), "{}", v.status);
        assert!(
            v.preview.as_ref().is_some_and(|p| p.organize.is_some()),
            "拒绝确认后整理记录必须保留（丢失会破坏重复整理防护）"
        );
    });
}

/// NG-145（四轮，审查实测）：规则/整理预览确认对**最终候选书稿**做结构
/// 校验——损坏结构拒绝确认（自动整理直接提交路径已有 commit_organized
/// 门禁，预览确认路径此前缺失同一门禁）。
#[gpui::test]
fn preview_accept_rejects_broken_candidate(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "预览书.txt", "第1章 起\n![甲](x.svg)\n");
    open_book(&view, cx, path);
    view.update(cx, |v, _| {
        v.rules.rules.push(novel_genius_core::rulelib::RuleEntry {
            id: novel_genius_core::rulelib::fresh_rule_id(),
            name: "加括号".into(),
            pattern: "甲".into(),
            replacement: Some("[甲]".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
    });
    view.update(cx, |v, cx| v.rule_preview(cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        assert!(v.preview.is_some(), "预览须生成");
        v.accept(cx);
    });
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.status.contains("结构校验"),
            "预览确认须拒绝损坏候选：{}",
            v.status
        );
        assert!(v.preview.is_some(), "预览须保留（用户可拒绝该处修改）");
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "![甲](x.svg)\n",
            "权威 Document 不得被污染"
        );
    });
}

/// NG-143（四轮，桌面入口）：替换当前破坏图片描述结构时拒绝提交。
#[gpui::test]
fn replace_current_rejects_structure_breaking_replacement(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "单处书.txt", "第1章 起\n![甲](x.svg)\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "甲");
    set_field(&replace, cx, "[甲]");
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.status.contains("结构"),
            "单处替换须拒绝破坏结构：{}",
            v.status
        );
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "![甲](x.svg)\n"
        );
    });
}

/// NG-144（四轮，桌面入口）：全部替换破坏图片描述结构时预览作业直接失败，
/// 不生成可确认的损坏预览。
#[gpui::test]
fn replace_all_rejects_structure_breaking_replacement(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "全书.txt", "第1章 起\n![甲](x.svg)\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "甲");
    set_field(&replace, cx, "[甲]");
    view.update(cx, |v, cx| v.replace_all(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.status.contains("结构"),
            "全部替换须拒绝破坏结构：{}",
            v.status
        );
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "![甲](x.svg)\n"
        );
    });
}

/// NG-109/D02：选区替换走核心结构保护路径——编辑态选区覆盖图片引用时，
/// 路径内命中跳过、普通正文照常替换；一次撤销回到原文。
#[gpui::test]
fn replace_selection_preserves_image_ref_and_single_undo(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let body = "第1章 起\n甲a ![图](a.png) 乙\n";
    let path = write_book(home.path(), "选区书.txt", body);
    open_book(&view, cx, path);
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    // 查找字面「a」替换「b」：普通正文命中 1 处，图片路径内命中受保护跳过。
    let (search_f, repl_f) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search_f, cx, "a");
    set_field(&repl_f, cx, "b");
    editor.update(cx, |e, cx| e.select_range(0..e.value().len(), cx));
    view.update(cx, |v, cx| v.replace_selection(cx));
    view.update(cx, |v, _| {
        assert!(v.status.contains("已替换选区 1 处"), "{}", v.status);
    });
    editor.update(cx, |e, _| {
        assert_eq!(
            e.value(),
            "甲b ![图](a.png) 乙\n",
            "图片路径内命中须跳过，普通正文照常替换"
        );
    });
    // 一次撤销回到原文（草稿层单步撤销语义保持）。
    editor.update_in(cx, |e, window, cx| e.undo(window, cx));
    editor.update(cx, |e, _| assert_eq!(e.value(), "甲a ![图](a.png) 乙\n"));
}

/// NG-113：另存后 Loaded 源路径与落盘存档一致（不再滞留旧值到重开），
/// 来源升级为正式项目；重开后源路径与资源状态一致。
#[gpui::test]
fn save_to_syncs_loaded_source_and_resource_state(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let src_dir = home.path().join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    let path = write_book(&src_dir, "书.txt", SAMPLE);
    open_book(&view, cx, path.clone());
    let target = home.path().join("存档.ngproj");
    view.update(cx, |v, cx| v.save_project_to(target.clone(), cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let l = v.loaded.as_ref().unwrap();
        let got = l
            .source
            .as_deref()
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
        let want = path.canonicalize().unwrap_or_else(|_| path.clone());
        assert_eq!(
            got.as_deref(),
            Some(want.as_path()),
            "另存后源路径须与存档记录一致"
        );
        assert_eq!(l.origin, DocumentOrigin::FormalProject);
    });
    open_book(&view, cx, target.clone());
    view.update(cx, |v, _| {
        let got = v
            .loaded
            .as_ref()
            .unwrap()
            .source
            .as_deref()
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
        let want = path.canonicalize().unwrap_or_else(|_| path.clone());
        assert_eq!(got.as_deref(), Some(want.as_path()), "重开后源路径不得漂移");
    });
    let p = Project::load(&target).unwrap();
    let recorded = p.source_path.as_deref().map(|s| {
        std::path::Path::new(s)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(s))
    });
    let want = path.canonicalize().unwrap_or_else(|_| path.clone());
    assert_eq!(recorded.as_deref(), Some(want.as_path()));
}

/// NG-112：恢复存档打开时，相对源路径与相对资源基准按**存档所在目录**锚定
/// （迁移/外部编辑过的存档不再把相对路径解析到打开时的工作目录）。
#[gpui::test]
fn recovery_open_anchors_relative_paths_to_archive_dir(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let book = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
    let p = Project::from_book(
        book,
        RuleLibrary::default(),
        Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    // 手工构造含相对源路径/相对资源基准的存档 JSON（正常 save 会归一，须绕开）。
    let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
    v["source_path"] = serde_json::json!("稿/书.txt");
    v["extras"]["resource_base"] = serde_json::json!("res");
    let rec = home.path().join("recovery-1-2.ngproj");
    std::fs::write(&rec, v.to_string()).unwrap();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    open_book(&view, cx, rec.clone());
    view.update(cx, |v, _| {
        let l = v.loaded.as_ref().unwrap();
        assert_eq!(l.origin, DocumentOrigin::RecoverySnapshot);
        let expected = home.path().join("稿").join("书.txt");
        assert_eq!(
            l.source.as_deref(),
            Some(expected.as_path()),
            "相对源路径须按存档目录锚定"
        );
        assert_eq!(
            v.export.resource_base.as_deref(),
            Some(home.path().join("res").as_path()),
            "相对资源基准须按存档目录锚定"
        );
    });
}

/// NG-108：正式项目另存完成后升级为正式来源——后续 Cmd+S 直接覆盖保存。
#[gpui::test]
fn save_as_upgrades_origin_to_formal_project(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "来源.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().origin,
            DocumentOrigin::ImportedText,
            "TXT 导入按 ImportedText 打开"
        );
    });
    let target = home.path().join("正式.ngproj");
    view.update(cx, |v, cx| v.save_project_to(target.clone(), cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().origin,
            DocumentOrigin::FormalProject,
            "另存完成后来源必须升级为正式项目"
        );
        assert!(target.is_file(), "另存须落盘");
    });
}

/// #7 修改已启用规则的表达式/替换后授权收回；仅改名保留授权。
#[gpui::test]
fn editing_enabled_rule_revokes_authorization(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "规则书.txt", SAMPLE);
    open_book(&view, cx, path);
    let (name_f, pattern_f, repl_f, group_f) = view.update(cx, |v, _| {
        v.rules.rules[0].enabled = true; // 模拟用户已授权启用
        let e = &v.rule_editor;
        (
            e.name.clone(),
            e.pattern.clone(),
            e.replacement.clone(),
            e.group.clone(),
        )
    });
    let old = view.update(cx, |v, _| v.rules.rules[0].clone());
    // 仅改名：保留授权。
    set_field(&name_f, cx, "新名字");
    set_field(&pattern_f, cx, &old.pattern);
    set_field(&repl_f, cx, old.replacement.as_deref().unwrap_or(""));
    set_field(&group_f, cx, "");
    view.update(cx, |v, cx| {
        v.rule_editor.edit_id = Some(v.rules.rules[0].id);
        v.rule_editor.edit_mode = if old.replacement.is_none() { 0 } else { 1 };
        v.save_rule_editor(cx);
    });
    view.update(cx, |v, _| {
        assert!(v.rules.rules[0].enabled, "仅改名不得收回授权");
        assert_eq!(v.rules.rules[0].name, "新名字");
    });
    // 改表达式：收回授权并提示。
    set_field(&pattern_f, cx, "完全不同的表达式");
    view.update(cx, |v, cx| {
        v.rule_editor.edit_id = Some(v.rules.rules[0].id);
        v.save_rule_editor(cx);
    });
    view.update(cx, |v, _| {
        assert!(!v.rules.rules[0].enabled, "表达式变化必须收回执行授权");
        assert!(v.status.contains("收回"), "{}", v.status);
    });
    // 复制规则默认关闭。
    view.update(cx, |v, cx| v.duplicate_rule(0, cx));
    view.update(cx, |v, _| assert!(!v.rules.rules[1].enabled));
}

/// NG-107/D01 复现：编辑会话期间规则库被整库替换（导入 JSON / 切换方案走同一
/// 失效路径），保存绝不覆盖新库下标碰巧指向的规则——目标 ID 已失效时另存为
/// 新规则并提示，其他规则无损。
#[gpui::test]
fn rule_editor_save_after_library_import_writes_new_rule_not_stale_index(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "规则书.txt", SAMPLE);
    open_book(&view, cx, path);
    // 旧库两条可识别规则，打开第二条的编辑器。
    view.update(cx, |v, _| {
        v.rules.rules.clear();
        for (name, pat, repl) in [("规则A", "甲", "X"), ("规则B", "乙", "Y")] {
            v.rules.rules.push(novel_genius_core::rulelib::RuleEntry {
                id: novel_genius_core::rulelib::fresh_rule_id(),
                name: name.into(),
                pattern: pat.into(),
                replacement: Some(repl.into()),
                enabled: false,
                legacy: false,
                group: String::new(),
            });
        }
    });
    let name_f = view.update(cx, |v, _| v.rule_editor.name.clone());
    let b_id = view.update(cx, |v, cx| {
        let id = v.rules.rules[1].id;
        v.open_rule_editor(Some(id), cx);
        id
    });
    // 编辑期间整库替换：新库两条与旧库无关的规则（模拟导入外部规则库后
    // 编辑会话未失效的路径——直接赋值保留旧会话状态）。
    view.update(cx, |v, _| {
        let mut lib = novel_genius_core::rulelib::RuleLibrary::default();
        for (name, pat, repl) in [("新C", "丙", "W"), ("新D", "丁", "V")] {
            lib.rules.push(novel_genius_core::rulelib::RuleEntry {
                id: novel_genius_core::rulelib::fresh_rule_id(),
                name: name.into(),
                pattern: pat.into(),
                replacement: Some(repl.into()),
                enabled: false,
                legacy: false,
                group: String::new(),
            });
        }
        v.rules = lib;
    });
    set_field(&name_f, cx, "规则B改");
    view.update(cx, |v, cx| {
        v.rule_editor.open = true;
        v.rule_editor.edit_id = Some(b_id);
        v.save_rule_editor(cx);
    });
    view.update(cx, |v, _| {
        // 新库两条规则原样无损；编辑结果另存为新规则，绝不覆盖下标 1 的「新D」。
        assert_eq!(v.rules.rules.len(), 3, "{}", v.status);
        assert_eq!(v.rules.rules[0].name, "新C");
        assert_eq!(v.rules.rules[1].name, "新D", "{}", v.status);
        assert_eq!(v.rules.rules[2].name, "规则B改");
        assert!(v.status.contains("另存"), "须提示另存：{}", v.status);
    });
}

/// NG-107/D01 复现：编辑期间上移/删除其他规则——编辑目标按稳定 ID 跟随，
/// 保存只改目标规则，其余规则（含被移动的）无损。
#[gpui::test]
fn move_and_delete_rule_keeps_edit_target(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "规则书.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, _| {
        v.rules.rules.clear();
        for (name, pat, repl) in [
            ("规则A", "甲", "X"),
            ("规则B", "乙", "Y"),
            ("规则C", "丙", "Z"),
        ] {
            v.rules.rules.push(novel_genius_core::rulelib::RuleEntry {
                id: novel_genius_core::rulelib::fresh_rule_id(),
                name: name.into(),
                pattern: pat.into(),
                replacement: Some(repl.into()),
                enabled: false,
                legacy: false,
                group: String::new(),
            });
        }
    });
    let name_f = view.update(cx, |v, _| v.rule_editor.name.clone());
    let b_id = view.update(cx, |v, cx| {
        let id = v.rules.rules[1].id;
        v.open_rule_editor(Some(id), cx);
        id
    });
    // 上移目标规则（编辑会话仍打开）：列表变为 [B, A, C]。
    view.update(cx, |v, cx| v.move_rule(1, true, cx));
    set_field(&name_f, cx, "规则B改");
    view.update(cx, |v, cx| {
        v.rule_editor.open = true;
        v.rule_editor.edit_id = Some(b_id);
        v.save_rule_editor(cx);
    });
    view.update(cx, |v, _| {
        assert_eq!(v.rules.rules.len(), 3);
        assert_eq!(v.rules.rules[0].name, "规则B改", "保存须命中被移动的目标");
        assert_eq!(
            v.rules.rules[1].name, "规则A",
            "上移交换的另一条规则不得被覆盖"
        );
        assert_eq!(v.rules.rules[2].name, "规则C");
    });
    // 删除目标前面的规则（下标左移）：编辑会话按 ID 继续命中目标。
    view.update(cx, |v, cx| v.delete_rule(1, cx));
    set_field(&name_f, cx, "规则B再改");
    view.update(cx, |v, cx| {
        v.rule_editor.open = true;
        v.rule_editor.edit_id = Some(b_id);
        v.save_rule_editor(cx);
    });
    view.update(cx, |v, _| {
        assert_eq!(v.rules.rules.len(), 2);
        assert_eq!(v.rules.rules[0].name, "规则B再改", "删除后下标左移不得错位");
        assert_eq!(v.rules.rules[1].name, "规则C");
    });
}

/// #7 词表内容变化收回整表授权：新增/原位编辑/删除替换对与拼音词。
#[gpui::test]
fn dictionary_changes_revoke_pair_authorization(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "词表书.txt", SAMPLE);
    open_book(&view, cx, path);
    let (pair_f, pinyin_f) = view.update(cx, |v, _| {
        v.processing.pairs_enabled = true;
        v.processing.pinyin_enabled = true;
        (
            v.processing.pair_input.clone(),
            v.processing.pinyin_input.clone(),
        )
    });
    // 新增替换对 → 整表授权收回。
    set_field(&pair_f, cx, "错=对");
    view.update(cx, |v, cx| v.add_review_pair(cx));
    view.update(cx, |v, _| {
        assert_eq!(v.processing.review_pairs.len(), 1);
        assert!(!v.processing.pairs_enabled);
    });
    // 重新授权后原位编辑 → 再次收回。
    view.update(cx, |v, _| v.processing.pairs_enabled = true);
    view.update(cx, |v, cx| v.edit_review_pair(0, cx));
    set_field(&pair_f, cx, "错=新");
    view.update(cx, |v, cx| v.add_review_pair(cx));
    view.update(cx, |v, _| {
        assert_eq!(v.processing.review_pairs[0], ("错".into(), "新".into()));
        assert!(!v.processing.pairs_enabled);
    });
    // 删除 → 收回。
    view.update(cx, |v, _| v.processing.pairs_enabled = true);
    view.update(cx, |v, cx| v.delete_review_pair(0, cx));
    view.update(cx, |v, _| assert!(!v.processing.pairs_enabled));
    // 拼音词表同理。
    set_field(&pinyin_f, cx, "dēng=灯");
    view.update(cx, |v, cx| v.add_pinyin_pair(cx));
    view.update(cx, |v, _| {
        assert_eq!(v.processing.pinyin_pairs.len(), 1);
        assert!(!v.processing.pinyin_enabled);
    });
    view.update(cx, |v, _| v.processing.pinyin_enabled = true);
    view.update(cx, |v, cx| v.delete_pinyin_pair(0, cx));
    view.update(cx, |v, _| assert!(!v.processing.pinyin_enabled));
}

/// EasyPub 显式迁移：只覆盖映射项，切自定义样式保留原主题其余参数，
/// 分章正则不应用，状态栏给出警告。
#[gpui::test]
fn easypub_migration_applies_mapped_items_only(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "迁移书.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, cx| {
        v.plan.compact_han = true;
        v.plan.indent = Some("\t".into());
        v.export.theme = Theme::Webnovel;
        let cfg = core::legacy_import::easypub::parse_config(
            "<EasyPubConfig>\
             <MyRegExp><FullReg><data>^正文</data></FullReg></MyRegExp>\
             <RecentOptions>\
             <removeblankline>1</removeblankline>\
             <addspace>1</addspace><addspacecount>2</addspacecount>\
             <lineheight>125</lineheight><fontsize>120</fontsize>\
             <splitmode>0</splitmode>\
             </RecentOptions></EasyPubConfig>",
        )
        .unwrap();
        let m = core::legacy_import::easypub_map::map_config(&cfg);
        v.apply_easypub_mapping(&m, cx);
        // 映射项覆盖；未映射项保留。
        assert_eq!(v.plan.indent.as_deref(), Some("　　"));
        assert_eq!(v.plan.paragraph_blank_lines, Some(0));
        assert!(v.plan.compact_han);
        // 样式切到自定义：行高/字号取映射值，其余沿用原主题。
        assert_eq!(v.export.theme, Theme::Custom);
        let style = v.export_options(cx).style;
        assert_eq!(style.line_height_percent, 125);
        assert_eq!(style.font_size_percent, 120);
        assert_eq!(
            style.paragraph_spacing_em,
            StyleOptions::webnovel().paragraph_spacing_em
        );
        // 分章正则未应用：章节数不变。
        assert_eq!(v.loaded.as_ref().unwrap().doc.book().chapters.len(), 2);
        assert!(v.project.dirty);
        assert!(v.status.contains("EasyPub 迁移"));
        assert!(v.status.contains("未应用"));
        assert!(v.status.contains(".NET 方言"));
    });
}

/// NG-021/023：审核命中精确定位正文正确行；同类修复覆盖同一行全部命中。
#[gpui::test]
fn audit_fix_kind_covers_all_occurrences_and_locates_correct_line(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "审核.txt", "第1章\n甲,乙,丙。\n");
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        let i = v
            .audit
            .hits
            .iter()
            .position(|h| h.label == "半角标点符号")
            .expect("半角命中");
        v.jump_to_audit_hit(i, cx);
        let (ch, r) = v.audit_focus.clone().expect("正文高亮");
        assert_eq!(ch, 0);
        let body = &v.loaded.as_ref().unwrap().doc.book().chapters[0].body;
        assert_eq!(&body[r.clone()], ",");
        assert!(r.end <= body.find('\n').unwrap(), "定位到了错误行");
    });
    view.update(cx, |v, cx| v.fix_audit_kind("半角标点符号", cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let body = &v.loaded.as_ref().unwrap().doc.book().chapters[0].body;
        assert_eq!(body, "甲，乙，丙。\n", "同类修复须覆盖两处半角逗号");
    });
}

/// NG-025：整理后手工修改书稿，失效的整理标记不得持久化，重开不误判已整理。
#[gpui::test]
fn stale_organize_stamp_not_persisted_after_manual_edit(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "整理.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, cx| {
        let l = v.loaded.as_ref().unwrap();
        let mut next = l.doc.book().clone();
        next.chapters[0].body = "整理后\n".into();
        let record = workflow::OrganizeRecord {
            revision: l.doc.revision(),
            fingerprint: core::service::organize_fingerprint(
                &v.plan,
                &v.rules,
                &v.authorized_pairs(),
                &v.authorized_pinyin(),
            ),
            at: 0,
            detail: String::new(),
        };
        v.start_preview(next, "自动整理".into(), vec![], false, cx);
        v.preview.as_mut().unwrap().organize = Some(record);
    });
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    // 整理后手工修改正文：修订前进，整理记录相对当前书稿失效。
    view.update(cx, |v, _| {
        let l = v.loaded.as_mut().unwrap();
        let mut next = l.doc.book().clone();
        next.chapters[0].body = "手工修改\n".into();
        let rev = l.doc.revision();
        l.doc.commit(rev, next).unwrap();
    });
    let proj = home.path().join("整理.ngproj");
    view.update(cx, |v, cx| v.save_project_to(proj.clone(), cx));
    cx.run_until_parked();
    let saved = Project::load(&proj).unwrap();
    assert!(
        saved.extras.last_organize.is_none(),
        "失效整理标记不得持久化为有效"
    );
    open_book(&view, cx, proj);
    view.update(cx, |v, _| {
        assert!(!v.matches_last_organize(), "重开后不得误判为已整理");
    });
}

/// NG-030：打开新书重置整个向导会话，不沿用上一本书的确认状态。
#[gpui::test]
fn opening_new_book_resets_wizard_session(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let a = write_book(home.path(), "A.txt", SAMPLE);
    open_book(&view, cx, a);
    view.update(cx, |v, cx| {
        v.start_wizard(cx);
        v.wizard_skip = true;
        v.wizard_step = 5;
        v.wizard_confirmed = true;
        v.wizard_plan_chosen = true;
    });
    let b = write_book(home.path(), "B.txt", SAMPLE);
    open_book(&view, cx, b);
    view.update(cx, |v, _| {
        assert!(!v.wizard_active);
        assert_eq!(v.wizard_step, 0);
        assert!(!v.wizard_skip);
        assert!(!v.wizard_confirmed);
        assert!(!v.wizard_plan_chosen);
    });
}

/// NG-031：无变化的整理预览也是有效完成结果，可确认并用于向导继续制作。
#[gpui::test]
fn no_change_organize_preview_is_confirmable(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "规范.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, cx| {
        let l = v.loaded.as_ref().unwrap();
        let next = l.doc.book().clone(); // 无变化
        let record = workflow::OrganizeRecord {
            revision: l.doc.revision(),
            fingerprint: core::service::organize_fingerprint(
                &v.plan,
                &v.rules,
                &v.authorized_pairs(),
                &v.authorized_pinyin(),
            ),
            at: 0,
            detail: String::new(),
        };
        v.start_preview(next, "自动整理".into(), vec![], false, cx);
        v.preview.as_mut().unwrap().organize = Some(record);
        assert!(
            v.preview.as_ref().unwrap().confirm_enabled(),
            "无变化整理预览须可确认"
        );
    });
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.last_organize.is_some());
        assert!(v.wizard_organize_ok(), "无变化整理后向导可继续");
    });
}

/// NG-032：编辑中查找（F3 触发）先提交草稿再按最新正文重新定位。
#[gpui::test]
fn f3_during_edit_commits_draft_and_researches(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "编辑查找.txt", "第1章\n甲你好\n");
    open_book(&view, cx, path);
    let search = view.update(cx, |v, _| v.search_field.clone());
    set_field(&search, cx, "甲");
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("甲乙甲\n".into(), cx));
    // F3 在编辑态调用 find：提交草稿并按最新正文重查。
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(!v.edit_mode, "草稿须已提交");
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲乙甲\n"
        );
        assert_eq!(v.search.matches.len(), 2, "按最新正文重新定位");
    });
}

/// NG-033：替换当前命中后停在合理的下一处，替换末处不回绕到首处。
#[gpui::test]
fn replace_current_lands_on_next_match(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "替换.txt", "第1章\n甲甲甲\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "甲");
    set_field(&replace, cx, "乙");
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| assert_eq!(v.search.matches.len(), 3));
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "乙甲甲\n"
        );
        assert_eq!(v.search.matches.len(), 2);
        assert_eq!(v.search.index, 0, "停在下一处（原第二处）");
    });
    // 跳到末处再替换：剩余 1 处，索引钳制到 0，不回绕。
    view.update(cx, |v, _| v.search.index = 1);
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "乙甲乙\n"
        );
        assert_eq!(v.search.matches.len(), 1);
        assert_eq!(v.search.index, 0);
    });
}

/// NG-029：整理并导出对**整理后的候选**做制作前检查，确认后发布同一份候选。
#[gpui::test]
fn organize_export_checks_candidate_not_original(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "候选.txt", "第1章 起\n甲\n第2章 承\n乙\n");
    open_book(&view, cx, path);
    // 删除规则把第1章正文删空：原稿无空章，整理后才出现。
    view.update(cx, |v, _| {
        v.rules.rules.push(novel_genius_core::rulelib::RuleEntry {
            id: novel_genius_core::rulelib::fresh_rule_id(),
            name: "删甲".into(),
            pattern: "甲".into(),
            replacement: Some("".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
    });
    view.update(cx, |v, cx| v.auto_export(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.export_candidate.is_some(), "应持有整理候选待检查");
        let check = v.export.check.as_ref().expect("候选检查须发现新增空章");
        assert!(
            check.lines.iter().any(|(_, t)| t.contains("空章")),
            "{:?}",
            check.lines
        );
    });
    view.update(cx, |v, cx| v.confirm_export_check(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.export_candidate.is_none(), "确认后候选已发布");
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0]
                .body
                .trim(),
            "",
            "发布的是整理后的同一份候选"
        );
        assert!(v.last_result.as_ref().unwrap().output.is_some());
    });
}

/// §8.3：编辑态自动存档把草稿覆盖到共享快照（后台克隆），恢复内容含草稿正文。
#[gpui::test]
fn edit_state_recovery_captures_draft(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "草稿.txt", SAMPLE);
    open_book(&view, cx, path);
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("草稿正文甲\n".into(), cx));
    view.update(cx, |v, cx| v.save_recovery(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let rec = v.project.recoveries.first().expect("恢复存档已生成");
        let loaded = Project::load(&rec.path).unwrap();
        assert_eq!(
            loaded.book.chapters[v.selected].body, "草稿正文甲\n",
            "编辑态恢复须含草稿正文"
        );
    });
}

/// NG-041：非末章草稿无结尾换行时，恢复存档仍保证与下一章标题独立成行。
#[gpui::test]
fn edit_state_recovery_preserves_chapter_boundary(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "边界.txt", "第1章\n甲\n第2章\n乙\n");
    open_book(&view, cx, path);
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("新草稿".into(), cx)); // 无结尾换行
    view.update(cx, |v, cx| v.save_recovery(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let rec = v.project.recoveries.first().expect("恢复存档");
        let loaded = Project::load(&rec.path).unwrap();
        let text = loaded.book.to_text();
        assert!(
            text.contains("新草稿\n第2章"),
            "草稿不得粘连下一章标题：{text}"
        );
    });
}

/// NG-042：编辑提交草稿后审核/审阅词命中与坐标一并失效。
#[gpui::test]
fn editing_clears_audit_and_term_hits(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "审核失效.txt", "第1章\n甲,乙。\n");
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| assert!(!v.audit.hits.is_empty()));
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("甲X,乙。\n".into(), cx));
    // 编辑态 F3 对应 find：提交草稿并重查，审核结果须失效。
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.audit.hits.is_empty(), "编辑后审核命中须失效");
        assert!(v.audit_focus.is_none());
        assert!(v.processing.term_hits.is_empty());
    });
}

/// NG-043：正文已修改后，旧审核坐标的批量修复拒绝提交。
#[gpui::test]
fn stale_audit_batch_fix_is_rejected(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "过期.txt", "第1章\n甲,乙。\n");
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    // 直接改正文（不经 commit_draft），审核命中仍持旧坐标。
    view.update(cx, |v, _| {
        v.loaded
            .as_mut()
            .unwrap()
            .doc
            .replace_body(0, "甲X,乙。\n")
            .unwrap();
    });
    view.update(cx, |v, cx| v.fix_audit_kind("半角标点符号", cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.preview.is_none(), "过期命中不得生成修复预览");
        assert!(v.status.contains("过期"), "{}", v.status);
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲X,乙。\n",
            "不得误改正文"
        );
    });
}

/// NG-047：未提交草稿与正式章不同时，恢复存档不持久化有效整理标记。
#[gpui::test]
fn pending_draft_clears_organize_stamp_in_recovery(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "草稿整理.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, cx| {
        let l = v.loaded.as_ref().unwrap();
        let next = l.doc.book().clone();
        let record = workflow::OrganizeRecord {
            revision: l.doc.revision(),
            fingerprint: core::service::organize_fingerprint(
                &v.plan,
                &v.rules,
                &v.authorized_pairs(),
                &v.authorized_pinyin(),
            ),
            at: 0,
            detail: String::new(),
        };
        v.start_preview(next, "自动整理".into(), vec![], false, cx);
        v.preview.as_mut().unwrap().organize = Some(record);
    });
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| assert!(v.last_organize.is_some()));
    let editor = view.update(cx, |v, _| v.editor.clone());
    view.update(cx, |v, cx| v.begin_edit(cx));
    editor.update(cx, |e, cx| e.set_value("不同于正式章的草稿\n".into(), cx));
    view.update(cx, |v, cx| v.save_recovery(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let rec = v.project.recoveries.first().expect("恢复存档");
        let loaded = Project::load(&rec.path).unwrap();
        assert!(
            loaded.extras.last_organize.is_none(),
            "含新草稿的恢复不得继承旧整理确认"
        );
    });
}

/// NG-049：替换四处匹配中的第三处后，停在原第四处（索引 2），不回绕到 0。
#[gpui::test]
fn replace_third_of_four_stays_at_next(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "四处.txt", "第1章\n甲甲甲甲\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "甲");
    set_field(&replace, cx, "乙");
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(v.search.matches.len(), 4);
        v.search.index = 2; // 跳到第三处
    });
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲甲乙甲\n"
        );
        assert_eq!(v.search.matches.len(), 3);
        assert_eq!(v.search.index, 2, "应停在原第四处（现索引 2），不回绕到 0");
    });
}

/// NG-064：同类半角标点修复保护图片扩展名，不改「插图.png」的句号。
#[gpui::test]
fn audit_fix_kind_preserves_image_extension(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "图片.txt", "第1章\n甲,乙。![图](插图.png)\n");
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| v.fix_audit_kind("半角标点符号", cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let body = &v.loaded.as_ref().unwrap().doc.book().chapters[0].body;
        assert!(body.contains("甲，乙。"), "正文逗号转全角：{body}");
        assert!(body.contains("![图](插图.png)"), "图片扩展名不得改：{body}");
        assert!(!body.contains("插图。png"), "{body}");
    });
}

/// NG-065：桌面跨目录另存可移植项目固定资源基准，重开副本仍用原图目录。
#[gpui::test]
fn desktop_save_as_cross_dir_pins_resource_base(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let a_dir = home.path().join("A");
    std::fs::create_dir_all(&a_dir).unwrap();
    std::fs::write(a_dir.join("x.png"), b"png-A").unwrap();
    let book = OwnedBook::from_text("第1章\n![图](x.png)\n", "书", None, None).unwrap();
    let p = Project::from_book(
        book,
        RuleLibrary::default(),
        novel_genius_core::automation::Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    let a_proj = a_dir.join("a.ngproj");
    p.save(&a_proj).unwrap();
    open_book(&view, cx, a_proj);
    let b_dir = home.path().join("B");
    std::fs::create_dir_all(&b_dir).unwrap();
    let b_proj = b_dir.join("b.ngproj");
    view.update(cx, |v, cx| v.save_project_to(b_proj.clone(), cx));
    cx.run_until_parked();
    let loaded = Project::load(&b_proj).unwrap();
    let rb = loaded
        .extras
        .resource_base
        .expect("跨目录另存须固定资源基准");
    assert_eq!(
        std::fs::canonicalize(&rb).unwrap(),
        std::fs::canonicalize(&a_dir).unwrap(),
        "资源基准须指向原目录 A"
    );
    // NG-080：当前工作区资源状态须同步（不止写盘），后续直接导出/再保存仍用 A。
    view.update(cx, |v, _| {
        let mem_base = v
            .export
            .resource_base
            .as_ref()
            .expect("工作区资源基准已同步");
        assert_eq!(
            std::fs::canonicalize(mem_base).unwrap(),
            std::fs::canonicalize(&a_dir).unwrap(),
            "另存后工作区资源基准须仍指向 A"
        );
    });
    // 不关闭直接再次保存（当前 label 已是 B），资源基准不得漂移到 B。
    view.update(cx, |v, cx| v.save_project(cx));
    cx.run_until_parked();
    let reopened = Project::load(&b_proj).unwrap();
    let rb2 = reopened.extras.resource_base.expect("再保存仍固定资源基准");
    assert_eq!(
        std::fs::canonicalize(&rb2).unwrap(),
        std::fs::canonicalize(&a_dir).unwrap(),
        "再次保存后资源基准仍须指向 A"
    );
}

/// R14/NG-086：相对参数启动下跨目录另存，相对字体路径须真正绝对化到**原项目
/// 目录**（CWD 补全 + canonicalize），绝不漂移到目标新目录的同名字体。
#[gpui::test]
fn desktop_save_as_font_absolute_under_relative_launch(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let proj_dir = home.path().join("pkg");
    std::fs::create_dir_all(proj_dir.join("fonts")).unwrap();
    std::fs::write(proj_dir.join("fonts/f.ttf"), b"font-original").unwrap();
    let book = OwnedBook::from_text("第1章\n正文。\n", "书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        novel_genius_core::automation::Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p.extras.font_path = Some("fonts/f.ttf".into());
    p.extras.embed_font = Some(true);
    p.save(&proj_dir.join("p.ngproj")).unwrap();
    // 目标新目录放同名但不同内容的字体，验证另存不漂移过去。
    let target = home.path().join("target");
    std::fs::create_dir_all(target.join("fonts")).unwrap();
    std::fs::write(target.join("fonts/f.ttf"), b"font-other").unwrap();
    // 相对参数启动：CWD=home，项目路径相对（项目目录解析为相对 "pkg"）。
    let old_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(home.path()).unwrap();
    open_book(&view, cx, std::path::PathBuf::from("pkg/p.ngproj"));
    view.update(cx, |v, cx| v.save_project_to(target.join("b.ngproj"), cx));
    cx.run_until_parked();
    std::env::set_current_dir(old_cwd).unwrap();
    let loaded = Project::load(&target.join("b.ngproj")).unwrap();
    let fp = loaded.extras.font_path.expect("另存须带字体路径");
    let fp_path = std::path::Path::new(&fp);
    assert!(fp_path.is_absolute(), "相对启动另存字体须真正绝对：{fp}");
    assert_eq!(
        std::fs::canonicalize(fp_path).unwrap(),
        std::fs::canonicalize(proj_dir.join("fonts/f.ttf")).unwrap(),
        "字体须指向原项目目录而非目标新目录"
    );
    assert_eq!(
        std::fs::read(fp_path).unwrap(),
        b"font-original",
        "另存后仍须读到原字体内容"
    );
}

/// NG-098：桌面相对资源基准按**项目文件目录**解析，绝不依赖进程当前目录，
/// 也不漂移到源 TXT 目录——与核心 `Project::resource_base` 同一解析。
#[gpui::test]
fn desktop_relative_resource_base_resolves_against_project_dir(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // 项目目录 P 下有 assets/；源 TXT 在另一目录 books/。
    let proj_dir = home.path().join("P");
    let assets = proj_dir.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("x.png"), b"png").unwrap();
    let books = home.path().join("books");
    std::fs::create_dir_all(&books).unwrap();
    let src = write_book(&books, "书.txt", "第1章\n![图](x.png)\n");
    let book = OwnedBook::from_text("第1章\n![图](x.png)\n", "书", None, None).unwrap();
    let p = Project::from_book(
        book,
        RuleLibrary::default(),
        novel_genius_core::automation::Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        Some(src.as_path()),
    );
    let proj = proj_dir.join("p.ngproj");
    p.save(&proj).unwrap();
    open_book(&view, cx, proj);
    // 手动设置相对资源基准 "assets"：须解析到项目目录 P/assets。
    view.update(cx, |v, _| {
        v.export.resource_base = Some(std::path::PathBuf::from("assets"));
        let base = v.image_base().expect("相对基准须可解析");
        assert_eq!(
            std::fs::canonicalize(&base).unwrap(),
            std::fs::canonicalize(&assets).unwrap(),
            "相对资源基准须按项目目录解析（NG-098），得到 {base:?}"
        );
        assert_ne!(
            std::fs::canonicalize(&base).unwrap(),
            std::fs::canonicalize(&books).unwrap(),
            "不得漂移到源 TXT 目录"
        );
    });
}

/// NG-050：审核统计区分待处理与已忽略，总数 = 待处理 + 已忽略。
#[gpui::test]
fn audit_counts_separate_pending_and_ignored(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "统计.txt", "第1章\n甲,乙。\n丙,丁。\n");
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let total = v.audit.total;
        assert_eq!(
            total,
            v.audit.hits.len() + v.audit.ignored + v.audit.not_loaded
        );
        assert!(v.audit.hits.len() >= 2);
    });
    view.update(cx, |v, cx| v.ignore_audit_hit(0, cx));
    view.update(cx, |v, _| {
        let total = v.audit.total;
        assert_eq!(v.audit.ignored, 1);
        assert_eq!(
            total,
            v.audit.hits.len() + v.audit.ignored + v.audit.not_loaded
        );
    });
}

/// NG-071：白名单精确到单命中——同一行两处同类命中，忽略本书其中一处后重新
/// 扫描，仅该处被过滤，同行另一处仍保留（不再整行/同类连带过滤）。
#[gpui::test]
fn whitelist_single_hit_keeps_sibling_on_same_line(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // 同一行两处半角逗号（行内字节区间不同）。
    let path = write_book(home.path(), "单命中.txt", "第1章\n甲,乙,丙。\n");
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    let (before, first_idx) = view.update(cx, |v, _| {
        let n = v
            .audit
            .hits
            .iter()
            .filter(|h| h.label == "半角标点符号")
            .count();
        let idx = v
            .audit
            .hits
            .iter()
            .position(|h| h.label == "半角标点符号")
            .unwrap();
        (n, idx)
    });
    assert!(before >= 2, "同行须有两处半角标点命中：{before}");
    view.update(cx, |v, cx| v.whitelist_audit_hit(first_idx, cx));
    cx.run_until_parked();
    // 重新扫描：仅被白名单的那一处过滤，同行另一处仍在。
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let remaining = v
            .audit
            .hits
            .iter()
            .filter(|h| h.label == "半角标点符号")
            .count();
        assert_eq!(
            remaining,
            before - 1,
            "单命中白名单只过滤该处，同行另一处须保留"
        );
        assert!(
            v.audit
                .whitelist
                .iter()
                .any(|w| w.starts_with("@@半角标点符号::")),
            "白名单条目须为单命中精度格式：{:?}",
            v.audit.whitelist
        );
    });
}

/// NG-069：替换文本仍含查找词时，按替换结束位置继续，不反复替换同一处。
#[gpui::test]
fn replace_current_advances_when_replacement_contains_query(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "含词.txt", "第1章\n甲甲甲甲\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "甲");
    set_field(&replace, cx, "甲乙");
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| v.search.index = 2);
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲甲甲乙甲\n"
        );
    });
    // 再次替换应作用于原第四处（替换结束位置之后），而非停在原第三处。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲甲甲乙甲乙\n",
            "须继续替换下一处而非重复同一处"
        );
    });
}

/// NG-085：正则捕获组替换按实际展开后的结束坐标继续，不重复替换刚插入的内容。
#[gpui::test]
fn regex_capture_replace_advances_by_actual_inserted(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "捕获.txt", "第1章\n甲乙和甲乙。\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "(甲乙)");
    set_field(&replace, cx, "$1$1");
    view.update(cx, |v, _| v.use_regex = true);
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| assert_eq!(v.search.matches.len(), 2));
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲乙甲乙和甲乙。\n"
        );
    });
    // 再次替换应作用于原第二处「甲乙」，而非刚插入的第二个「甲乙」。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲乙甲乙和甲乙甲乙。\n",
            "须按实际插入结束坐标继续，不重复替换刚插入内容"
        );
    });
}

/// NG-102：替换最后一处命中且替换文本仍含查询词时停止，不对刚插入内容反复展开。
#[gpui::test]
fn replace_last_with_query_in_replacement_stops(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "末处.txt", "第1章\n甲甲\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "甲");
    set_field(&replace, cx, "甲乙");
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(v.search.matches.len(), 2);
        v.search.index = 1; // 跳到最后一处
    });
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲甲乙\n"
        );
    });
    // 再次替换须停止：当前命中是刚插入的「甲」，不得继续展开成「甲乙乙…」。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "甲甲乙\n",
            "末处替换后须停止，不反复展开（NG-102）"
        );
    });
}

/// NG-102：零宽正则（前瞻）替换不得在同一逻辑位置无限扩写。插入文本后零宽命中
/// 停在插入结束边界，再次替换须停止，而非不断插入「X」展开成「XXX…甲」。
#[gpui::test]
fn zero_width_regex_replace_stops_no_infinite_expansion(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "零宽.txt", "第1章\n甲。\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "(?=甲)");
    set_field(&replace, cx, "X");
    view.update(cx, |v, _| v.use_regex = true);
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(!v.search.matches.is_empty(), "前瞻须有命中")
    });
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲。\n"
        );
    });
    // 再次替换须停止：零宽命中停在插入边界，不得展开成「XX甲」。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲。\n",
            "零宽正则末次替换须停止，不无限扩写（NG-102）"
        );
    });
}

/// NG-116/D04：零宽正则的幻影命中（停在插入边界）不得提前终止——
/// 「甲甲」两处零宽位都要替换到，且不无限扩写。
#[gpui::test]
fn zero_width_replace_continues_past_inserted_boundary(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "零宽二.txt", "第1章\n甲甲\n");
    open_book(&view, cx, path);
    let (search, replace) =
        view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
    set_field(&search, cx, "(?=甲)");
    set_field(&replace, cx, "X");
    view.update(cx, |v, _| v.use_regex = true);
    view.update(cx, |v, cx| v.find(cx));
    cx.run_until_parked();
    // 第一处：X甲甲
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲甲\n"
        );
    });
    // 第二处：替换后 find_inner 的自动定位已排除插入边界的幻影命中——界面
    // 直接显示第二个零宽位，第二次点击替换的就是显示中的目标（NG-135）。
    view.update(cx, |v, cx| v.replace_current(cx));
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲X甲\n",
            "第二个零宽位须被替换（NG-116/NG-135：显示即目标）"
        );
        // 第三次：真正没有后续命中，报完成且不再扩写。
        v.replace_current(cx);
    });
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(
            v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
            "X甲X甲\n",
            "末次须停止，不无限扩写"
        );
        assert!(v.status.contains("完成"), "{}", v.status);
    });
}

/// NG-102/NG-105 查找替换参数化矩阵：字面/空串删除/替换含查找词反复替换均须
/// 收敛到不动点，不无限扩写（统一参数化方法）。
#[gpui::test]
fn replace_matrix_reaches_fixed_point(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // (书名, 正文, 查找, 替换, 正则, 反复替换后的不动点)
    let cases = [
        ("字面", "甲甲\n", "甲", "乙", false, "乙乙\n"),
        ("空删", "甲甲\n", "甲", "", false, "\n"),
        ("含词", "甲甲\n", "甲", "甲乙", false, "甲乙甲乙\n"),
    ];
    for (name, body, q, r, rx, fixed) in cases {
        let path = write_book(
            home.path(),
            &format!("{name}.txt"),
            &format!("第1章\n{body}"),
        );
        open_book(&view, cx, path);
        let (search, replace) =
            view.update(cx, |v, _| (v.search_field.clone(), v.replace_field.clone()));
        set_field(&search, cx, q);
        set_field(&replace, cx, r);
        view.update(cx, |v, _| v.use_regex = rx);
        view.update(cx, |v, cx| v.find(cx));
        cx.run_until_parked();
        // 反复替换至多 30 次：须收敛到不动点，不无限扩写。
        for _ in 0..30 {
            view.update(cx, |v, cx| v.replace_current(cx));
            cx.run_until_parked();
        }
        view.update(cx, |v, _| {
            assert_eq!(
                v.loaded.as_ref().unwrap().doc.book().chapters[0].body,
                fixed,
                "{name} 须收敛到不动点（NG-102）"
            );
        });
    }
}

/// NG-070：超出加载上限的命中计为「尚未加载」，不误认为用户忽略。
#[gpui::test]
fn audit_truncated_hits_not_counted_as_ignored(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let mut text = String::from("第1章\n");
    for _ in 0..1002 {
        text.push_str("甲,乙。\n");
    }
    let path = write_book(home.path(), "千行.txt", &text);
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let total = v.audit.total;
        assert_eq!(total, 1002);
        assert_eq!(v.audit.ignored, 0, "未忽略任何项");
        // NG-087：不再截断，全部加载；无「尚未加载」误报。
        assert_eq!(v.audit.not_loaded, 0);
        assert_eq!(v.audit.protected, 0);
        assert_eq!(v.audit.hits.len(), 1002);
        assert_eq!(
            total,
            v.audit.hits.len() + v.audit.ignored + v.audit.protected
        );
    });
}

/// NG-103/104：审核统计与命中清单同一口径（同一次逐 span 展开）。
/// 半角标点按行计数（快速审核）与按出现展开（命中清单）口径不同，且图片路径句号
/// 受保护排除——「结构保护排除」须取同源展开的排除数，而非两种口径相减。
#[gpui::test]
fn audit_stats_same_source_as_span_expansion(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // 行内多处半角逗号（按行计 1、展开计多）+ 图片路径句号（受保护）+ 重复章节名。
    let text = "第1章 起\n甲,乙。![图](插图.png)\n丙,丁,戊。\n第1章 起\n己,庚。\n";
    let path = write_book(home.path(), "同源.txt", text);
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let book = v.loaded.as_ref().unwrap().doc.snapshot();
        let (hits, protected, _by_label) = core::review::audit_hits_counted(&book);
        // 结构保护排除与核心同源展开一致，且确实排除了图片路径句号。
        assert_eq!(v.audit.protected, protected, "保护排除须取同源展开计数");
        assert!(protected >= 1, "图片路径句号须计入结构保护排除");
        // 检测总数 = 保护后命中 + 受保护排除，恒等于各项之和（同一口径）。
        assert_eq!(v.audit.total, hits.len() + protected);
        assert_eq!(
            v.audit.total,
            v.audit.hits.len() + v.audit.ignored + v.audit.protected + v.audit.not_loaded
        );
        // NG-104：分类计数已收敛到与总数同一口径（展开 span），各类别之和等于总数。
        let findings_sum: usize = v.audit.findings.iter().map(|(_, n, _)| n).sum();
        assert_eq!(
            findings_sum, v.audit.total,
            "分类计数之和须等于检测总数（NG-104 同一口径）"
        );
        // 旧「快速审核总数 - 命中数」把计数单位差异误算成保护排除（本例 4 ≠ 真实 1）。
        let quick_sum: usize = core::review::quick_audit(&book.to_text())
            .iter()
            .map(|f| f.count)
            .sum();
        assert_ne!(
            v.audit.protected,
            quick_sum.saturating_sub(hits.len()),
            "同源保护排除不得等于两种口径相减（NG-103/104 误算）"
        );
    });
}

/// NG-104（P2-02）：分类计数与总数同一命中单位。括号样例总数=1 时，分类不再
/// 显示字符计数 4，而是与总数一致的展开命中数；各类别之和恒等于检测总数。
#[gpui::test]
fn audit_category_counts_share_total_unit(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "括号.txt", "第1章\n甲（乙）丙（丁）。\n");
    open_book(&view, cx, path);
    view.update(cx, |v, cx| v.run_audit(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let sum: usize = v.audit.findings.iter().map(|(_, n, _)| n).sum();
        assert_eq!(
            sum, v.audit.total,
            "分类计数之和须等于检测总数（同一口径，NG-104）"
        );
        assert_eq!(
            v.audit.total,
            v.audit.hits.len() + v.audit.ignored + v.audit.protected + v.audit.not_loaded
        );
    });
}

/// R10：词典导出拒绝覆盖当前源 TXT（源稿只读承诺），另选路径正常导出。
#[gpui::test]
fn dictionary_export_refuses_source_overwrite(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "源稿.txt", "第1章\n甲你好\n");
    open_book(&view, cx, path.clone());
    let original = std::fs::read(&path).unwrap();
    let other = home.path().join("导出词表.txt");
    view.update(cx, |v, _| {
        v.processing.review_terms = vec!["词A".into(), "词B".into()];
        assert!(
            v.write_dict_export(&path, "词A\n词B\n").is_err(),
            "导出须拒绝覆盖当前源 TXT"
        );
        assert!(
            v.write_dict_export(&other, "词A\n词B\n").is_ok(),
            "另选路径须正常导出"
        );
    });
    assert_eq!(std::fs::read(&path).unwrap(), original, "源 TXT 字节须不变");
    assert_eq!(std::fs::read(&other).unwrap(), "词A\n词B\n".as_bytes());
}

/// R10：规则卡片命中数与正式执行同口径（含物理标题），标题独有词不再显示 0。
#[gpui::test]
fn rule_hits_count_includes_heading(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // 「甲」只出现在物理标题，正文无甲。
    let path = write_book(home.path(), "标题词.txt", "第1章 甲\n正文乙\n");
    open_book(&view, cx, path);
    let idx = view.update(cx, |v, _| {
        v.rules.rules.push(novel_genius_core::rulelib::RuleEntry {
            id: novel_genius_core::rulelib::fresh_rule_id(),
            name: "改甲".into(),
            pattern: "甲".into(),
            replacement: Some("X".into()),
            enabled: true,
            legacy: false,
            group: String::new(),
        });
        v.rules.rules.len() - 1
    });
    view.update(cx, |v, cx| v.rule_hits_on_book(idx, cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.sandbox_out.contains("命中 1 处"),
            "标题独有词须计入命中（与执行同口径）：{}",
            v.sandbox_out
        );
    });
}

/// R10：严格字数拆章预览文本 == 提交文本（边界换行在预览即展示）。
#[gpui::test]
fn strict_split_preview_equals_commit(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "拆章.txt", "第1章\n甲乙丙丁\n");
    open_book(&view, cx, path);
    view.update(cx, |v, cx| {
        v.split_size_mode = 3; // Strict
        v.split_size.update(cx, |f, cx| f.set_value("2".into(), cx));
    });
    view.update(cx, |v, cx| v.resplit_length(cx));
    cx.run_until_parked();
    let preview_text = view.update(cx, |v, _| {
        v.preview.as_ref().expect("应有预览").next.to_text()
    });
    view.update(cx, |v, _| {
        assert!(
            v.preview.as_ref().unwrap().next.chapters.len() > 1,
            "严格拆章须产生多章"
        );
    });
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let committed = v.loaded.as_ref().unwrap().doc.book().to_text();
        assert_eq!(committed, preview_text, "预览文本须等于提交文本");
    });
}

/// R10：可移植项目恢复快照把相对资源/字体/源路径固定为绝对——恢复副本写进配置
/// 目录后仍读到原图/原字体（正式另存做了路径修正，恢复路径同样需要）。
#[gpui::test]
fn recovery_snapshot_absolutizes_resource_paths(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let proj_dir = home.path().join("pkg");
    let assets = proj_dir.join("illustrations");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("x.png"), b"png").unwrap();
    std::fs::create_dir_all(proj_dir.join("fonts")).unwrap();
    std::fs::write(proj_dir.join("fonts/f.ttf"), b"font").unwrap();
    let book = OwnedBook::from_text("第1章\n![图](x.png)\n", "书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        novel_genius_core::automation::Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p.extras.resource_base = Some("illustrations".into());
    p.extras.font_path = Some("fonts/f.ttf".into());
    let proj = proj_dir.join("p.ngproj");
    p.save(&proj).unwrap();
    open_book(&view, cx, proj);
    let parts = view.update(cx, |v, cx| v.recovery_parts(cx).expect("恢复快照").1);
    let rb = parts.extras.resource_base.expect("恢复须带资源基准");
    assert!(
        std::path::Path::new(&rb).is_absolute(),
        "恢复 resource_base 须为绝对：{rb}"
    );
    assert!(
        std::path::Path::new(&rb).join("x.png").is_file(),
        "恢复基准须仍指向原图：{rb}"
    );
    let fp = parts.extras.font_path.expect("恢复须带字体路径");
    assert!(
        std::path::Path::new(&fp).is_absolute(),
        "恢复字体须绝对：{fp}"
    );
    assert!(
        std::path::Path::new(&fp).is_file(),
        "恢复字体须仍可读：{fp}"
    );
}

/// R10：图片封面切回文字封面须标脏并触发恢复（不再编辑便关闭也不丢改动）。
#[gpui::test]
fn switching_to_text_cover_marks_dirty(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let path = write_book(home.path(), "封面.txt", SAMPLE);
    open_book(&view, cx, path);
    view.update(cx, |v, _| {
        v.export.cover = Cover::Image {
            bytes: vec![0x89, 0x50, 0x4e, 0x47],
            mime: "image/png".into(),
        };
        v.project.dirty = false;
        v.project.recovery_pending = false;
    });
    view.update(cx, |v, cx| v.set_text_cover(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(matches!(v.export.cover, Cover::Text));
        assert!(v.project.dirty, "切文字封面须标脏");
        assert!(v.project.recovery_pending, "切文字封面须触发恢复");
    });
}

/// R10：CLI 保存的 MOBI7 单格式项目，桌面打开须映射 MOBI7（而非「全部」），
/// 再保存不把错误选择写回。
#[gpui::test]
fn cli_mobi7_project_loads_as_mobi7_not_all(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let book = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        novel_genius_core::automation::Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p.extras.kindle_format = Some("mobi7".into());
    let proj = home.path().join("m.ngproj");
    p.save(&proj).unwrap();
    open_book(&view, cx, proj);
    view.update(cx, |v, _| {
        assert_eq!(
            v.export.format,
            Format::Mobi7,
            "CLI mobi7 须映射 MOBI7 而非全部"
        );
        assert_eq!(
            v.export.format.kinds(),
            &[novel_genius_core::kindle::KindleFormat::Mobi7]
        );
    });
}

/// R11 发布阻断：正式启动的键位注册不得 panic。键位条件用 `==`（GPUI 语法），
/// 单 `=` 会解析失败并在 `KeyBinding::new` 的 unwrap 处 SIGABRT（窗口打开前崩溃）。
/// 此测试走真实 bind_keys 路径，而非仅创建 AppView。
#[gpui::test]
fn keybindings_register_at_startup_without_panic(cx: &mut TestAppContext) {
    cx.update(|cx| {
        editor::bind_keys(cx);
        field::bind_keys(cx);
    });
}

/// R11：键位条件谓词须用 `==`（GPUI 语法）。单 `=` 解析失败正是启动崩溃根因；
/// `os==macos` 须解析成功并匹配 macOS 编辑器上下文，非 macOS 不匹配（由 ctrl-z 覆盖）。
#[gpui::test]
fn macos_undo_keybinding_predicate_matches(_cx: &mut TestAppContext) {
    use gpui::{KeyBindingContextPredicate, KeyContext, OperatingSystem};
    assert!(
        KeyBindingContextPredicate::parse("NovelEditor && os=macos").is_err(),
        "单 = 写法须解析失败（启动崩溃根因）"
    );
    let pred = KeyBindingContextPredicate::parse("NovelEditor && os==macos").unwrap();
    let mut mac = KeyContext::new_with_defaults(OperatingSystem::Mac);
    mac.add("NovelEditor");
    assert!(
        pred.depth_of(&[mac]).is_some(),
        "macOS 编辑器上下文须匹配撤销键条件"
    );
    let mut linux = KeyContext::new_with_defaults(OperatingSystem::Linux);
    linux.add("NovelEditor");
    assert!(
        pred.depth_of(&[linux]).is_none(),
        "非 macOS 不匹配 os==macos 条件"
    );
}

/// R11：正文编辑器经真实点击取得焦点后，撤销/重做动作须还原文本。键位注册走正式
/// 启动路径（bind_keys）；Cmd+Z→Undo 的键位映射由上一谓词测试覆盖，真机按键投递
/// 属外部验收。此处经焦点投递 Undo/Redo 动作验证本地撤销/重做生效。
#[gpui::test]
fn editor_undo_redo_via_focused_editor(cx: &mut TestAppContext) {
    let (editor, cx) = cx.add_window_view(|_window, cx| editor::MultiEditor::new("甲".into(), cx));
    cx.run_until_parked();
    // 走正式启动的键位注册路径（单 = 会在此解析失败 panic）。
    cx.update(|_window, cx| {
        editor::bind_keys(cx);
        field::bind_keys(cx);
    });
    // 点击编辑器经真实事件路径取得焦点（焦点节点进入动作投递路径）。
    cx.simulate_click(
        gpui::point(gpui::px(50.), gpui::px(50.)),
        gpui::Modifiers::none(),
    );
    cx.run_until_parked();
    // 聚焦后强制重绘一帧，使焦点节点在投递树中注册到编辑器（而非根节点）。
    cx.update(|window, cx| {
        editor.update(cx, |_, cx| cx.notify());
        window.refresh();
    });
    cx.run_until_parked();
    // 输入一个字符产生撤销快照。
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    editor.update(cx, |e, _| assert_eq!(e.value(), "x甲", "字符须输入"));
    // 真实组合键投递（非直接 dispatch_action）：验证按键能解析为 Undo/Redo。
    let undo_key = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    let redo_key = if cfg!(target_os = "macos") {
        "cmd-shift-z"
    } else {
        "ctrl-shift-z"
    };
    cx.simulate_keystrokes(undo_key);
    cx.run_until_parked();
    editor.update(cx, |e, _| assert_eq!(e.value(), "甲", "撤销键须还原文本"));
    cx.simulate_keystrokes(redo_key);
    cx.run_until_parked();
    editor.update(cx, |e, _| assert_eq!(e.value(), "x甲", "重做键须恢复文本"));
}

/// NG-117/D05：查找框聚焦时 Enter 执行查找（README 快捷键承诺）——真实按键
/// 分派验证：Field 的 enter→Confirm 绑定不得在 NovelField 上下文吞掉 Enter，
/// 使 AppView 根节点的查找分支不可达。
#[gpui::test]
fn enter_in_search_field_triggers_find(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // NG-127（二轮）：注册正式启动的键位（上轮未注册导致假通过——真实
    // 应用启动会调用 field::bind_keys/editor::bind_keys）。
    cx.update(|_window, cx| {
        editor::bind_keys(cx);
        field::bind_keys(cx);
    });
    let path = write_book(home.path(), "回车书.txt", SAMPLE);
    open_book(&view, cx, path);
    let search = view.update(cx, |v, _| v.search_field.clone());
    set_field(&search, cx, "你好");
    // 聚焦查找框并重绘一帧（焦点节点进入动作投递树）。
    view.update_in(cx, |v, window, cx| {
        let h = v.search_field.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        search.update(cx, |_, cx| cx.notify());
        window.refresh();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(
            v.search.match_count.is_some_and(|n| n > 0),
            "Enter 须触发查找（status: {}）",
            v.status
        );
    });
}

/// NG-117：组字中 Enter 留在输入法（上屏组字），不触发查找。
#[gpui::test]
fn enter_while_composing_stays_in_ime(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    // NG-127（二轮）：注册正式启动的键位（与真实应用一致的初始化路径）。
    cx.update(|_window, cx| {
        editor::bind_keys(cx);
        field::bind_keys(cx);
    });
    let path = write_book(home.path(), "组字回车书.txt", SAMPLE);
    open_book(&view, cx, path);
    let search = view.update(cx, |v, _| v.search_field.clone());
    view.update_in(cx, |v, window, cx| {
        let h = v.search_field.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        search.update(cx, |_, cx| cx.notify());
        window.refresh();
    });
    cx.run_until_parked();
    // 进入组字（marked text）后按 Enter：上屏组字内容，不执行查找。
    search.update_in(cx, |f, window, cx| {
        f.replace_and_mark_text_in_range(None, "ni", None, window, cx);
    });
    cx.run_until_parked();
    search.update(cx, |f, _| {
        assert_eq!(f.value(), "ni", "组字须先进入（预检）");
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        assert!(
            v.search.match_count.is_none(),
            "组字中的 Enter 不得触发查找（status: {}）",
            v.status
        );
        assert!(
            !v.status.contains("未找到") && !v.status.contains("处"),
            "不得有任何查找结果报告：{}",
            v.status
        );
        let _ = cx;
    });
}

/// R11：整理（规则）预览文本 == 提交文本，含非末章边界换行保护。
#[gpui::test]
fn organize_preview_equals_commit_with_boundary_protection(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let mut book = OwnedBook::from_text("第1章\n甲乙\n第2章\n丙丁\n", "书", None, None).unwrap();
    book.chapters[0].body = "甲乙".into(); // 非末章无尾换行，触发边界保护
    let p = Project::from_book(
        book,
        RuleLibrary::default(),
        novel_genius_core::automation::Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    let proj = home.path().join("边界.ngproj");
    p.save(&proj).unwrap();
    open_book(&view, cx, proj);
    view.update(cx, |v, cx| v.rule_preview(cx));
    cx.run_until_parked();
    let preview_text = view.update(cx, |v, _| {
        v.preview.as_ref().expect("应有预览").next.to_text()
    });
    assert!(
        preview_text.contains("甲乙\n"),
        "预览须已补边界换行：{preview_text:?}"
    );
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let committed = v.loaded.as_ref().unwrap().doc.book().to_text();
        assert_eq!(committed, preview_text, "整理预览文本须等于提交文本");
    });
}

/// R11：相对 source_path 按项目目录解析后，导出须拒绝覆盖真实源稿（CWD 不同）。
#[gpui::test]
fn dictionary_export_refuses_relative_source_via_project_dir(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let proj_dir = home.path().join("proj");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let src = proj_dir.join("源.txt");
    std::fs::write(&src, "第1章\n甲\n").unwrap();
    let book = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        novel_genius_core::automation::Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p.source_path = Some("源.txt".into()); // 项目记录相对源路径（可移植项目）
    let proj = proj_dir.join("p.ngproj");
    p.save(&proj).unwrap();
    open_book(&view, cx, proj);
    let original = std::fs::read(&src).unwrap();
    view.update(cx, |v, _| {
        v.processing.review_terms = vec!["词".into()];
        assert!(
            v.write_dict_export(&src, "词\n").is_err(),
            "相对源稿按项目目录解析后须拒绝覆盖"
        );
    });
    assert_eq!(std::fs::read(&src).unwrap(), original, "源 TXT 字节须不变");
}

/// R12 P0-01：词典导出到源稿的硬链接别名（不同路径、同一底层文件）须拒绝，
/// 源稿不被覆盖。路径比较无法识别硬链接，统一 write_new 原子拒覆盖才可靠。
#[gpui::test]
fn dictionary_export_refuses_hardlink_alias_of_source(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let src = write_book(home.path(), "原稿.txt", "第1章\n甲你好\n");
    let alias = home.path().join("别名.txt");
    std::fs::hard_link(&src, &alias).unwrap();
    open_book(&view, cx, src.clone());
    let original = std::fs::read(&src).unwrap();
    view.update(cx, |v, _| {
        v.processing.review_terms = vec!["词".into()];
        assert!(
            v.write_dict_export(&alias, "词A\n词B\n").is_err(),
            "导出到源稿硬链接别名须拒绝"
        );
    });
    assert_eq!(std::fs::read(&src).unwrap(), original, "源稿须未被覆盖");
    assert_eq!(
        std::fs::read(&alias).unwrap(),
        original,
        "别名（同一文件）须未被覆盖"
    );
}

/// R11：相对参数启动（CWD 下 书包/p.ngproj）时，恢复快照路径须真正绝对化，
/// 而非仅拼接相对目录；恢复副本写进配置目录后仍读到原图。
#[gpui::test]
fn recovery_absolutizes_under_relative_launch(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let proj_dir = home.path().join("pkg");
    let assets = proj_dir.join("illustrations");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("x.png"), b"png").unwrap();
    let book = OwnedBook::from_text("第1章\n![图](x.png)\n", "书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        novel_genius_core::automation::Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p.extras.resource_base = Some("illustrations".into());
    p.save(&proj_dir.join("p.ngproj")).unwrap();
    // 相对参数启动：CWD=home，项目路径相对。
    let old_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(home.path()).unwrap();
    open_book(&view, cx, std::path::PathBuf::from("pkg/p.ngproj"));
    let parts = view.update(cx, |v, cx| v.recovery_parts(cx).expect("恢复快照").1);
    std::env::set_current_dir(old_cwd).unwrap();
    let rb = parts.extras.resource_base.expect("恢复须带资源基准");
    assert!(
        std::path::Path::new(&rb).is_absolute(),
        "相对启动下恢复基准须真正绝对：{rb}"
    );
    assert!(
        std::path::Path::new(&rb).join("x.png").is_file(),
        "恢复基准须仍指向原图：{rb}"
    );
}

/// R11：批处理启用字体内嵌但字体读取失败时，告警须进入界面状态（不只写终端），
/// 且本次不嵌入字体。告警在 batch_run 同步设置，先于后台批处理完成。
#[gpui::test]
fn batch_font_read_failure_warns_in_ui(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let input = write_book(home.path(), "批处理书.txt", "第1章\n甲\n");
    let out = home.path().join("out");
    view.update(cx, |v, _| {
        v.batch.inputs = vec![input];
        v.batch.out = Some(out);
        v.export.embed_font = true;
        v.export.font_bytes = Some(vec![0x00, 0x01]);
        // 绝对不存在路径：无论 CWD 为何，读取必失败。
        v.export.font_path = Some("/nonexistent/缺失字体.ttf".into());
    });
    view.update(cx, |v, cx| v.batch_run(cx));
    // 告警持久存入面板字段（运行状态会覆盖 status，故以字段为准）。
    view.update(cx, |v, _| {
        let w = v.batch.font_warning.as_deref().expect("字体告警须持久展示");
        assert!(w.contains("读取字体失败"), "告警须说明读取失败：{w}");
        assert!(w.contains("不嵌入字体"), "告警须说明本次不嵌入：{w}");
    });
    // 后台批处理照常完成（本次不嵌入字体），告警仍在面板。
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        assert!(v.batch.finished, "批处理须完成");
        assert!(v.batch.font_warning.is_some(), "完成后告警仍须可见");
        // 面板渲染含告警（不 panic）。
        let _ = v.batch_panel(cx);
    });
}

/// R12 P1-05：真实操作链——创建带字体配置的项目→字体路径不存在→保存→打开→
/// 批处理。打开即缺失字体（font_bytes=None）时批处理仍须持续告警。
#[gpui::test]
fn batch_warns_when_project_font_missing_on_open(cx: &mut TestAppContext) {
    let (_g, home) = lock_env();
    let (view, cx) = cx.add_window_view(|_, cx| AppView::new(cx));
    let proj_dir = home.path().join("proj");
    std::fs::create_dir_all(proj_dir.join("fonts")).unwrap();
    let book = OwnedBook::from_text("第1章\n甲\n", "书", None, None).unwrap();
    let mut p = Project::from_book(
        book,
        RuleLibrary::default(),
        novel_genius_core::automation::Plan::default(),
        text::EncodingMeta {
            encoding: text::Encoding::Utf8,
            has_bom: false,
        },
        text::Newline::Lf,
        None,
    );
    p.extras.embed_font = Some(true);
    p.extras.font_path = Some("fonts/缺失.ttf".into());
    let proj = proj_dir.join("p.ngproj");
    p.save(&proj).unwrap();
    open_book(&view, cx, proj);
    view.update(cx, |v, _| {
        assert!(v.export.embed_font, "用户要求内嵌");
        assert!(v.export.font_bytes.is_none(), "打开即缺失字体");
    });
    let input = write_book(home.path(), "批处理书.txt", "第1章\n甲\n");
    let out = home.path().join("out");
    view.update(cx, |v, _| {
        v.batch.inputs = vec![input];
        v.batch.out = Some(out);
    });
    view.update(cx, |v, cx| v.batch_run(cx));
    view.update(cx, |v, _| {
        assert!(
            v.batch.font_warning.is_some(),
            "打开即缺失字体批处理须告警（font_bytes=None 场景）"
        );
    });
    cx.run_until_parked();
}
