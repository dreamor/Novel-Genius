//! 只读格式整理演示。无参数展示自造样本，提供书稿路径时只报告计数，不输出正文。
use novel_genius_core::{
    diff::UndoStack,
    preset::{FormatOptions, Punctuation},
    text::decode_strict,
};
use std::{env, fs, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = env::args_os().nth(1);
    let input = match &path {
        Some(file) => decode_strict(&fs::read(file)?)?.0,
        None => include_str!("../tests/fixtures/txtformat/input.txt").to_owned(),
    };
    let options = FormatOptions {
        trim_trailing: true,
        punctuation: Punctuation::Chinese,
        compact_han: true,
        decode_han: true,
        ..Default::default()
    };
    let start = Instant::now();
    let preview = options.preview(&input)?;
    println!(
        "输入 {} 字节，候选 {} 处，预览耗时 {:?}",
        input.len(),
        preview.edits().len(),
        start.elapsed()
    );
    if path.is_none() {
        println!("{}", preview.text());
    }
    let mut stack = UndoStack::new();
    let result = preview.confirm_apply(&input, &mut stack)?;
    if stack.can_undo() {
        let restored = stack.undo(&result).unwrap()?;
        assert!(restored == input, "撤销未还原输入");
        assert!(stack.redo(&restored).unwrap()? == result, "重做不一致");
    } else {
        assert!(result == input);
    }
    println!("内存往返通过，未写入书稿");
    Ok(())
}
