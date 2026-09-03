//! `lsp_query`: query a Language Server for code intelligence.
//!
//! Spawns an LSP server (e.g. rust-analyzer) over stdio JSON-RPC, sends the
//! requested query, and returns the result as text.
//!
//! ## Backend
//!
//! Since ROADMAP **6.9** this tool delegates to the dedicated
//! [`dtcloud_code_lsp`] crate, which provides:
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
use dtcloud_code_lsp::{symbol_kind_name, LspClientPool};
use serde::Deserialize;
use std::sync::{Arc, LazyLock};

pub struct LspQuery;

/// Process-global LSP client pool. `LspQuery` is a singleton (`&self` tool
/// impl) so it has nowhere to keep per-instance state; we lazy-init a
/// shared pool instead. Pooling cuts the per-call 5–30 s rust-analyzer
/// index warm-up for all but the first call to a given project root.
static POOL: LazyLock<Arc<LspClientPool>> = LazyLock::new(|| Arc::new(LspClientPool::new()));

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
         'documentSymbol' (top-level symbols in a file), 'diagnostic' (pull diagnostics for a file from the language server), 'workspaceSymbol' \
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
            args.file_path.clone().ok_or_else(|| {
                CoreError::ToolError(format!("query '{}' requires file_path", args.query))
            })?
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

        // Boot the LSP client for this file's language (pooled across calls).
        // The pool reuses a healthy entry for the same `(server, root)` so
        // rust-analyzer's cold-start cost is paid once per session, not per
        // tool invocation. On error after a query, we invalidate the entry
        // so the next call respawns instead of handing out a broken client.
        let (client, query_server, query_anchor) = if needs_file {
            let server =
                dtcloud_code_lsp::detect::server_for_file(&file_path).ok_or_else(|| {
                    CoreError::ToolError(format!(
                        "no LSP server registered for '{file_path}'. Supported extensions: \
                         .rs, .ts/.tsx/.mts/.cts, .js/.jsx/.mjs/.cjs, .py/.pyi, .go, \
                         .c/.h/.cc/.cpp/.cxx/.hpp/.hxx, .java, .cs, .rb"
                    ))
                })?;
            let key = POOL
                .key_for(&server, std::path::Path::new(&file_path))
                .await;
            let client = match POOL
                .get_or_start(&server, std::path::Path::new(&file_path))
                .await
            {
                Ok(c) => c,
                Err(e) => {
                    let _ = POOL.invalidate(&key).await;
                    return Err(e);
                }
            };
            (client, Some(server), std::path::PathBuf::from(&file_path))
        } else {
            // workspaceSymbol: we still need a server, but we have no file to
            // pick one from. Try to detect from the cwd if it's a known project.
            let anchor = pick_anchor_file_from_cwd().await;
            let server = dtcloud_code_lsp::detect::server_for_file(&anchor).ok_or_else(|| {
                CoreError::ToolError(format!(
                    "no LSP server could be detected from anchor '{anchor}'. \
                         Supported extensions: .rs, .ts/.tsx/.mts/.cts, .js/.jsx/.mjs/.cjs, \
                         .py/.pyi, .go, .c/.h/.cc/.cpp/.cxx/.hpp/.hxx, .java, .cs, .rb"
                ))
            })?;
            let key = POOL.key_for(&server, std::path::Path::new(&anchor)).await;
            let client = match POOL
                .get_or_start(&server, std::path::Path::new(&anchor))
                .await
            {
                Ok(c) => c,
                Err(e) => {
                    let _ = POOL.invalidate(&key).await;
                    return Err(e);
                }
            };
            (client, Some(server), std::path::PathBuf::from(anchor))
        };

        // Run the LSP query. Pool invalidation on Err ensures a poisoned
        // entry doesn't get handed to the next call.
        let query_result: Result<String> = (async {
            match args.query.as_str() {
                "definition" => {
                    let locs = client.definition(&file_path, line, column).await?;
                    if locs.is_empty() {
                        Ok("No definition found.".to_string())
                    } else {
                        Ok(locs
                            .iter()
                            .map(|l| l.display())
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "typeDefinition" => {
                    let locs = client.type_definition(&file_path, line, column).await?;
                    if locs.is_empty() {
                        Ok("No type definition found.".to_string())
                    } else {
                        Ok(locs
                            .iter()
                            .map(|l| l.display())
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "implementation" => {
                    let locs = client.implementation(&file_path, line, column).await?;
                    if locs.is_empty() {
                        Ok("No implementations found.".to_string())
                    } else {
                        Ok(locs
                            .iter()
                            .map(|l| l.display())
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "references" => {
                    let locs = client.references(&file_path, line, column).await?;
                    if locs.is_empty() {
                        Ok("No references found.".to_string())
                    } else {
                        Ok(locs
                            .iter()
                            .map(|l| l.display())
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "hover" => match client.hover(&file_path, line, column).await? {
                    Some(text) => Ok(text),
                    None => Ok("No hover information.".to_string()),
                },
                "documentSymbol" => {
                    let syms = client.document_symbols(&file_path).await?;
                    if syms.is_empty() {
                        Ok("No symbols in document.".to_string())
                    } else {
                        let mut out = Vec::new();
                        flatten_symbols(&syms, 0, &mut out);
                        Ok(out.join("\n"))
                    }
                }
                "diagnostic" => {
                    let (items, supported) = client.diagnostics(&file_path).await?;
                    if !supported {
                        Ok(format!(
                            "diagnostics not ready: language server '{}' did not report for this file within the wait window (cold-start cargo check can take longer); retry the query, or run the compiler via bash.",
                            client.server_name()
                        ))
                    } else if items.is_empty() {
                        Ok("No diagnostics: file is clean.".to_string())
                    } else {
                        let lines: Vec<String> = items
                            .iter()
                            .map(|d| {
                                let range_line = d
                                    .get("range")
                                    .and_then(|r| r.get("start"))
                                    .and_then(|p| p.get("line"))
                                    .and_then(serde_json::Value::as_u64)
                                    .map(|l| l + 1)
                                    .unwrap_or(0);
                                let severity = match d.get("severity").and_then(|v| v.as_u64()) {
                                    Some(1) => "error",
                                    Some(2) => "warning",
                                    Some(3) => "info",
                                    Some(4) => "hint",
                                    _ => "msg",
                                };
                                let source = d
                                    .get("source")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or("");
                                let msg = d
                                    .get("message")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or("");
                                format!("L{range_line} [{severity}] {source} {msg}")
                            })
                            .collect();
                        Ok(format!(
                            "{} diagnostics:
{}",
                            lines.len(),
                            lines.join("
")
                        ))
                    }
                }
                "workspaceSymbol" => {
                    let q = args.symbol_query.as_deref().unwrap_or("");
                    let syms = client.workspace_symbols(q).await?;
                    if syms.is_empty() {
                        Ok("No symbols matched.".to_string())
                    } else {
                        Ok(syms
                            .iter()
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
                            .join("\n"))
                    }
                }
                "incomingCalls" => {
                    let items = client.incoming_calls(&file_path, line, column).await?;
                    if items.is_empty() {
                        Ok("No incoming calls.".to_string())
                    } else {
                        Ok(items
                            .iter()
                            .map(|i| format!("call from  {}", i.display()))
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "outgoingCalls" => {
                    let items = client.outgoing_calls(&file_path, line, column).await?;
                    if items.is_empty() {
                        Ok("No outgoing calls.".to_string())
                    } else {
                        Ok(items
                            .iter()
                            .map(|i| format!("calls      {}", i.display()))
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                other => Err(CoreError::ToolError(format!(
                    "unknown query type '{other}'. Supported: definition, typeDefinition, \
                 implementation, references, hover, documentSymbol, workspaceSymbol, \
                 incomingCalls, outgoingCalls"
                ))),
            }
        })
        .await;

        // Pool-aware error path: if the query errored, evict the pooled
        // entry so the next call gets a fresh server.
        match query_result {
            Ok(s) => Ok(s),
            Err(e) => {
                if let Some(srv) = &query_server {
                    let key = POOL.key_for(srv, &query_anchor).await;
                    let _ = POOL.invalidate(&key).await;
                }
                Err(e)
            }
        }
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

/// For `workspaceSymbol` we have no anchor file. Walk the cwd looking for
/// the first source file (or language-specific marker) whose presence proves
/// the project layout, and use it to pick a server.
///
/// Falls back to `"."` (which `start_for_file` will reject with a clear error
/// listing supported extensions) when no anchor can be located.
async fn pick_anchor_file_from_cwd() -> String {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    pick_anchor_file_in_dir(&cwd).unwrap_or_else(|| ".".to_string())
}

/// Directories we never recurse into when hunting for an anchor file.
///
/// Bounding the search with both an exclude-list AND a depth limit is what
/// keeps `workspaceSymbol` from crawling a `node_modules` or `target/`
/// directory on a fresh checkout. The list is hand-curated; if you need
/// another, append rather than modify — removing entries silently changes
/// the search surface for everyone.
const ANCHOR_EXCLUDE_DIRS: &[&str] = &[
    "target",
    "node_modules",
    ".git",
    ".hg",
    ".svn",
    "dist",
    "build",
    ".next",
    ".turbo",
    "__pycache__",
    ".venv",
    "venv",
    ".idea",
    ".vscode",
];

/// Bounded recursion depth when hunting for an anchor file. 3 covers
/// `src/`, `crates/<name>/src/`, and `packages/<name>/src/` styles without
/// dipping into meaningless nested copies.
const ANCHOR_MAX_DEPTH: usize = 3;

/// Result of one anchor-file search step: a concrete file path that proves
/// the project layout.
#[derive(Debug, PartialEq, Eq)]
struct AnchorMatch {
    path: std::path::PathBuf,
}

/// The seed rules used by [`pick_anchor_file_in_dir`] to decide whether a
/// given entry is the "first proof" of the project. Each rule is a
/// (glob-pattern, description) pair; we match them in order — first hit
/// wins. Keeping this list as plain strings (rather than baking it into
/// the walker) makes new rules a one-liner.
const ANCHOR_RULES: &[AnchorRule] = &[
    // Project manifests come first — they're the cheapest, most
    // unambiguous proof of project kind.
    AnchorRule {
        kind: "rust-manifest",
        // Cargo.toml / Cargo.lock at the project root.
        pattern: "Cargo.toml",
    },
    AnchorRule {
        kind: "csharp-manifest",
        // *.csproj / *.sln (glob match — handled by matcher below).
        pattern: "*.csproj",
    },
    AnchorRule {
        kind: "csharp-sln",
        pattern: "*.sln",
    },
    AnchorRule {
        kind: "go-mod",
        pattern: "go.mod",
    },
    AnchorRule {
        kind: "java-pom",
        pattern: "pom.xml",
    },
    AnchorRule {
        kind: "java-gradle",
        pattern: "build.gradle",
    },
    AnchorRule {
        kind: "java-gradle-kts",
        pattern: "build.gradle.kts",
    },
    AnchorRule {
        kind: "js-pkg",
        pattern: "package.json",
    },
    AnchorRule {
        kind: "ts-tsconfig",
        pattern: "tsconfig.json",
    },
    // Fall back to ANY source file with a recognized extension last so the
    // matched-by-extension catch-all covers projects that haven't gotten
    // their manifest yet.
    AnchorRule {
        kind: "source-by-ext",
        // Special-cased in `pick_anchor_file_in_dir`: when pattern == "*"
        // we use the extension list below.
        pattern: "*",
    },
];

/// Single anchor-detection rule. `pattern == "*"` means "any file with a
/// recognized source extension"; other patterns are matched against the
/// file name with the simple `glob`-style wildcard rules documented in
/// [`filename_matches`].
#[derive(Debug, Clone, Copy)]
struct AnchorRule {
    #[allow(dead_code)]
    kind: &'static str,
    pattern: &'static str,
}

/// Extensions recognized by the "any source file" fallback rule.
const SOURCE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "py", "pyi", "go", "c", "h", "cc",
    "cpp", "cxx", "hpp", "hxx", "java", "cs", "rb",
];

/// Lightweight glob matcher: `*` matches any non-empty sequence of `?`/word
/// characters, `?` matches one character; everything else matches itself.
///
/// We don't pull in the `glob` crate for the handful of call-sites here —
/// the rules list is small and fixed, and a 6-line matcher is easier to
/// audit than a tree of dep updates. Supports the patterns the anchor
/// walker needs (`*.csproj`, `*.sln`, `Cargo.toml`).
fn filename_matches(pattern: &str, name: &str) -> bool {
    let p = pattern.as_bytes();
    let n = name.as_bytes();
    fn helper(p: &[u8], n: &[u8]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some(b'*'), _) => {
                // `*` matches any non-empty run including zero characters:
                // try skipping zero, one, two, ... chars in `n`.
                for k in 0..=n.len() {
                    if helper(&p[1..], &n[k..]) {
                        return true;
                    }
                }
                false
            }
            (Some(&pp), Some(&nn)) if pp == b'?' || pp == nn => helper(&p[1..], &n[1..]),
            _ => false,
        }
    }
    helper(p, n)
}

/// Walk `dir` looking for an anchor file using [`ANCHOR_RULES`]. Recurses
/// into subdirectories up to [`ANCHOR_MAX_DEPTH`] deep, skipping anything
/// in [`ANCHOR_EXCLUDE_DIRS`]. Returns the path of the first match, or
/// `None` if nothing in the bounded tree qualified.
///
/// Rule precedence (within each directory, depth-first):
/// 1. Manifests in `ANCHOR_RULES` listed before `source-by-ext`
/// 2. Source files recognized by extension (the trailing `*` rule)
fn pick_anchor_file_in_dir(dir: &std::path::Path) -> Option<String> {
    let mut found: Option<AnchorMatch> = None;
    walk_for_anchor(dir, 0, &mut found);
    found.map(|m| m.path.to_string_lossy().into_owned())
}

fn walk_for_anchor(dir: &std::path::Path, depth: usize, found: &mut Option<AnchorMatch>) {
    if found.is_some() || depth > ANCHOR_MAX_DEPTH {
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(_) => return,
    };
    // Manifests first: stage 1.
    let mut stage1_dirs: Vec<std::path::PathBuf> = Vec::new();
    let mut stage1_files: Vec<std::path::PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        let name = match entry.file_name().to_str() {
            Some(s) => s.to_string(),
            None => continue,
        };
        if p.is_dir() {
            // Skip excluded dirs (depth-first doesn't help if we'd skip).
            if !ANCHOR_EXCLUDE_DIRS.contains(&name.as_str()) {
                stage1_dirs.push(p);
            }
        } else if p.is_file() {
            // Check the non-catch-all rules first.
            for rule in ANCHOR_RULES {
                if rule.pattern == "*" {
                    continue;
                }
                if filename_matches(rule.pattern, &name) {
                    *found = Some(AnchorMatch { path: p });
                    return;
                }
            }
            stage1_files.push(p);
        }
    }
    // Stage 2: any source file (catch-all), but only if no manifest was found.
    if found.is_none() {
        for p in &stage1_files {
            if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                if SOURCE_EXTENSIONS.contains(&ext) {
                    *found = Some(AnchorMatch { path: p.clone() });
                    return;
                }
            }
        }
    }
    // Recurse into subdirectories.
    if found.is_none() {
        for d in &stage1_dirs {
            walk_for_anchor(d, depth + 1, found);
        }
    }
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
        let picked = pick_anchor_file_in_dir(&tmp).expect("must pick a file");
        assert!(picked.ends_with("anchor.rs"), "got: {picked}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn pick_anchor_file_in_empty_dir_returns_none() {
        let tmp = std::env::temp_dir().join(format!("lsp-empty-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let picked = pick_anchor_file_in_dir(&tmp);
        assert!(picked.is_none());
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// Cargo workspace layout: `repo/Cargo.toml` at root, sources under
    /// `crates/<name>/src/lib.rs`. Without recursing we'd only ever see
    /// the manifest, but the existing test confirms recursion finds the
    /// `.rs` in src/. We bound at depth 3 so `target/` deep trees don't
    /// drown us in matches.
    #[test]
    fn pick_anchor_recurses_into_src_for_rust_workspace() {
        let tmp = std::env::temp_dir().join(format!("lsp-rs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("crates/proj/src")).unwrap();
        std::fs::write(tmp.join("crates/proj/src/lib.rs"), "// lib").unwrap();
        // No Cargo.toml — should fall through to the .rs catch-all rule.
        let picked = pick_anchor_file_in_dir(&tmp).expect("must find anchor");
        assert!(picked.ends_with("lib.rs"), "got: {picked}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// C# projects use `*.csproj` (e.g. `Foo.csproj`) and `*.sln` files.
    /// A naive extension scan would miss these — `csproj`/`sln` aren't in
    /// the source-extension list. The glob matcher should hit them.
    #[test]
    fn pick_anchor_matches_glob_for_csharp() {
        let tmp = std::env::temp_dir().join(format!("lsp-cs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        // Project manifests use a basename like "Project.csproj" — only
        // the suffix is constant. Glob rule for *.csproj catches it.
        std::fs::write(tmp.join("MyApp.csproj"), "<Project/>").unwrap();
        let picked = pick_anchor_file_in_dir(&tmp).expect("must find csproj");
        assert!(picked.ends_with("MyApp.csproj"), "got: {picked}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// `*.sln` is the second C# matcher in the rule list. Build a
    /// workspace where the only top-level file is the solution.
    #[test]
    fn pick_anchor_matches_glob_for_csharp_sln() {
        let tmp = std::env::temp_dir().join(format!("lsp-sln-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("MyApp.sln"), "").unwrap();
        let picked = pick_anchor_file_in_dir(&tmp).expect("must find sln");
        assert!(picked.ends_with("MyApp.sln"), "got: {picked}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// `target/` and `node_modules/` deep-tree noise should never be
    /// recursed into. Build an empty root, a `node_modules/foo/index.js`
    /// at depth 2, and a real anchor at depth 2 in another subdir. The
    /// anchor must win.
    #[test]
    fn pick_anchor_skips_excluded_subdirs() {
        let tmp = std::env::temp_dir().join(format!("lsp-skip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let real = tmp.join("src");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("main.rs"), "// main").unwrap();
        // The decoy shouldn't be picked (excluded dir).
        std::fs::create_dir_all(tmp.join("node_modules/foo")).unwrap();
        std::fs::write(tmp.join("node_modules/foo/index.js"), "// decoy").unwrap();
        let picked = pick_anchor_file_in_dir(&tmp).expect("must find anchor");
        assert!(picked.ends_with("main.rs"), "got: {picked}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn filename_matches_basic_globs() {
        // Patterns the anchor rules actually need.
        assert!(filename_matches("*.csproj", "MyApp.csproj"));
        assert!(filename_matches("*.sln", "Solution.sln"));
        assert!(!filename_matches("*.csproj", "MyApp.sln"));
        assert!(filename_matches("Cargo.toml", "Cargo.toml"));
        assert!(!filename_matches("Cargo.toml", "Cargo.lock"));
        // `?` matches one character.
        assert!(filename_matches("a?c", "abc"));
        assert!(!filename_matches("a?c", "ac"));
        // Empty match behaviour.
        assert!(filename_matches("", ""));
        assert!(!filename_matches("", "x"));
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
