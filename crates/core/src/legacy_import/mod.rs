//! 老工具配置导入器（规格见 docs/03-两款软件功能文档.md）。
//!
//! - [`txtformat`]：custreg.txt（21 条自定义正则，严格三行一组）、remove.txt（字面广告词典）、
//!   custerr.txt / replace.txt（错字/替换词对，推断格式，预览确认后替换）。
//!   后续：EasyPub config.xml。
//!
//! 导入只提取事实性规则数据，全部经我方 [`crate::rules`] 引擎重写执行。

pub mod txtformat;

pub use txtformat::{parse_custerr, parse_custreg, parse_remove, parse_replace, parse_review_list};
