//! 自动恢复会话生命周期（报告 §7.1 模块拆分）：快照采集、防抖落盘、关闭前
//! flush、恢复存档删除与清理。从 storage.rs 收敛而来（纯移动，无行为变更）；
//! 正式项目保存/另存仍在 storage.rs，本模块只负责恢复存档。
use super::*;
use std::{fs, path::Path, time::Duration};

/// 恢复快照：共享书稿 + 随行配置 + 可选编辑草稿覆盖（章下标, 正文）。
pub(crate) type RecoverySnapshot = (
    std::sync::Arc<OwnedBook>,
    project::RecoveryParts,
    Option<(usize, String)>,
);

/// NG-108：统一恢复存档文件名判定——与核心 [`project::recoveries_in`] 同一
/// 口径，识别旧版 `recovery.ngproj` 与 `recovery-*.ngproj`。打开提示、保存
/// 路由、删除确认共用，消除各处前缀判断不一致（旧实现只查 `recovery-`
/// 前缀，漏掉旧版 recovery.ngproj）。
pub(crate) fn is_recovery_file_name(path: &Path) -> bool {
    path.file_name().is_some_and(|n| {
        let n = n.to_string_lossy();
        n == "recovery.ngproj" || (n.starts_with("recovery-") && n.ends_with(".ngproj"))
    })
}

