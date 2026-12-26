//! 只读检查：cargo run -p novel-genius-core --example kindle_check -- <文件> [文件...]
use novel_genius_core::kindle::{inspect, KindleInfo};
use std::{env, error::Error, fs, path::Path, process::ExitCode};

fn check(path: &Path) -> Result<KindleInfo, Box<dyn Error>> {
    Ok(inspect(&fs::read(path)?)?)
}

fn main() -> ExitCode {
    let paths = env::args_os().skip(1);
    if paths.len() == 0 {
        eprintln!("用法: kindle_check <文件> [文件...]");
        return ExitCode::from(2);
    }
    let mut status = ExitCode::SUCCESS;
    for arg in paths {
        let path = Path::new(&arg);
        match check(path) {
            Ok(info) => println!("{}: {info:?}", path.display()),
            Err(err) => {
                eprintln!("{}: {err}", path.display());
                status = ExitCode::FAILURE;
            }
        }
    }
    status
}
