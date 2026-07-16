//! `lsp_query`: query a Language Server for code intelligence.
//!
//! Spawns an LSP server (e.g. rust-analyzer) over stdio JSON-RPC, sends the
//! requested query, and returns the result as text.
//!
//! ## Backend
//!
//! Since ROADMAP **6.9** this tool delegates to the dedicated
//! [`dtcloud_code_lsp`](::dtcloud_code_lsp) crate, which provides:
//!
//! - Correct `Content-Length` framing (the old per-line parser here silently
//!   truncated multi-line JSON bodies emitted by some servers).
//! - Per-language project-root discovery (walks up for `Cargo.toml`,
//!   `package.json`, `go.mod`, …) so the server indexes the right tree.
//! - A richer query surface: 9 types instead of the original 3
//!   (definition, typeDefinition, implementation, references, hover,
//!   documentSymbol, workspaceSymbol, incomingCalls, outgoingCalls).
//!
//! The [`LspClient`] is cheap to clone and could in principle be kept warm
//! across calls; today each tool invocation still boots a fresh server
//! (matching the agent's request/response model), but the underlying crate is
//! ready for session-level pooling when the agent gains a long-lived tool
//! context.

use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use dtcloud_code_lsp::{symbol_kind_name, LspClient};
use serde::Deserialize;

pub struct LspQuery;

#[derive(Deserialize)]
struct Args {
    /// File path to query. Required for all queries except `workspaceSymbol`.
    #[serde(default)]
    file_path: Option<String>,
    /// 1-based line number. Required for position-bearing queries.
    #[serde(default)]
    line: Option<usize>,
    /// 1-based column number. Required for position-bearing queries.
    #[serde(default)]
    column: Option<usize>,
    /// Query type. See [`Args::default_query`] for the default.
    #[serde(default = "default_query")]
    query: String,
    /// Symbol-search query, only used for `workspaceSymbol`.
    #[serde(default)]
    symbol_query: Option<String>,
}

fn default_query() -> String {
    "definition".to_string()
}

