//! 批处理会话：输入管理、运行/取消/续跑与逐书进度持久化（报告 §7.1 模块拆分）。
//! 业务规则在核心 [`core::batch`]；本模块只收集参数、驱动任务状态与展示进度。
use super::panels::{button, column, heading, note, row, toggle};
use super::*;
use std::{fs, path::PathBuf, time::Duration};

impl AppView {
    pub(super) fn batch_pick_inputs(&mut self, cx: &mut Context<Self>) {
        self.task = TaskState::running("选择输入文件", None, false);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let files = rfd::AsyncFileDialog::new()
                .add_filter("TXT", &["txt"])
                .pick_files()
                .await;
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
                if let Some(files) = files {
                    v.batch.inputs = files.into_iter().map(|f| f.path().to_owned()).collect();
                    v.batch.expanded_preview = None;
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn batch_pick_out(&mut self, cx: &mut Context<Self>) {
        self.task = TaskState::running("选择输出目录", None, false);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let out = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
                if let Some(f) = out {
                    v.batch.out = Some(f.path().to_owned());
                    v.batch.expanded_preview = None;
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// 移除一项批处理输入（Phase 2：输入清单可见可管理）。
    pub(super) fn batch_remove_input(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.batch.inputs.len() {
            self.batch.inputs.remove(i);
            self.batch.expanded_preview = None;
            cx.notify();
        }
    }

    /// NG-059：运行前完整展开目录输入供核对——后台递归展开当前输入（排除输出
    /// 目录历史产物），把展开后的完整文件清单存入面板预览，用户核对后再运行。
    /// 输入/递归/输出变化会清除预览，避免展示过期展开。
    pub(super) fn batch_preview_expansion(&mut self, cx: &mut Context<Self>) {
        if !self.idle() || self.batch.inputs.is_empty() {
            return;
        }
        let raw_inputs = self.batch.inputs.clone();
        let recursive = self.batch.recursive;
        let out_dir = self.batch.out.clone();
        self.work(
            "展开输入目录…",
            cx,
            move || {
                let files = match &out_dir {
                    Some(out) => {
                        core::batch::collect_inputs_with_output(&raw_inputs, recursive, out)?
                    }
                    None => core::batch::collect_inputs(&raw_inputs, recursive)?,
                };
                Ok(files)
            },
            |v, files, cx| {
                v.batch.expanded_preview = Some(files);
                cx.notify();
            },
        );
    }
    pub(super) fn batch_run(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        self.batch.confirm_run = false;
        let Some(out_dir) = self.batch.out.clone() else {
            return;
        };
        // 目录展开移入后台任务（报告 §7.4）：UI 线程不再同步扫描文件系统。
        let raw_inputs = self.batch.inputs.clone();
        let recursive = self.batch.recursive;
        // 续跑优先用会话保存的执行配置；新跑则快照当前界面配置（P1-05）。
        let resume_books = std::mem::take(&mut self.batch.resume_books);
        // NG-106：预检拒收的目录不交给核心续跑——重置为无目录的新进度并携带
        // 拒收原因（核心运行时门禁仍是最终强制，双保险）。
        let resume_audit = std::mem::take(&mut self.batch.resume_audit);
        self.batch.resume_audit_pending = false;
        // NG-130（三轮）：开跑即失效在途预检请求（其迟到结果不落状态）。
        self.batch.resume_audit_sequence += 1;
        let resume_books = resume_books
            .into_iter()
            .map(|bp| {
                match resume_audit.iter().find(|a| {
                    a.file == bp.file && a.verdict == core::batch::ResumeDirVerdict::Rejected
                }) {
                    Some(a) => core::batch::BookProgress {
                        file: bp.file.clone(),
                        message: format!("续跑预检拒收原目录（{}），改用新目录", a.reason),
                        ..Default::default()
                    },
                    None => bp,
                }
            })
            .collect::<Vec<_>>();
        let config = match self.batch.resume_config.take() {
            Some(cfg) => cfg,
            None => {
                let mut options = self.export_options(cx);
                // 字体字节不随会话落盘：只要用户要求内嵌就清空字节，强制按 font_path
                // 重载——不论当前是否已加载字体（打开即缺失字体 font_bytes=None 时
                // 也要触发重载与告警，R12 P1-05）。
                if self.export.embed_font {
                    options.embed_font = Some(Vec::new());
                }
                core::batch::BatchConfig {
                    plan: self.plan.clone(),
                    rules: self.rules.clone(),
                    pairs: self.authorized_pairs(),
                    pinyin: self.authorized_pinyin(),
                    formats: self.export.format.kinds().to_vec(),
                    export_epub: true,
                    retries: self
                        .batch
                        .retry_field
                        .read(cx)
                        .value()
                        .trim()
                        .parse::<usize>()
                        .unwrap_or(0),
                    options,
                    converter: self.converter_path(cx),
                    // 字体相对路径按项目目录解析并真正绝对化（R13 P2-01）：会话
                    // 保存的字体路径不随下次启动目录漂移；缺失字体也保留绝对预期位置。
                    font_path: self.export.font_path.as_ref().map(|p| {
                        let dir = std::path::Path::new(&self.project.label)
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty());
                        let resolved = novel_genius_core::project::resolve_project_path(p, dir);
                        fs::canonicalize(&resolved).unwrap_or_else(|_| {
                            if resolved.is_absolute() {
                                resolved
                            } else {
                                std::env::current_dir()
                                    .map(|c| c.join(&resolved))
                                    .unwrap_or(resolved)
                            }
                        })
                    }),
                }
            }
        };
        let plan = config.plan.clone();
        let pairs = config.pairs.clone();
        let pinyin = config.pinyin.clone();
        let retry = config.retries;
        let mut options = config.options.clone();
        let mut font_warn = None;
        // 「用户要求内嵌」与「当前是否加载字体」分开判断：空字节标记代表要求内嵌。
        let embed_requested = options
            .embed_font
            .as_ref()
            .is_some_and(|bytes| bytes.is_empty());
        if embed_requested {
            // 读取失败明确告警，不静默当作不嵌入（与 CLI NG-088 同口径）。
            options.embed_font = config.font_path.as_ref().and_then(|p| match fs::read(p) {
                Ok(bytes) => Some(bytes),
                Err(e) => {
                    font_warn = Some(format!(
                        "批处理已启用字体内嵌但读取字体失败（{}）：{e}；本次不嵌入字体。",
                        p.display()
                    ));
                    None
                }
            });
            // 要求内嵌但最终未加载字体（未指定路径或读取失败）：持续告警。
            if options.embed_font.is_none() && font_warn.is_none() {
                font_warn = Some(
                    "批处理已启用字体内嵌但未加载字体（未指定字体路径或读取失败）；本次不嵌入字体。"
                        .to_owned(),
                );
            }
        }
        // 告警持久展示在批处理面板：self.report 的状态会被随后的「正在批量处理…」
        // 运行状态覆盖，故同时存入 font_warning 字段供面板持续展示。
        self.batch.font_warning = font_warn.clone();
        if let Some(w) = font_warn {
            eprintln!("注意：{w}");
            self.report(w, cx);
        }
        // 与单本导出一致：使用用户指定的 Calibre 路径（留空自动探测）。
        let converter = config.converter.clone().or_else(|| self.converter_path(cx));
        // 会话持久化所需（报告 §10）：展开后的输入在后台得到，输出/递归先快照。
        let session_out = out_dir.clone();
        let job_out = session_out.clone();
        let session_recursive = recursive;
        let hook_config = config.clone();
        let rules = config.rules.clone();
        let formats = config.formats.clone();
        // 每次启动重置取消标志，供「取消批处理」按钮置位。
        self.batch.cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel = self.batch.cancel.clone();
        let cancel_flag = cancel.clone();
        // 进度共享给后台回调；UI 定时刷新，运行中始终可见进度与取消入口。
        // 总数在后台展开输入后填充；此前显示「正在准备…」。
        let progress_state = self.batch.progress.clone();
        *progress_state.lock().unwrap() = (0, 0, String::new());
        let books_slot = self.batch.books_slot.clone();
        // NG-058：会话保存失败标志，后台钩子置位，面板持续警告续跑可能不可用。
        self.batch
            .session_save_failed
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let save_failed_hook = self.batch.session_save_failed.clone();
        let control = core::batch::BatchControl {
            pinyin,
            cancel,
            retries: retry,
        };
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let Ok(keep) = this.update(cx, |v, cx| {
                if v.batch_running() {
                    // 取消中保持 Cancelling 阶段，不被进度定时器覆盖（报告 §2.6）。
                    if !v.batch_cancelling() {
                        let (i, total, file) = v.batch.progress.lock().unwrap().clone();
                        // 保留任务开始时刻，已耗时不被进度刷新重置（报告 §7.3）。
                        let started = match &v.task {
                            TaskState::Running { started, .. } => *started,
                            _ => std::time::Instant::now(),
                        };
                        v.task = TaskState::Running {
                            label: "批处理".into(),
                            progress: Some((i + 1, total)),
                            batch: true,
                            started,
                            file,
                        };
                    }
                    cx.notify();
                    true
                } else {
                    false
                }
            }) else {
                break;
            };
            if !keep {
                break;
            }
        })
        .detach();
        self.work(
            "正在批量处理…",
            cx,
            move || {
                // 排除本次输出目录及其子目录，防止递归扫描把上一轮产物当作新输入。
                let inputs =
                    core::batch::collect_inputs_with_output(&raw_inputs, recursive, &out_dir)?;
                if inputs.is_empty() {
                    return Err(core::Error::Book("批处理未找到任何 TXT 输入".into()));
                }
                let total = inputs.len();
                *progress_state.lock().unwrap() = (0, total, String::new());
                let session_inputs = inputs.clone();
                // 启动即落盘一次会话：中途被杀进程也能按配置与进度续跑。
                if let Err(e) = core::batch::save_session(&core::batch::BatchSession {
                    inputs: session_inputs.clone(),
                    out_dir: job_out.clone(),
                    recursive: session_recursive,
                    reports: Vec::new(),
                    config: Some(hook_config.clone()),
                    books: resume_books.clone(),
                    finished: false,
                }) {
                    eprintln!("批处理会话启动保存失败：{e}");
                    save_failed_hook.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                // 逐书持久化钩子：每本书状态变化即把进度写盘，而不是整批结束才写。
                let persist = {
                    let inputs = session_inputs.clone();
                    let out = job_out.clone();
                    let config = hook_config.clone();
                    let save_failed_persist = save_failed_hook.clone();
                    std::sync::Arc::new(move |books: &[core::batch::BookProgress]| {
                        *books_slot.lock().unwrap() = books.to_vec();
                        let reports = books
                            .iter()
                            .filter_map(|b| {
                                let ok = match b.stage {
                                    core::batch::BookStage::Done => true,
                                    core::batch::BookStage::Failed
                                    | core::batch::BookStage::Cancelled => false,
                                    _ => return None,
                                };
                                Some(core::batch::BatchReport {
                                    file: b.file.clone(),
                                    ok,
                                    message: b.message.clone(),
                                    chapters: b.chapters,
                                })
                            })
                            .collect();
                        if let Err(e) = core::batch::save_session(&core::batch::BatchSession {
                            inputs: inputs.clone(),
                            out_dir: out.clone(),
                            recursive: session_recursive,
                            reports,
                            config: Some(config.clone()),
                            books: books.to_vec(),
                            finished: false,
                        }) {
                            eprintln!("批处理进度保存失败：{e}");
                            save_failed_persist.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    })
                };
                let hooks = core::batch::BatchHooks {
                    resume: resume_books,
                    persist: Some(persist),
                };
                let job = core::batch::BatchJob {
                    inputs,
                    rules,
                    out_dir,
                    formats,
                    export_epub: true,
                };
                let reports = core::batch::run_controlled_with_hooks(
                    &job,
                    converter.as_deref(),
                    &plan,
                    &options,
                    pairs,
                    &control,
                    &hooks,
                    move |i, total, file| {
                        *progress_state.lock().unwrap() = (i, total, file.to_owned());
                    },
                );
                Ok((reports, session_inputs))
            },
            move |v, (reports, session_inputs), cx| {
                let n = reports.iter().filter(|r| r.ok).count();
                let total = reports.len();
                let cancelled = cancel_flag.load(std::sync::atomic::Ordering::Relaxed);
                let summary = if cancelled {
                    format!("批处理已取消：成功 {n}/{total}")
                } else {
                    format!("批处理成功 {n}/{total}")
                };
                // 统一任务终态（报告 §7.3）：全部失败不得显示为完成；
                // 部分成功单列，提示可续跑重试。
                v.task = if cancelled || total == 0 || n == total {
                    TaskState::Completed
                } else if n == 0 {
                    TaskState::Failed(format!("批处理全部失败（{total} 本），详见批处理面板"))
                } else {
                    TaskState::PartialSuccess(format!("{n}/{total} 本成功，其余可续跑重试"))
                };
                v.record_processing("批处理", &summary);
                v.batch.reports = reports.clone();
                let books = v.batch.books_slot.lock().unwrap().clone();
                v.batch.finished = !cancelled;
                // 持久化会话：关闭后可查看结果并按保存的配置续跑（报告 §10 / P1-05）。
                // NG-036：保存失败明确提示，不再静默吞错。
                let save_result = core::batch::save_session(&core::batch::BatchSession {
                    inputs: session_inputs,
                    out_dir: session_out,
                    recursive: session_recursive,
                    reports,
                    config: Some(config),
                    books,
                    finished: !cancelled,
                });
                match save_result {
                    Ok(()) => v.report(summary, cx),
                    Err(e) => v.report(
                        format!("{summary}；会话保存失败：{e}（续跑可能不可用）"),
                        cx,
                    ),
                }
            },
        );
        // 批处理标记交由统一任务状态派生（报告 §2.6）；定时器随后刷新进度。
        self.task = TaskState::running("批处理", None, true);
    }
    /// 续跑上次批处理中失败/取消的文件（报告 §10 断点续跑）。
    pub(super) fn batch_resume(&mut self, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        let Some(session) = core::batch::load_session() else {
            self.report("没有可续跑的批处理会话", cx);
            return;
        };
        // 旧会话无逐书进度：退回只重跑失败文件；新会话全量输入，Done 由核心跳过。
        let (inputs, books) = if session.books.is_empty() {
            let failed: Vec<PathBuf> = session
                .reports
                .iter()
                .filter(|r| !r.ok)
                .map(|r| PathBuf::from(&r.file))
                .collect();
            (failed, Vec::new())
        } else {
            (session.inputs.clone(), session.books.clone())
        };
        let resumable = !books.is_empty()
            && books
                .iter()
                .any(|b| !matches!(b.stage, core::batch::BookStage::Done))
            || books.is_empty() && !inputs.is_empty();
        if !resumable {
            self.report("上次批处理已全部完成，没有可续跑的文件", cx);
            return;
        }
        self.batch.inputs = inputs;
        self.batch.out = Some(session.out_dir);
        self.batch.recursive = session.recursive;
        self.batch.resume_books = books;
        self.batch.resume_config = session.config;
        if self.batch.resume_config.is_none() {
            self.report("旧会话未保存执行配置，按当前配置续跑", cx);
        }
        // NG-106：后台预检会话目录归属——确认面板展示拒收原因；拒收目录在
        // 运行前重置为新目录，不交给核心接管。读取输入字节可能较重，移出 UI 线程。
        // NG-106（二轮）：置位 pending，确认面板的运行按钮在预检完成前不可用
        //（消除「预检未返回、用户已开跑」的时间窗口）。
        // NG-130（三轮）：递增请求序号——旧请求迟到的结果直接丢弃。
        self.batch.resume_audit_pending = true;
        self.batch.resume_audit_sequence += 1;
        let audit_seq = self.batch.resume_audit_sequence;
        let audit_session = core::batch::BatchSession {
            books: self.batch.resume_books.clone(),
            finished: session.finished,
            recursive: self.batch.recursive,
            out_dir: self.batch.out.clone().unwrap_or_default(),
            inputs: self.batch.inputs.clone(),
            reports: Vec::new(),
            config: None,
        };
        cx.spawn(async move |this, cx| {
            let audits = cx
                .background_executor()
                .spawn(async move { core::batch::audit_resume_dirs(&audit_session) })
                .await;
            let _ = this.update(cx, |v, cx| {
                // NG-130（三轮）：仅当仍是当前请求时应用（旧请求迟到直接丢弃）。
                if v.batch.resume_audit_sequence != audit_seq {
                    return;
                }
                v.batch.resume_audit = audits;
                v.batch.resume_audit_pending = false;
                cx.notify();
            });
        })
        .detach();
        // NG-038：续跑使用上次保存的执行配置（含规则与授权），运行前须再次确认，
        // 不直接执行。确认面板展示输入/输出/规则摘要。
        self.batch.confirm_run = true;
        self.report("续跑将使用上次保存的执行配置，请核对后确认运行", cx);
    }
    /// NG-055：会话保存的执行配置摘要（规则/删除/词对/拼音/格式），供续跑确认展示。
    pub(crate) fn batch_config_summary(cfg: &core::batch::BatchConfig) -> String {
        let active = cfg.rules.rules.iter().filter(|r| r.enabled).count();
        let literals = if cfg.rules.literals_enabled {
            "已启用删除"
        } else {
            "关闭"
        };
        let formats = if cfg.formats.is_empty() {
            "EPUB/TXT".to_owned()
        } else {
            cfg.formats
                .iter()
                .map(|f| format!("{f:?}"))
                .collect::<Vec<_>>()
                .join("/")
        };
        format!(
            "【上次配置】规则已启用 {active}/{} · 字面清单 {} 条（{literals}）· 词对 {} · 拼音 {} · 输出 {formats}",
            cfg.rules.rules.len(),
            cfg.rules.literals.len(),
            cfg.pairs.len(),
            cfg.pinyin.len(),
        )
    }
    /// 选择目录加入批处理输入（目录在运行时按 recursive 展开为 TXT）。
    pub(super) fn batch_pick_dir(&mut self, cx: &mut Context<Self>) {
        self.task = TaskState::running("选择目录", None, false);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let dir = rfd::AsyncFileDialog::new().pick_folder().await;
            let _ = this.update(cx, |v, cx| {
                v.task = TaskState::Idle;
                if let Some(dir) = dir {
                    v.batch.inputs.push(dir.path().to_owned());
                    v.batch.expanded_preview = None;
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// 协作取消正在运行的批处理：当前文件处理完后不再开始新文件。
    pub(super) fn batch_cancel(&mut self, cx: &mut Context<Self>) {
        self.batch
            .cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.task = TaskState::Cancelling;
        self.report("已请求取消批处理（当前文件完成后停止）", cx);
    }
}

impl AppView {
    /// 批处理面板：输入清单、运行前确认、逐书阶段与结果（Phase 2 / P1-05）。
    pub(super) fn batch_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let idle = !self.batch_running();
        let ready = idle
            && self.batch.out.is_some()
            && !self.batch.inputs.is_empty()
            && self.plan.validate().is_ok()
            // NG-106（二轮）：续跑预检完成前不可开跑（预检未返回时拒收信息
            // 缺失，用户可能带着待拒收目录直接执行）。
            && !self.batch.resume_audit_pending;
        let books = self.batch.books_slot.lock().unwrap().clone();
        // NG-072：续跑确认期间锁定输入/输出配置，避免产物分散到不同目录；
        // 需修改则返回修改（清除续跑状态）转为新批处理。
        let resume_locked = self.batch.confirm_run && self.batch.resume_config.is_some();
        let resumable = idle
            && (self.batch.reports.iter().any(|r| !r.ok)
                || (!self.batch.finished
                    && books
                        .iter()
                        .any(|b| !matches!(b.stage, core::batch::BookStage::Done))));
        column()
            .child(heading("批处理"))
            .child(note(format!("任务状态：{}", self.batch_phase())))
            .child(
                row()
                    .child(button(cx, "选择输入文件", idle && !resume_locked, Self::batch_pick_inputs))
                    .child(button(cx, "选择目录", idle && !resume_locked, Self::batch_pick_dir))
                    .child(button(cx, "选择输出目录", idle && !resume_locked, Self::batch_pick_out)),
            )
            .child(toggle(cx, "递归子目录", self.batch.recursive, |v| {
                v.batch.recursive = !v.batch.recursive;
                v.batch.expanded_preview = None;
            }))
            .child(note(format!(
                "输入 {} 项（文件/目录，仅 .txt，自然排序）· {}",
                self.batch.inputs.len(),
                self.export.format.label()
            )))
            // 输入清单可见可移除（Phase 2 / NG-037）：完整列出全部输入项供核对。
            .children(self.batch.inputs.iter().enumerate().map(|(i, p)| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.display().to_string());
                row()
                    .child(note(format!("{}. {name}", i + 1)).flex_1().min_w_0())
                    .child(button(cx, "移除", idle && !resume_locked, move |v, cx| {
                        v.batch_remove_input(i, cx)
                    }))
            }))
            .child(note(
                "目录输入将在运行时递归展开为其中的 TXT（自然排序、排除历史产物）。",
            ))
            // NG-059：运行前完整展开目录输入供核对。
            .child(button(
                cx,
                "预览展开输入",
                idle && !resume_locked && !self.batch.inputs.is_empty(),
                Self::batch_preview_expansion,
            ))
            .when_some(self.batch.expanded_preview.as_ref(), |d, files| {
                d.child(note(format!(
                    "展开后共 {} 个 TXT（运行前核对，输入/递归/输出变化后须重新预览）：",
                    files.len()
                )))
                .children(files.iter().take(64).enumerate().map(|(i, p)| {
                    note(format!("{}. {}", i + 1, p.display())).min_w_0()
                }))
                .when(files.len() > 64, |d| {
                    d.child(note(format!("…其余 {} 项省略", files.len() - 64)))
                })
            })
            .child(note(self.batch.out.as_ref().map_or_else(
                || "尚未选择输出目录".into(),
                |p| p.display().to_string(),
            )))
            .child(note(self.rule_summary()))
            .child(note(
                "批处理使用自动探测编码，直接执行当前排版、已启用的规则、已授权的替换对与拼音词表。可先用单本「整理预览」复核。",
            ))
            .when(
                self.batch.session_save_failed.load(std::sync::atomic::Ordering::Relaxed),
                |d| {
                    d.child(
                        note("⚠ 批处理进度无法保存：处理仍在继续，但异常退出后可能无法续跑。")
                            .text_color(rgb(0xa34a17)),
                    )
                },
            )
            .when_some(self.batch.font_warning.as_ref(), |d, w| {
                d.child(note(format!("⚠ {w}")).text_color(rgb(0xa34a17)))
            })
            .child(note("失败重试次数（0 表示不重试）："))
            .child(self.batch.retry_field.clone())
            .when_some(self.plan.validate().err(), |d, e| {
                d.child(note(e.to_string()).text_color(rgb(0xa34a17)))
            })
            .when(!idle, |d| {
                let (i, total, file) = self.batch.progress.lock().unwrap().clone();
                d.child(
                    note(if total == 0 {
                        "正在准备…".to_owned()
                    } else {
                        format!("进度 {}/{total} · {file}", i + 1)
                    })
                    .text_color(rgb(0x975412)),
                )
            })
            // 运行前确认（Phase 2）：核对输入/输出/规则后再执行。
            .when(self.batch.confirm_run && idle, |d| {
                // NG-055：续跑确认展示会话保存的实际执行配置，而非当前界面配置。
                let summary = match &self.batch.resume_config {
                    Some(cfg) => Self::batch_config_summary(cfg),
                    None => self.rule_summary(),
                };
                d.child(heading(if self.batch.resume_config.is_some() {
                    "确认按上次保存的配置续跑？"
                } else {
                    "确认运行批处理？"
                }))
                    .child(note(format!(
                        "输入 {} 项 → {}\n{}",
                        self.batch.inputs.len(),
                        self.batch.out.as_ref().map_or_else(
                            || "（未选择输出目录）".into(),
                            |p| p.display().to_string(),
                        ),
                        summary
                    )))
                    // NG-106：续跑目录归属预检——拒收条目在确认阶段可见，
                    // 用户知道哪些目录不会被接管及原因。
                    .children({
                        let rejected: Vec<&core::batch::ResumeDirAudit> = self
                            .batch
                            .resume_audit
                            .iter()
                            .filter(|a| a.verdict == core::batch::ResumeDirVerdict::Rejected)
                            .collect();
                        let mut items = Vec::new();
                        if !rejected.is_empty() {
                            items.push(
                                note(format!(
                                    "目录归属预检：{} 个目录不接管，将改用新目录",
                                    rejected.len()
                                ))
                                .text_color(rgb(0xa34a17)),
                            );
                            for a in rejected.iter().take(5) {
                                items.push(note(format!(
                                    "拒收 {}：{}",
                                    a.dir
                                        .as_ref()
                                        .map_or_else(|| "—".into(), |d| d.display().to_string()),
                                    a.reason
                                )));
                            }
                            if rejected.len() > 5 {
                                items.push(note(format!("…另有 {} 个拒收目录", rejected.len() - 5)));
                            }
                        }
                        items
                    })
                    .child(
                        row()
                            .child(button(cx, "确认运行", ready, |v, cx| {
                                v.batch.confirm_run = false;
                                v.batch_run(cx);
                            }))
                            .child(button(cx, "返回修改", true, |v, cx| {
                                v.batch.confirm_run = false;
                                // NG-056：取消续跑清除待执行的会话配置与进度，
                                // 避免随后重新选择输入仍沿用旧续跑配置。
                                v.batch.resume_config = None;
                                v.batch.resume_books.clear();
                                v.batch.resume_audit.clear();
                                v.batch.resume_audit_pending = false;
                                // NG-130（三轮）：作废在途预检请求。
                                v.batch.resume_audit_sequence += 1;
                                cx.notify();
                            })),
                    )
            })
            .child(
                row()
                    .child(button(
                        cx,
                        if idle {
                            "运行批处理"
                        } else {
                            "运行中…"
                        },
                        ready && !self.batch.confirm_run,
                        |v, cx| {
                            v.batch.confirm_run = true;
                            cx.notify();
                        },
                    ))
                    .child(button(cx, "取消批处理", !idle, Self::batch_cancel))
                    .child(button(cx, "续跑", resumable, Self::batch_resume)),
            )
            // 逐书阶段（P1-05）：运行中与结束后都可查看每本书的状态。
            .when(!books.is_empty(), |d| {
                d.child(heading("逐书进度")).children(books.iter().map(|b| {
                    let stage = match b.stage {
                        core::batch::BookStage::Pending => "等待",
                        core::batch::BookStage::Running => "处理中",
                        core::batch::BookStage::Done => "成功",
                        core::batch::BookStage::Failed => "失败",
                        core::batch::BookStage::Cancelled => "已取消",
                    };
                    let name = std::path::Path::new(&b.file)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| b.file.clone());
                    note(format!("{stage} · {name}"))
                        .when(matches!(b.stage, core::batch::BookStage::Failed), |d| {
                            d.text_color(rgb(0xa34a17))
                        })
                }))
            })
            .when(!self.batch.reports.is_empty(), |d| {
                d.child(heading("处理结果"))
            })
            .children(self.batch.reports.iter().map(|r| {
                note(format!(
                    "{} · {}\n{}",
                    if r.ok { "成功" } else { "失败" },
                    r.file,
                    r.message
                ))
                .when(!r.ok, |d| d.text_color(rgb(0xa34a17)))
            }))
    }
}