impl AppView {
    /// §8.3：把编辑草稿覆盖到共享书稿快照上。仅在确有草稿时克隆一次，
    /// 供后台保存任务调用，避免 UI 线程克隆整本书。
    /// NG-041：复用 Document::replace_body 的统一章节边界保护。
    fn apply_draft_overlay(
        book: std::sync::Arc<OwnedBook>,
        overlay: Option<(usize, String)>,
    ) -> std::sync::Arc<OwnedBook> {
        match overlay {
            Some((idx, body)) => {
                // NG-041：复用 Document::replace_body 的统一章节边界保护——
                // 非末章草稿补结构性换行，避免与下一章标题粘连；标题无换行时
                // 首次写正文补分隔符。克隆在后台执行，不阻塞 UI 线程。
                let mut doc = Document::new((*book).clone());
                match doc.replace_body(idx, &body) {
                    Ok(_) => std::sync::Arc::new(doc.into_book()),
                    Err(_) => book,
                }
            }
            None => book,
        }
    }
    pub(super) fn recovery_parts(&self, cx: &App) -> Option<RecoverySnapshot> {
        let l = self.loaded.as_ref()?;
        // §8.3：取 O(1) 共享快照，编辑草稿作为独立覆盖数据返回，
        // 全书克隆推迟到后台保存任务，不在 UI 线程克隆整本书。
        let book = l.doc.snapshot();
        let overlay = if self.edit_mode {
            let editor = self.editor.read(cx);
            let stable = if editor.composing() {
                &self.draft
            } else {
                editor.value()
            };
            Some((self.selected, text::normalize_to_lf(stable)))
        } else {
            None
        };
        // 恢复副本写进配置目录：相对源/资源/字体路径须固定为绝对（基于当前项目
        // 目录），否则从恢复副本打开会按配置目录解析而找错插图/字体。正式「另存为」
        // 做了路径修正，恢复路径同样需要——保证恢复后仍读到原图/原字体。
        let project_dir = Path::new(&self.project.label)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);
        // R14：与「另存为」共用核心资源解析——相对路径以项目目录为基准拼接后
        // 真正绝对化（存在 canonicalize，否则 CWD 补全），相对启动也不漂移。
        let absolutize = |p: &Path| -> PathBuf {
            core::project::absolutize_resource(&p.to_string_lossy(), project_dir.as_deref())
        };
        // image_base() 已按项目目录解析过资源基准，直接绝对化即可（不能再拼项目
        // 目录，否则相对启动下会重复拼接成 书包/书包/…）。
        let canonical = |p: &Path| -> PathBuf {
            fs::canonicalize(p).unwrap_or_else(|_| {
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    std::env::current_dir()
                        .map(|c| c.join(p))
                        .unwrap_or_else(|_| p.to_path_buf())
                }
            })
        };
        let mut extras = self.build_extras(cx);
        if let Some(base) = self.image_base() {
            extras.resource_base = Some(canonical(&base).display().to_string());
        }
        if let Some(fp) = extras.font_path.as_deref() {
            extras.font_path = Some(absolutize(Path::new(fp)).display().to_string());
        }
        let parts = project::RecoveryParts {
            source_path: l
                .source
                .as_ref()
                .map(|p| absolutize(p).display().to_string()),
            encoding: project::encoding_label(l.meta).to_owned(),
            newline: project::newline_label(l.newline).to_owned(),
            rules: self.rules.clone(),
            plan: self.plan.clone(),
            view_state: Some(self.view_state()),
            extras,
        };
        Some((book, parts, overlay))
    }
    /// 关闭/换书不能依赖下一帧或异步回调。用同一会话的更高序号同步提交，
    /// 即使先前的后台任务迟到，也不能把最终快照覆盖回去。
    pub(super) fn flush_recovery(&mut self, cx: &App) -> core::Result<()> {
        let Some(l) = &self.loaded else {
            return Ok(());
        };
        let editor = self.editor.read(cx);
        let unobserved = self.edit_mode && !editor.composing() && editor.value() != self.draft;
        if !self.project.recovery_pending && !unobserved {
            return Ok(());
        }
        self.project.edit_timer = None;
        self.project.recovery_pending = true;
        self.project.save_sequence += 1;
        let (book, parts, overlay) = self
            .recovery_parts(cx)
            .ok_or_else(|| core::Error::Book("无法创建恢复快照".into()))?;
        let book = Self::apply_draft_overlay(book, overlay);
        l.recovery
            .save_parts(self.project.save_sequence, &book, &parts)?;
        self.project.recovery_pending = false;
        Ok(())
    }
    pub(super) fn defer_save(&mut self, cx: &mut Context<Self>) {
        // 不能等到防抖期结束才使上一个后台保存的回调失效。
        self.project.save_sequence += 1;
        self.project.recovery_pending = true;
        let timer = cx.background_executor().timer(Duration::from_millis(800));
        self.project.edit_timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |v, cx| v.save_recovery(cx));
        }));
    }
    pub(super) fn save_recovery(&mut self, cx: &mut Context<Self>) {
        self.project.edit_timer = None;
        let Some(l) = &self.loaded else {
            return;
        };
        let session = l.recovery.clone();
        self.project.recovery_pending = true;
        self.project.save_sequence += 1;
        let Some((book, parts, overlay)) = self.recovery_parts(cx) else {
            self.report("自动保存失败：无法创建恢复快照", cx);
            return;
        };
        let seq = self.project.save_sequence;
        let job = cx.background_executor().spawn(async move {
            // §8.3：草稿覆盖与全书克隆都在后台执行，不阻塞 UI 线程。
            let book = Self::apply_draft_overlay(book, overlay);
            session.save_parts(seq, &book, &parts)
        });
        cx.spawn(async move |this, cx| {
            let saved = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.project.save_sequence == seq {
                    if let Err(e) = saved {
                        v.report(format!("自动保存失败：{e}"), cx);
                    } else {
                        v.project.recovery_pending = false;
                        v.project.recoveries = project::recovery_infos();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    /// NG-136/146/147（四轮）：受保护的恢复文件集合——
    /// ① dirty 文档的活动恢复副本（删除历史存档 ≠ 放弃当前文档未保存修改）；
    /// ② 打开来源为恢复存档且尚未正式另存的来源文件（可能是唯一书稿版本）。
    /// 单项删除、批量清理、关闭验证统一消费本策略（第二层：执行前复查）。
    fn protected_recovery_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let Some(l) = &self.loaded else {
            return out;
        };
        if self.project.dirty {
            if let Some(p) = l.recovery.path() {
                out.push(p);
            }
        }
        // 未正式保存（含 TXT 导入与恢复存档打开）时，恢复来源仍可能是唯一副本。
        if l.origin != DocumentOrigin::FormalProject {
            if let Some(p) = &l.recovery_source {
                out.push(p.clone());
            }
        }
        out
    }

    /// 请求删除恢复存档：首次点击标记确认，再次点击才真正删除。
    /// 只接受恢复文件名，绝不删除正式项目。
    /// NG-136（三轮）：**当前活动会话的恢复副本**在书稿未正式保存（dirty）时
    /// 禁止删除——删除历史存档不等于放弃当前打开文档的未保存修改（旧实现删除
    /// 后 recovery_pending=false，关闭窗口直接放行，正文修改随副本一起消失）。
    /// 须先「保存项目」或放弃修改后再删。
    pub(super) fn request_delete_recovery(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.project.delete_confirm.as_ref() == Some(&path) {
            self.project.delete_confirm = None;
            let name_ok = is_recovery_file_name(&path);
            // NG-136/147（四轮）：统一保护策略（dirty 活动副本 + 未另存恢复来源）。
            if let Some(reason) = self.recovery_protection_reason(&path) {
                self.report(reason, cx);
                cx.notify();
                return;
            }
            // NG-160（五轮）：跨工作区软保护——**近期仍在更新**（默认 60 秒内
            // mtime 变化）的存档可能属于另一个正在运行的工作区/实例（自动恢复
            // 防抖 800ms + 周期落盘）。本会话活动文件已有精确保护，此处是对
            // 其他实例的启发式警告：二次确认时提示，仍允许用户明确删除。
            if name_ok {
                let recently_active = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age.as_secs() < 60);
                match fs::remove_file(&path) {
                    Ok(()) => {
                        self.project.recoveries = project::recovery_infos();
                        let note = if recently_active {
                            "（注意：该存档一分钟内仍在更新，可能属于另一个打开的窗口——如另一窗口有未保存修改，其关闭时会自动重写）"
                        } else {
                            ""
                        };
                        self.report(format!("已删除恢复存档 {}{note}", path.display()), cx);
                    }
                    Err(e) => self.report(format!("删除失败：{e}"), cx),
                }
            }
        } else {
            self.project.delete_confirm = Some(path.clone());
            // NG-160：首次确认即提示近期活跃（用户知情决策）。
            let recently_active = || {
                fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age.as_secs() < 60)
            };
            let active_hint = if recently_active() {
                "；该存档一分钟内仍在更新，可能属于另一个打开的窗口"
            } else {
                ""
            };
            self.report(
                format!("再次点击「确认删除」才会删除（可能含未保存书稿）{active_hint}"),
                cx,
            );
        }
        cx.notify();
    }

    /// NG-147（四轮）：受保护路径的拒绝原因（None=不受保护）。
    fn recovery_protection_reason(&self, path: &Path) -> Option<String> {
        // NG-162（五轮）：统一文件身份——优先 canonicalize（文件存在时解析
        // 符号链接/别名，macOS 的 /var vs /private/var 即此类），不存在时
        // 退回词法归一（确定性下界）。
        let normalize = |p: &Path| -> PathBuf {
            if p.is_absolute() {
                fs::canonicalize(p).unwrap_or_else(|_| core::project::lexical_clean(p))
            } else {
                let joined = std::env::current_dir().unwrap_or_default().join(p);
                fs::canonicalize(&joined).unwrap_or_else(|_| core::project::lexical_clean(&joined))
            }
        };
        let target = normalize(path);
        let Some(l) = &self.loaded else {
            return None;
        };
        if self.project.dirty
            && l.recovery
                .path()
                .is_some_and(|active| normalize(&active) == target)
        {
            return Some(
                "这是当前书稿的自动恢复副本（尚未正式保存），删除前请先「保存项目」或放弃修改"
                    .to_owned(),
            );
        }
        if l.origin != DocumentOrigin::FormalProject
            && l.recovery_source
                .as_deref()
                .is_some_and(|src| normalize(src) == target)
        {
            return Some(
                "这是当前书稿的打开来源（恢复存档，尚未另存为正式项目），删除前请先「保存项目」"
                    .to_owned(),
            );
        }
        None
    }
    /// 清理候选：全局模式保留最近 N 份；按书籍模式每本书各保留最近 N 份
    /// （报告 Phase 2：多书交替编辑时旧书存档不被新书挤掉）。
    pub(super) fn cleanup_candidates(&self) -> Vec<PathBuf> {
        cleanup_paths(
            &self.project.recoveries,
            self.project.keep,
            self.project.keep_per_book,
        )
    }
    /// 保留最近 N 份恢复存档（份数可配置，可按书籍分组），清理更旧的；需二次确认。
    pub(super) fn request_recovery_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.project.cleanup_confirm {
            self.project.cleanup_confirm = false;
            let keep = self.project.keep;
            // NG-146（四轮）：批量清理同样消费统一保护策略——
            // 第一层：候选生成时排除受保护副本（dirty 活动副本/未另存恢复来源）；
            // 第二层：执行删除前逐个复查（候选生成后活动书稿可能变化）。
            let protected = self.protected_recovery_paths();
            let all_candidates = self.cleanup_candidates();
            // 第一层：候选生成时排除受保护副本（计入跳过数，提示仍然可见）。
            let mut skipped = all_candidates
                .iter()
                .filter(|p| protected.contains(*p))
                .count();
            let old: Vec<PathBuf> = all_candidates
                .into_iter()
                .filter(|p| !protected.contains(p))
                .collect();
            let mut n = 0;
            for p in old {
                // 第二层：执行删除前逐个复查（候选生成后活动书稿可能变化）。
                if self.recovery_protection_reason(&p).is_some() {
                    skipped += 1;
                    continue;
                }
                if fs::remove_file(&p).is_ok() {
                    n += 1;
                }
            }
            self.project.recoveries = project::recovery_infos();
            let scope = if self.project.keep_per_book {
                format!("每本书各保留最近 {keep} 份")
            } else {
                format!("保留最近 {keep} 份")
            };
            let note = if skipped > 0 {
                format!("，跳过 {skipped} 份受保护副本（当前书稿未正式保存）")
            } else {
                String::new()
            };
            self.report(format!("已清理 {n} 份旧恢复存档（{scope}）{note}"), cx);
        } else {
            self.project.cleanup_confirm = true;
            let scope = if self.project.keep_per_book {
                format!("每本书各保留最近 {} 份", self.project.keep)
            } else {
                format!("保留最近 {} 份", self.project.keep)
            };
            self.report(format!("再次点击确认：{scope}恢复存档，删除其余"), cx);
        }
        cx.notify();
    }
}

