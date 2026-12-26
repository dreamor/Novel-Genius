//! Calibre 桥接探针：仅转换内建的两章中文样本。绝不读取用户书库。
//! cargo run --locked --example kindle_smoke -- <新建输出目录> [ebook-convert 路径]
use novel_genius_core::kindle::{inspect, KindleFormat};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const SAMPLE: &str = r##"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>试灯</title></head>
<body><h1>试灯</h1><nav><a href="#pier">第一章</a> <a href="#boat">第二章</a></nav>
<h2 id="pier">第一章 码头</h2><p>　　岸上亮起一盏灯。</p>
<h2 id="boat">第二章 小船</h2><p>　　船头也亮起一盏灯。</p></body></html>"##;

fn command(program: &Path, dir: &Path, format: KindleFormat) -> (Command, PathBuf) {
    let (file, variant) = match format {
        KindleFormat::Dual => ("dual.mobi", Some("both")),
        KindleFormat::Mobi7 => ("legacy.mobi", Some("old")),
        KindleFormat::Kf8 => ("modern.azw3", None),
    };
    let output = dir.join(file);
    let mut cmd = Command::new(program);
    cmd.arg(dir.join("sample.html")).arg(&output).args([
        "--input-encoding",
        "utf-8",
        "--language",
        "zh-CN",
        "--chapter",
        "//h:h2",
        "--level1-toc",
        "//h:h2",
    ]);
    if let Some(t) = variant {
        cmd.args(["--mobi-file-type", t]);
    }
    (cmd, output)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let dir = PathBuf::from(
        args.next()
            .ok_or("用法: kindle_smoke <新建输出目录> [ebook-convert 路径]")?,
    );
    let mac = Path::new("/Applications/calibre.app/Contents/MacOS/ebook-convert");
    let exe = args.next().map(PathBuf::from).unwrap_or_else(|| {
        if cfg!(target_os = "macos") && mac.is_file() {
            mac.to_owned()
        } else {
            PathBuf::from("ebook-convert")
        }
    });
    if args.next().is_some() {
        return Err("参数过多".into());
    }
    if dir.exists() {
        return Err("请指定不存在的新目录，避免覆盖已有文件".into());
    }
    let status = Command::new(&exe).arg("--version").status().map_err(|e| {
        format!("无法启动 Calibre ebook-convert（{e}），请安装 Calibre 或指定路径；未生成电子书")
    })?;
    if !status.success() {
        return Err("转换器版本检测失败".into());
    }
    fs::create_dir(&dir)?;
    let dir = dir.canonicalize()?;
    fs::write(dir.join("sample.html"), SAMPLE)?;
    for format in [KindleFormat::Dual, KindleFormat::Mobi7, KindleFormat::Kf8] {
        let (mut cmd, output) = command(&exe, &dir, format);
        if !cmd.status()?.success() {
            return Err(format!("{format:?} 转换失败").into());
        }
        let info = inspect(&fs::read(&output)?)?;
        println!("{}: {info:?}", output.display());
        if info.format != format {
            return Err(format!("需要 {format:?}，实际为 {:?}", info.format).into());
        }
    }
    println!("容器检查完成，目录跳转、字体与排版需另行阅读器验证。");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_output_modes_and_paths() {
        let dir = Path::new("中文 路径");
        for (kind, name, mode) in [
            (KindleFormat::Dual, "dual.mobi", Some("both")),
            (KindleFormat::Mobi7, "legacy.mobi", Some("old")),
            (KindleFormat::Kf8, "modern.azw3", None),
        ] {
            let (cmd, output) = command(Path::new("ebook-convert"), dir, kind);
            let args: Vec<_> = cmd.get_args().collect();
            assert_eq!(args[0], dir.join("sample.html"));
            assert_eq!(args[1], output);
            assert_eq!(output, dir.join(name));
            assert_eq!(
                args.windows(2)
                    .find(|p| p[0] == "--mobi-file-type")
                    .map(|p| p[1].to_str().unwrap()),
                mode
            );
        }
    }
}
