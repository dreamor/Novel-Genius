//! 通过本机 Calibre 将 EPUB 转成 Kindle。调用方显式选择输出格式，不从扩展名推断。
use super::{inspect, KindleFormat, KindleInfo};
use crate::{Error, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// 优先使用显式路径；否则查找 macOS 常见安装位置或 PATH 中的 ebook-convert。
pub fn executable(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_owned();
    }
    let mac = Path::new("/Applications/calibre.app/Contents/MacOS/ebook-convert");
    if cfg!(target_os = "macos") && mac.is_file() {
        mac.to_owned()
    } else {
        "ebook-convert".into()
    }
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