#[async_trait]
impl Tool for LspQuery {
    fn name(&self) -> &'static str {
        "lsp_query"
    }

    fn description(&self) -> &'static str {
        "Query a Language Server for code intelligence. Query types: \
         'definition' (go-to-definition), 'typeDefinition', 'implementation', \
         'references' (find all references), 'hover' (type/doc on hover), \
         'documentSymbol' (top-level symbols in a file), 'workspaceSymbol' \
         (project-wide symbol search — requires symbol_query), \
         'incomingCalls' (callers of symbol at cursor), 'outgoingCalls' \
         (callees of symbol at cursor). \
         Position-bearing queries take file_path + line (1-based) + column (1-based)."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "file_path": { "type": "string", "description": "Path to the source file (required except for workspaceSymbol)" },
                "line": { "type": "integer", "description": "1-based line number (required for position-bearing queries)" },
                "column": { "type": "integer", "description": "1-based column number (required for position-bearing queries)" },
                "query": {
                    "type": "string",
                    "enum": [
                        "definition", "typeDefinition", "implementation",
                        "references", "hover", "documentSymbol",
                        "workspaceSymbol", "incomingCalls", "outgoingCalls"
                    ],
                    "description": "Type of LSP query (default: definition)"
                },
                "symbol_query": { "type": "string", "description": "Search string for workspaceSymbol queries" }
            }
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;

        // workspaceSymbol doesn't need a file; everything else does.
        let needs_file = args.query != "workspaceSymbol";
        let needs_pos = matches!(
            args.query.as_str(),
            "definition"
                | "typeDefinition"
                | "implementation"
                | "references"
                | "hover"
                | "incomingCalls"
                | "outgoingCalls"
        );

        let file_path = if needs_file {
            args.file_path
                .clone()
                .ok_or_else(|| CoreError::ToolError(format!(
                    "query '{}' requires file_path", args.query
                )))?
        } else {
            String::new()
        };

        // Position-bearing queries need both `line` and `column`. Validate
        // once up front and bind the validated values; the branches below use
        // these locals instead of unwrapping `Option`s (which the JSON schema
        // leaves optional), so a missing coordinate yields a clean `Err`
        // rather than a panic that crashes the agent process.
        let line = if needs_pos {
            args.line.ok_or_else(|| {
                CoreError::ToolError(format!(
                    "lsp_query: line and column are required for '{}' queries",
                    args.query
                ))
            })?
        } else {
            0
        };
        let column = if needs_pos {
            args.column.ok_or_else(|| {
                CoreError::ToolError(format!(
                    "lsp_query: line and column are required for '{}' queries",
                    args.query
                ))
            })?
        } else {
            0
        };

        // Boot the LSP client for this file's language.
        let client = if needs_file {
            LspClient::start_for_file(&file_path).await?
        } else {
            // workspaceSymbol: we still need a server, but we have no file to
            // pick one from. Try to detect from the cwd if it's a known project.
            LspClient::start_for_file(&pick_anchor_file_from_cwd().await).await?
        };

        let out = match args.query.as_str() {
            "definition" => {
                let locs = client
                    .definition(&file_path, line, column)
                    .await?;
                if locs.is_empty() {
                    "No definition found.".to_string()
                } else {
                    locs.iter().map(|l| l.display()).collect::<Vec<_>>().join("\n")
                }
            }
            "typeDefinition" => {
                let locs = client
                    .type_definition(&file_path, line, column)
                    .await?;
                if locs.is_empty() {
                    "No type definition found.".to_string()
                } else {
                    locs.iter().map(|l| l.display()).collect::<Vec<_>>().join("\n")
                }
            }
            "implementation" => {
                let locs = client
                    .implementation(&file_path, line, column)
                    .await?;
                if locs.is_empty() {
                    "No implementations found.".to_string()
                } else {
                    locs.iter().map(|l| l.display()).collect::<Vec<_>>().join("\n")
                }
            }
            "references" => {
                let locs = client
                    .references(&file_path, line, column)
                    .await?;
                if locs.is_empty() {
                    "No references found.".to_string()
                } else {
                    locs.iter().map(|l| l.display()).collect::<Vec<_>>().join("\n")
                }
            }
            "hover" => match client
                .hover(&file_path, line, column)
                .await?
            {
                Some(text) => text,
                None => "No hover information.".to_string(),
            },
            "documentSymbol" => {
                let syms = client.document_symbols(&file_path).await?;
                if syms.is_empty() {
                    "No symbols in document.".to_string()
                } else {
                    let mut out = Vec::new();
                    flatten_symbols(&syms, 0, &mut out);
                    out.join("\n")
                }
            }
            "workspaceSymbol" => {
                let q = args.symbol_query.as_deref().unwrap_or("");
                let syms = client.workspace_symbols(q).await?;
                if syms.is_empty() {
                    "No symbols matched.".to_string()
                } else {
                    syms.iter()
                        .map(|s| {
                            let kind = symbol_kind_name(s.kind);
                            let loc = s
                                .location
                                .as_ref()
                                .map(|l| format!("  {}", l.display()))
                                .unwrap_or_default();
                            let container = s
                                .container_name
                                .as_deref()
                                .map(|c| format!("  in {c}"))
                                .unwrap_or_default();
                            format!("{kind:<10} {}{container}{loc}", s.name)
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            }
            "incomingCalls" => {
                let items = client
                    .incoming_calls(&file_path, line, column)
                    .await?;
                if items.is_empty() {
                    "No incoming calls.".to_string()
                } else {
                    items
                        .iter()
                        .map(|i| format!("call from  {}", i.display()))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            }
            "outgoingCalls" => {
                let items = client
                    .outgoing_calls(&file_path, line, column)
                    .await?;
                if items.is_empty() {
                    "No outgoing calls.".to_string()
                } else {
                    items
                        .iter()
                        .map(|i| format!("calls      {}", i.display()))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            }
            other => {
                return Err(CoreError::ToolError(format!(
                    "unknown query type '{other}'. Supported: definition, typeDefinition, \
                     implementation, references, hover, documentSymbol, workspaceSymbol, \
                     incomingCalls, outgoingCalls"
                )));
            }
        };

        client.shutdown().await;
        Ok(out)
    }
}

/// Recursively flatten a `documentSymbol` tree into `(depth, kind, name, loc)` lines.
fn flatten_symbols(syms: &[dtcloud_code_lsp::DocumentSymbol], depth: usize, out: &mut Vec<String>) {
    for s in syms {
        let kind = symbol_kind_name(s.kind);
        let indent = "  ".repeat(depth);
        let detail = s
            .detail
            .as_deref()
            .filter(|d| !d.is_empty())
            .map(|d| format!("  {d}"))
            .unwrap_or_default();
        out.push(format!("{indent}{kind:<10} {}{detail}", s.name));
        if !s.children.is_empty() {
            flatten_symbols(&s.children, depth + 1, out);
        }
    }
}

/// For `workspaceSymbol` we have no anchor file. Walk the cwd looking for the
/// first source file whose extension we recognize, and use it to pick a server.
/// Falls back to `"."` (which `start_for_file` will reject with a clear error
/// listing supported extensions).
async fn pick_anchor_file_from_cwd() -> String {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    pick_anchor_file_in_dir(&cwd)
}

/// Dir-parameterized core of [`pick_anchor_file_from_cwd`], extracted so the
/// workspace-symbol fallback can be tested without mutating the process-global
/// cwd (which would race with other parallel tests in the same binary).
fn pick_anchor_file_in_dir(dir: &std::path::Path) -> String {
    let extensions = [
        "rs", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "py", "pyi", "go",
        "c", "h", "cc", "cpp", "cxx", "hpp", "hxx", "java", "cs", "rb",
    ];
    // Synchronous one-level-deep scan; the directory entry iterator is cheap
    // and avoids holding a tokio task across the call.
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            if let Some(ext) = std::path::Path::new(&p)
                .extension()
                .and_then(|e| e.to_str())
            {
                if extensions.contains(&ext) {
                    if let Some(s) = p.to_str() {
                        return s.to_string();
                    }
                }
            }
        }
    }
    ".".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn workspace_symbol_fallback_picks_source_file_from_dir() {
        // Use a temp dir with a known .rs file instead of mutating the
        // process-global cwd (which would race with other parallel tests).
        let tmp = std::env::temp_dir().join(format!("lsp-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let src = tmp.join("anchor.rs");
        std::fs::write(&src, "// anchor").unwrap();
        let picked = pick_anchor_file_in_dir(&tmp);
        assert!(picked.ends_with("anchor.rs"), "got: {picked}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn pick_anchor_file_in_empty_dir_falls_back_to_dot() {
        let tmp = std::env::temp_dir().join(format!("lsp-empty-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let picked = pick_anchor_file_in_dir(&tmp);
        assert_eq!(picked, ".");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn flatten_symbols_nested() {
        let child = dtcloud_code_lsp::DocumentSymbol {
            name: "child".into(),
            kind: 6,
            range: None,
            detail: None,
            children: vec![],
        };
        let parent = dtcloud_code_lsp::DocumentSymbol {
            name: "parent".into(),
            kind: 12,
            range: None,
            detail: Some("() -> ()".into()),
            children: vec![child],
        };
        let mut out = Vec::new();
        flatten_symbols(&[parent], 0, &mut out);
        assert_eq!(out.len(), 2);
        assert!(out[0].contains("Function"));
        assert!(out[0].contains("parent"));
        assert!(out[0].contains("() -> ()"));
        assert!(out[1].starts_with("  "));
        assert!(out[1].contains("Method"));
        assert!(out[1].contains("child"));
    }

    #[test]
    fn default_query_is_definition() {
        assert_eq!(default_query(), "definition");
    }
}
