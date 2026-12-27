//! 原生和 txtFormat 规则的 PCRE2 执行层、字面删除和预览流水线。

mod compat;

pub mod engine;
pub mod literal;
pub mod pipeline;
pub mod template;

pub use engine::{adapt_crlf_pattern, ByteRange, CompiledRule, Dialect, Mode, Rule, ScanOptions};
pub use literal::LiteralRemover;
pub use pipeline::{
    apply_sequential, Candidate, CandidateRisks, CandidateSource, Highlight, Pipeline,
    PipelinePreview, PipelineResult, PipelineStats,
};
pub use template::{render, unescape_replacement, Template, TemplateSeg};
