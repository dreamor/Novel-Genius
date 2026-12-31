//! 通过本机 Calibre 将 EPUB 转成 Kindle。调用方显式选择输出格式，不从扩展名推断。
use super::{inspect, KindleFormat, KindleInfo};
use crate::{Error, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// 平台常见安装位置（Windows 默认不把 ebook-convert 加入 PATH，必须显式探测）。
fn standard_locations() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if cfg!(target_os = "macos") {
        out.push(PathBuf::from(
            "/Applications/calibre.app/Contents/MacOS/ebook-convert",
        ));
    }
    if cfg!(target_os = "windows") {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(root) = std::env::var_os(var) {
                let root = PathBuf::from(root);
                out.push(root.join("Calibre2").join("ebook-convert.exe"));
                if var == "LOCALAPPDATA" {
                    out.push(
                        root.join("Programs")
                            .join("Calibre2")
                            .join("ebook-convert.exe"),
                    );
                }
            }
        }
    }
    out
}

fn find_in_path() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["ebook-convert.exe", "ebook-convert"]
    } else {
        &["ebook-convert"]
    };
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 定位本机真实存在的 Calibre 转换器：显式路径优先，其次平台常见安装位置，最后 PATH。
/// 返回 `None` 表示本机未找到可用转换器。
pub fn locate(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return path.is_file().then(|| path.to_owned());
    }
    standard_locations()
        .into_iter()
        .find(|p| p.is_file())
        .or_else(find_in_path)
}

/// 优先使用显式路径；否则探测本机 Calibre，找不到时退回 PATH 命令名。
pub fn executable(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_owned();
    }
    locate(None).unwrap_or_else(|| "ebook-convert".into())
}

fn command(exe: &Path, input: &Path, output: &Path, format: KindleFormat) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg(input).arg(output).stdin(Stdio::null());
    match format {
        KindleFormat::Dual => {
            cmd.args(["--mobi-file-type", "both"]);
        }
        KindleFormat::Mobi7 => {
            cmd.args(["--mobi-file-type", "old"]);
        }
        KindleFormat::Kf8 => {} // 由 Calibre 的 AZW3 输出插件负责。
    }
    cmd
}

/// 在目标文件所在目录暂存。只发布通过基本容器校验且与请求格式一致的结果。
/// 转换失败不删除输入的 EPUB，也不覆盖已有目标。默认超时 30 分钟、无取消标志。
pub fn convert_epub(
    exe: &Path,
    epub: &Path,
    destination: &Path,
    format: KindleFormat,
) -> Result<KindleInfo> {
    convert_epub_controlled(exe, epub, destination, format, None, DEFAULT_TIMEOUT)
        .map(|(info, _hash)| info)
}

/// R14/P0-02：从**已验证 EPUB 字节**建立独立私有临时快照转换单个格式。
/// 快照位于私有临时目录（非公开输出目录），转换结束即随目录销毁；多格式各自
/// 从同一份内存字节建立独立快照，避免共用工作快照在格式之间被替换/混用。
/// 返回（容器信息, 成品内容摘要），摘要在临时阶段与容器复查绑定同份字节。
pub fn convert_epub_bytes(
    exe: &Path,
    epub_bytes: &[u8],
    destination: &Path,
    format: KindleFormat,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    timeout: std::time::Duration,
) -> Result<(KindleInfo, u64)> {
    // 私有临时目录：快照不落在公开输出目录，转换后即销毁，不在成品目录留下
    // 可被替换的工作文件。快照须带 .epub 扩展名（Calibre 要求输入有扩展名）。
    let snap_dir = tempfile::tempdir()?;
    let snap_path = snap_dir.path().join("input.epub");
    fs::write(&snap_path, epub_bytes)?;
    convert_epub_controlled(exe, &snap_path, destination, format, cancel, timeout)
}

