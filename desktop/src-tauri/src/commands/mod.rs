//! Tauri 命令模块入口。
//!
//! 按领域拆分为多个子模块，此处统一声明并 re-export，
//! 供 `lib.rs` 的 `generate_handler!` 引用。

mod activation;
mod agent_components;
mod agents;
mod chat;
mod code_review;
mod completion;
mod config;
mod daemon;
mod debug;
mod dtcloud;
mod dtframe;
mod figma;
mod fs;
mod git;
mod global_search;
mod mcp;
mod memory;
mod project;
mod provider_request;
mod qa_library;
mod resources;
mod rules;
mod runtime_registry;
mod search;
mod session_threads;
mod skills;
mod solo;
mod spec;
mod ssh;
mod state;
mod subagent_runs;
// symbols 模块仅剩正则符号提取逻辑，仅供单元测试使用（无对外命令）。
#[cfg(test)]
mod symbols;
mod tasks;
mod terminal;

pub use fs::*;
pub use state::*;
// agent 模块仅含内部 helper（pub(crate)/私有），无可对外 pub 的命令，故不 glob 导出。
pub use activation::*;
pub use agents::*;
pub use chat::*;
pub use code_review::*;
pub use completion::*;
pub use config::*;
pub use daemon::*;
pub use debug::*;
pub use dtcloud::*;
pub use dtframe::*;
pub use figma::*;
pub use git::*;
pub use global_search::*;
pub use mcp::*;
pub use memory::*;
pub use project::*;
pub use qa_library::*;
pub use resources::*;
pub use rules::*;
pub use runtime_registry::*;
pub use search::*;
pub use session_threads::*;
pub use skills::*;
pub use solo::*;
pub use spec::*;
pub use ssh::*;
pub use tasks::*;
pub use terminal::*;
