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
/// 转换失败不删除输入的 EPUB，也不覆盖已有目标。外部转换过程是阻塞式的。
pub fn convert_epub(
    exe: &Path,
    epub: &Path,
    destination: &Path,
    format: KindleFormat,
) -> Result<KindleInfo> {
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
    let status = command(exe, &source, &temp, format).status().map_err(|e| {
        Error::Book(format!(
            "无法启动 {}：{e}。可用 --converter 指定本机 Calibre 的 ebook-convert，或用 --format epub 仅生成 EPUB。",
            exe.display()
        ))
    })?;
    if !status.success() {
        return Err(Error::Book(format!(
            "Calibre 转换 {format:?} 失败：{status}"
        )));
    }
    let info = inspect(&fs::read(&temp)?)
        .map_err(|e| Error::Book(format!("Calibre 输出未通过结构检查：{e}")))?;
    if info.format != format {
        return Err(Error::Book(format!(
            "需要 {format:?}，转换器实际输出 {:?}",
            info.format
        )));
    }
    temp.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(info)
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
