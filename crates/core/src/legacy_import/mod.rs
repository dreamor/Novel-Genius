//! 老工具配置导入器（doc 05 §4）。
//!
//! - [`txtformat`]：custreg.txt（21 条自定义正则，严格三行一组）、remove.txt（字面广告词典）。
//!   后续：custerr.txt（自定义错字）、replace.txt（替换对）、EasyPub config.xml。
//!
//! 导入只提取事实性规则数据，全部经我方 [`crate::rules`] 引擎重写执行。

pub mod txtformat;

pub use txtformat::{parse_custreg, parse_remove, parse_review_list};