/// 恢复存档清理候选（纯逻辑）：入参须新→旧排序。
/// 全局模式保留最近 keep 份；按书籍模式每本书各保留最近 keep 份，
/// 无标题的存档按文件名（不含扩展名）归组。
fn cleanup_paths(
    recoveries: &[project::RecoveryInfo],
    keep: usize,
    per_book: bool,
) -> Vec<PathBuf> {
    if per_book {
        let mut groups: std::collections::BTreeMap<String, Vec<&project::RecoveryInfo>> =
            std::collections::BTreeMap::new();
        for info in recoveries {
            let title = info.title.clone().unwrap_or_else(|| {
                info.path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
            groups.entry(title).or_default().push(info);
        }
        // 全局新→旧，分组后组内仍保持新→旧。
        groups
            .values()
            .flat_map(|g| g.iter().skip(keep).map(|i| i.path.clone()))
            .collect()
    } else {
        recoveries
            .iter()
            .skip(keep)
            .map(|i| i.path.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NG-108：恢复存档文件名判定统一口径——旧版 recovery.ngproj、新版
    /// recovery-*.ngproj 都识别；正式项目不误判。
    #[test]
    fn is_recovery_file_name_covers_old_and_new_formats() {
        let f = |s: &str| is_recovery_file_name(Path::new(s));
        assert!(f("/tmp/recovery.ngproj"), "旧版单文件恢复存档必须识别");
        assert!(f("/tmp/recovery-123-456.ngproj"), "新版恢复存档必须识别");
        assert!(!f("/tmp/书.ngproj"), "正式项目不得误判");
        assert!(!f("/tmp/recovery.ngproj.bak"), "非 ngproj 后缀不识别");
        assert!(!f("/tmp/recovery.txt"));
    }

    fn info(path: &str, title: Option<&str>) -> project::RecoveryInfo {
        project::RecoveryInfo {
            path: PathBuf::from(path),
            title: title.map(str::to_owned),
            modified: None,
            bytes: 0,
        }
    }

    #[test]
    fn cleanup_paths_global_and_per_book_retention() {
        // 新→旧：书A 3 份、书B 2 份、无标题 1 份。
        let list = vec![
            info("/r/a1.ngproj", Some("书A")),
            info("/r/b1.ngproj", Some("书B")),
            info("/r/a2.ngproj", Some("书A")),
            info("/r/a3.ngproj", Some("书A")),
            info("/r/b2.ngproj", Some("书B")),
            info("/r/recovery-x.ngproj", None),
        ];
        // 全局保留 2 份：只留最新的 a1、b1。
        let old = cleanup_paths(&list, 2, false);
        assert_eq!(old.len(), 4);
        assert!(!old.contains(&PathBuf::from("/r/a1.ngproj")));
        assert!(!old.contains(&PathBuf::from("/r/b1.ngproj")));
        // 按书籍各保留 2 份：书A 删 a3，书B 全留，无标题按文件名归组全留。
        let old = cleanup_paths(&list, 2, true);
        assert_eq!(old, vec![PathBuf::from("/r/a3.ngproj")]);
        // 每书保留 5 份时无可清理；全局保留 6 份（全部）时无可清理。
        assert!(cleanup_paths(&list, 5, true).is_empty());
        assert!(cleanup_paths(&list, 6, false).is_empty());
    }
}
