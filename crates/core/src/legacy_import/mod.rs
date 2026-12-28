//! 老工具配置导入器（规格见 docs/03-两款软件功能文档.md）。
//!
//! - [`txtformat`]：custreg.txt（21 条自定义正则，严格三行一组）、remove.txt（字面广告词典）、
//!   custerr.txt / replace.txt（错字/替换词对，推断格式，预览确认后替换）。
//! - [`easypub`]：EasyPub config.xml / ereaders.xml 的**只读**解析（正则/选项/阅读器字体），
//!   仅报告与显式映射，不解释 .NET 方言、不自动应用。
//!
//! 导入只提取事实性规则数据，全部经我方 [`crate::rules`] 引擎重写执行。

pub mod easypub;
pub mod txtformat;

pub use easypub::{
    device_fonts, font_mapping_report, parse_config as parse_easypub_config, parse_ereaders,
    EasyPubConfig, EreaderModel,
};
pub use txtformat::{parse_custerr, parse_custreg, parse_remove, parse_replace, parse_review_list};