/// 外部转换默认超时：大型书籍转换可能需要数分钟，超时视为失败并保留 EPUB。
pub const DEFAULT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// 可管理的转换执行：支持超时与协作取消。超时/取消会终止子进程，
/// 保留输入 EPUB 与已有目标，错误信息附带转换器 stderr 尾部供诊断。
pub fn convert_epub_controlled(
    exe: &Path,
    epub: &Path,
    destination: &Path,
    format: KindleFormat,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    timeout: std::time::Duration,
) -> Result<(KindleInfo, u64)> {
    let suffix = if format == KindleFormat::Kf8 {
        "azw3"
    } else {
        "mobi"
    };
    if destination.extension().and_then(|v| v.to_str()) != Some(suffix) {
        return Err(Error::Book(format!("{format:?} 需要 .{suffix} 输出文件")));
    }
    if destination.try_exists()? {
        return Err(Error::Book(format!("拒绝覆盖 {}", destination.display())));
    }
    let source = epub.canonicalize()?;
    let dir = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let temp = tempfile::Builder::new()
        .prefix("ng-convert-")
        .suffix(&format!(".{suffix}"))
        .tempfile_in(dir)?
        .into_temp_path();
    let mut child = command(exe, &source, &temp, format)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            Error::Book(format!(
                "无法启动 {}：{e}。可用 --converter 指定本机 Calibre 的 ebook-convert，或用 --format epub 仅生成 EPUB。",
                exe.display()
            ))
        })?;
    // 并发排空 stderr：若父进程等到子进程退出才读，诊断输出填满管道缓冲区时
    // 子进程会阻塞写 stderr 而永不退出，转换卡到超时。后台线程持续读取避免死锁。
    // 有限尾部缓冲（最多 64KiB）避免海量日志占内存；经通道回传，主流程限时接收，
    // 辅助进程仍持有管道时不无限等待（R12 6.2）。
    let stderr_pipe = child.stderr.take();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        const CAP: usize = 64 * 1024;
        let mut tail: std::collections::VecDeque<u8> = std::collections::VecDeque::new();
        if let Some(mut pipe) = stderr_pipe {
            use std::io::Read;
            let mut buf = [0u8; 8192];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        for &b in &buf[..n] {
                            if tail.len() == CAP {
                                tail.pop_front();
                            }
                            tail.push_back(b);
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        let _ = stderr_tx.send(tail.into_iter().collect::<Vec<u8>>());
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Book(format!(
                        "Calibre 转换 {format:?} 已取消；EPUB 已保留：{}",
                        epub.display()
                    )));
                }
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Book(format!(
                        "Calibre 转换 {format:?} 超时（{} 秒）已终止；EPUB 已保留：{}",
                        timeout.as_secs(),
                        epub.display()
                    )));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => {
                return Err(Error::Book(format!("等待 Calibre 转换失败：{e}")));
            }
        }
    };
    // 限时接收 stderr 尾部：转换程序退出后辅助进程仍持有管道时不无限阻塞。
    let stderr_bytes = stderr_rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or_default();
    let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
    if !status.success() {
        let tail: String = stderr
            .chars()
            .rev()
            .take(400)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return Err(Error::Book(format!(
            "Calibre 转换 {format:?} 失败：{status}{}{}",
            if tail.trim().is_empty() { "" } else { "；" },
            tail.trim()
        )));
    }
    // 在临时文件阶段一次性读取：容器复查与内容摘要建立在同份字节上（R13 P1-01）。
    let bytes = fs::read(&temp)?;
    let info =
        inspect(&bytes).map_err(|e| Error::Book(format!("Calibre 输出未通过结构检查：{e}")))?;
    if info.format != format {
        return Err(Error::Book(format!(
            "需要 {format:?}，转换器实际输出 {:?}",
            info.format
        )));
    }
    let content_hash = crate::batch::hash_bytes(&bytes);
    temp.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok((info, content_hash))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_profiles_and_spaces_in_path() {
        for (kind, mode) in [
            (KindleFormat::Dual, Some("both")),
            (KindleFormat::Mobi7, Some("old")),
            (KindleFormat::Kf8, None),
        ] {
            let cmd = command(
                Path::new("ebook-convert"),
                Path::new("中文 书.epub"),
                Path::new("目标 书"),
                kind,
            );
            let args: Vec<_> = cmd.get_args().collect();
            assert_eq!(args[0], "中文 书.epub");
            assert_eq!(args[1], "目标 书");
            assert_eq!(
                args.windows(2)
                    .find(|w| w[0] == "--mobi-file-type")
                    .map(|w| w[1].to_str().unwrap()),
                mode
            );
        }
    }

    #[test]
    fn locate_resolves_explicit_path_and_rejects_missing() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("ebook-convert.exe");
        assert_eq!(locate(Some(&exe)), None);
        assert_eq!(executable(Some(&exe)), exe);
        fs::write(&exe, b"stub").unwrap();
        assert_eq!(locate(Some(&exe)), Some(exe.clone()));
        assert_eq!(executable(Some(&exe)), exe);
    }

    #[test]
    fn standard_locations_cover_windows_calibre2_and_macos_app() {
        let list = standard_locations();
        let joined = list
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        if cfg!(target_os = "windows") {
            assert!(joined
                .iter()
                .any(|p| p.contains("Calibre2") && p.ends_with("ebook-convert.exe")));
        }
        if cfg!(target_os = "macos") {
            assert!(joined
                .iter()
                .any(|p| p.ends_with("/Applications/calibre.app/Contents/MacOS/ebook-convert")));
        }
    }

    #[cfg(unix)]
    #[test]
    fn convert_timeout_and_cancel_kill_child_and_preserve_input() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::{atomic::AtomicBool, Arc};
        use std::time::Duration;
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let input = dir.join("book.epub");
        fs::write(&input, b"source").unwrap();
        let exe = dir.join("fake-convert");
        fs::write(&exe, "#!/bin/sh\nsleep 30\n").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let out = dir.join("book.mobi");
        // 超时：终止子进程，保留输入，不发布目标。
        let err = convert_epub_controlled(
            &exe,
            &input,
            &out,
            KindleFormat::Dual,
            None,
            Duration::from_millis(300),
        )
        .unwrap_err();
        assert!(err.to_string().contains("超时"), "{err}");
        assert!(!out.exists());
        assert_eq!(fs::read(&input).unwrap(), b"source");
        // 取消：同样终止并保留输入。
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let err = convert_epub_controlled(
            &exe,
            &input,
            &out,
            KindleFormat::Dual,
            Some(&cancel),
            Duration::from_secs(30),
        )
        .unwrap_err();
        assert!(err.to_string().contains("已取消"), "{err}");
        assert!(!out.exists());
        // 暂存文件不残留。
        assert!(fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .all(|e| !e.file_name().to_string_lossy().starts_with("ng-convert-")));
    }

    #[test]
    fn failure_preserves_input_and_existing_output() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let input = dir.join("book.epub");
        let out = dir.join("book.mobi");
        fs::write(&input, b"source").unwrap();
        let convert = || convert_epub(&dir.join("missing"), &input, &out, KindleFormat::Dual);
        assert!(convert().is_err());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
        fs::write(&out, b"previous").unwrap();
        assert!(convert().is_err());
        assert_eq!(fs::read(input).unwrap(), b"source");
        assert_eq!(fs::read(out).unwrap(), b"previous");
    }
}
