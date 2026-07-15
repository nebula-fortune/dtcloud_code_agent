//! Tauri 命令模块入口。
//!
//! 实际实现全部在 `all.rs` 中（历史代码），此模块只做 re-export，
//! 供 `lib.rs` 的 `generate_handler!` 引用。

mod all;

// Re-export 所有公共类型和命令函数
pub use all::*;
