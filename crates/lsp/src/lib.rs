//! # dtcloud-code-lsp
//!
//! A persistent, correctly-framed Language Server Protocol client for the
//! DeepSeek-Rust agent. Implements ROADMAP item **6.9 — LSP integration**.
//!
//! ## Why this crate exists
//!
//! The legacy `lsp_query` tool
//! lived in `tool-codegraph` and re-spawned a fresh LSP server on every call,
//! parsed responses line-by-line (which silently truncated multi-line JSON
//! bodies that rust-analyzer emits), and supported only three queries
//! (definition / hover / references). This crate is the dedicated home for a
//! real LSP client:
//!
//! - **Persistent** — one server child per language, kept warm across calls so
//!   rust-analyzer's multi-second index cost is paid once per session, not once
//!   per query.
//! - **Correctly framed** — Content-Length-prefixed framing per the LSP base
//!   protocol, byte-exact body reads, and a background reader pump that can
//!   handle interleaved server notifications.
//! - **Comprehensive** — covers all nine queries the agent finds useful:
//!   definition, typeDefinition, implementation, references, hover,
//!   documentSymbol, workspaceSymbol, and the call-hierarchy pair
//!   (incoming/outgoing).
//! - **Dependency-light** — zero new workspace deps beyond what core already
//!   pulls in (`tokio`, `serde`, `serde_json`, `tracing`, `thiserror`).
//!   Hand-rolled `Position`/`Location`/`Range` types instead of `lsp-types` to
//!   avoid ~40 extra transitive crates for a narrow feature surface.
//!
//! ## Layout
//!
//! | Module      | Responsibility                                             |
//! |-------------|------------------------------------------------------------|
//! | `protocol`  | JSON-RPC envelope + LSP position/range/location/symbol types |
//! | `transport` | `Content-Length` stdio framing (read & write)               |
//! | `detect`    | File-extension → server table; project-root discovery; URI helpers |
//! | `client`    | `LspClient` — owns the server, drives the handshake, exposes the query API |
//!
//! ## Quick start
//!
//! ```no_run
//! # use dtcloud_code_lsp::LspClient;
//! # async fn demo() -> dtcloud_code_core::error::Result<()> {
//! let client = LspClient::start_for_file("src/main.rs").await?;
//! let defs = client.definition("src/main.rs", 10, 5).await?;
//! for loc in &defs {
//!     println!("{}", loc.display());
//! }
//! client.shutdown().await;
//! # Ok(())
//! # }
//! ```

pub mod client;
pub mod detect;
pub mod pool;
pub mod protocol;
pub mod transport;

// Flat re-exports for the symbols callers actually use.
pub use client::LspClient;
pub use detect::{file_uri, find_project_root, language_id, server_for_file, LanguageServer};
pub use pool::{LspClientPool, PoolKey};
pub use protocol::{
    symbol_kind_name, CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall,
    DocumentSymbol, Location, Position, Range, SymbolInformation,
};
