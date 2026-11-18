//! `DTCode` CLI — library crate.
//!
//! The binary in `src/main.rs` is the user-facing entry point; this library
//! exposes the same modules so integration tests in `tests/` and downstream
//! tools can construct the agent, build the HTTP router, and exercise
//! subcommands without going through the CLI surface.

pub mod commands;
pub mod text_match;
pub mod tui;
pub mod webui;
