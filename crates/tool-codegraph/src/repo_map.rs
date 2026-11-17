//! `repo_map`: Aider-style repository map.
//!
//! Walks the project, extracts symbol tags from each source file via real
//! tree-sitter grammars (using each grammar's bundled `TAGS_QUERY`), builds a
//! reference graph (file-level aggregation, Aider's algorithm), runs PageRank
//! to rank the most "central" symbols, and renders a token-budgeted outline
//! that lets the model see repository structure without scanning every file.
//!
//! Design notes:
//! - Cache is **process-level** (`RwLock<HashMap<PathBuf, CachedFile>>`) keyed by
//!   canonical path + mtime. agent is a single long-lived process, so an in-memory
//!   cache gives the same hit rate as sqlite with zero new dependencies and zero
//!   disk state to invalidate. The expensive step is tree-sitter parsing; PageRank
//!   itself runs every call (cheap, ~ms).
//! - Graph edges follow Aider's file-level aggregation: for every reference to
//!   symbol S in file F, ALL tags defined in F get an edge to S's definition
//!   sites. This captures file-level cohesion, not just symbol popularity.
//! - Reference graph is built across the whole repo per call; per-file tag
//!   extraction (the slow part) is what the cache protects.
//!
//! Reference: Aider `aider/repomap.py` `get_ranked_tags_map()` + `get_tags()`.

use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;
use streaming_iterator::StreamingIterator;
use tree_s::{Language, Parser, Query, QueryCursor};

/// Map source extension → language selector. Lowercase, no dot.
fn lang_for_ext(ext: &str) -> Option<Lang> {
    Some(match ext {
        "rs" => Lang::Rust,
        "py" => Lang::Python,
        "js" | "mjs" | "cjs" | "jsx" => Lang::Javascript,
        "ts" => Lang::Typescript,
        "tsx" => Lang::Tsx,
        "go" => Lang::Go,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lang {
    Rust,
    Python,
    Javascript,
    Typescript,
    Tsx,
    Go,
}

impl Lang {
    /// Return the tree-sitter `Language` and the bundled `TAGS_QUERY` source.
    fn language_and_query(self) -> (Language, &'static str) {
        match self {
            Lang::Rust => (
                tree_sitter_rust::LANGUAGE.into(),
                tree_sitter_rust::TAGS_QUERY,
            ),
            Lang::Python => (
                tree_sitter_python::LANGUAGE.into(),
                tree_sitter_python::TAGS_QUERY,
            ),
            Lang::Javascript => (
                tree_sitter_javascript::LANGUAGE.into(),
                tree_sitter_javascript::TAGS_QUERY,
            ),
            Lang::Typescript => (
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
                tree_sitter_typescript::TAGS_QUERY,
            ),
            Lang::Tsx => (
                tree_sitter_typescript::LANGUAGE_TSX.into(),
                tree_sitter_typescript::TAGS_QUERY,
            ),
            Lang::Go => (tree_sitter_go::LANGUAGE.into(), tree_sitter_go::TAGS_QUERY),
        }
    }
}

/// One symbol tag — Aider's `Tag` analogue.
#[derive(Clone, Debug)]
struct Tag {
    /// Path relative to the scan root, forward-slashed.
    rel_fname: String,
    /// 0-based line of the symbol's defining node.
    line: usize,
    /// Symbol identifier text.
    name: String,
    /// Normalised kind: `class` / `function` / `method` / `interface` / `module` / `macro`.
    kind: &'static str,
    /// True for `definition.*` captures, false for `reference.*`.
    is_def: bool,
}

/// Heuristic: drop `mod tests` / `mod test` definitions from the rendered map.
/// Rust's `#[cfg(test)] mod tests { use super::*; }` is ubiquitous and, under
/// file-level PageRank, would otherwise dominate the ranking: every cross-file
/// reference to a symbol in the same file pumps `tests`'s score too (it co-resides
/// with the referenced symbol). The module name alone is a strong enough signal
/// in Rust — non-test code essentially never defines a module literally named
/// `tests`/`test`. (Other languages either lack `definition.module` or don't
/// use these names for production code.)
fn is_test_module(t: &Tag) -> bool {
    t.kind == "module" && matches!(t.name.as_str(), "tests" | "test" | "test_mod")
}

/// Normalise a tree-sitter tags capture name (`definition.function`,
/// `reference.call`, …) into `(kind, is_def)`. Unknown captures are dropped.
fn classify_capture(capture: &str) -> Option<(&'static str, bool)> {
    // tree-sitter TAGS_QUERY convention: `<name>` (the identifier text),
    // `definition.<kind>` and `reference.<kind>` for structural captures.
    // NOTE: grammar use different suffixes for defs vs refs — e.g. Rust emits
    // `definition.function` but `reference.call`; the definition suffix is the
    // grammatical construct, the reference suffix is the usage kind.
    let (rest, is_def) = if let Some(r) = capture.strip_prefix("definition.") {
        (r, true)
    } else {
        let r = capture.strip_prefix("reference.")?;
        (r, false)
    };
    let kind = match rest {
        // definition suffixes
        "class" | "struct" => "class",
        "function" | "method" | "constructor" => "function",
        "interface" | "trait" => "interface",
        "module" => "module",
        "macro" => "macro",
        // reference suffixes
        "call" => "function",
        "implementation" => "interface",
        _ => "symbol",
    };
    Some((kind, is_def))
}

/// Compile-once, process-level cache of each grammar's `TAGS_QUERY`.
///
/// `Query::new` is the expensive step in `extract_tags` (it builds the query's
/// internal state machine); the grammar-bundled query source is static per
/// language, so we compile each one at most once per process and reuse the
/// result across every file. `Query: Send + Sync`, so a plain `LazyLock`
/// static gives a safe `&'static Query`.
fn lang_query(lang: Lang) -> std::result::Result<&'static Query, &'static tree_sitter::QueryError> {
    use std::sync::LazyLock;
    type Q = std::result::Result<Query, tree_sitter::QueryError>;
    fn compile(lang: Lang) -> Q {
        let (language, query_src) = lang.language_and_query();
        Query::new(&language, query_src)
    }
    static Q_RUST: LazyLock<Q> = LazyLock::new(|| compile(Lang::Rust));
    static Q_PYTHON: LazyLock<Q> = LazyLock::new(|| compile(Lang::Python));
    static Q_JAVASCRIPT: LazyLock<Q> = LazyLock::new(|| compile(Lang::Javascript));
    static Q_TYPESCRIPT: LazyLock<Q> = LazyLock::new(|| compile(Lang::Typescript));
    static Q_TSX: LazyLock<Q> = LazyLock::new(|| compile(Lang::Tsx));
    static Q_GO: LazyLock<Q> = LazyLock::new(|| compile(Lang::Go));
    let res: &'static Q = match lang {
        Lang::Rust => &Q_RUST,
        Lang::Python => &Q_PYTHON,
        Lang::Javascript => &Q_JAVASCRIPT,
        Lang::Typescript => &Q_TYPESCRIPT,
        Lang::Tsx => &Q_TSX,
        Lang::Go => &Q_GO,
    };
    res.as_ref()
}

/// Extract tags from one source file via tree-sitter + the language's TAGS_QUERY.
fn extract_tags(rel_fname: &str, source: &str, lang: Lang) -> Vec<Tag> {
    let language = lang.language_and_query().0;
    let query = match lang_query(lang) {
        Ok(q) => q,
        Err(e) => {
            tracing::warn!(error = %e, lang = ?lang, "TAGS_QUERY compile failed");
            return Vec::new();
        }
    };
    let mut parser = Parser::new();
    if let Err(e) = parser.set_language(&language) {
        tracing::warn!(error = %e, lang = ?lang, "tree-sitter set_language failed");
        return Vec::new();
    }
    let tree = match parser.parse(source, None) {
        Some(t) => t,
        None => return Vec::new(),
    };
    let cap_names: Vec<&str> = query.capture_names().to_vec();
    let name_idx = cap_names.iter().position(|c| *c == "name");

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), source.as_bytes());
    let mut out = Vec::new();
    while let Some(m) = matches.next() {
        // In each match: locate the `name` capture (the identifier text) and the
        // single `definition.*`/`reference.*` capture that classifies it.
        let mut name_text: Option<String> = None;
        let mut classified: Option<(&'static str, bool)> = None;
        for c in m.captures {
            let cname = cap_names.get(c.index as usize).copied().unwrap_or("");
            if Some(c.index as usize) == name_idx {
                if let Ok(t) = c.node.utf8_text(source.as_bytes()) {
                    let t = t.trim();
                    if !t.is_empty() {
                        name_text = Some(t.to_string());
                    }
                }
            } else if classified.is_none() {
                classified = classify_capture(cname);
            }
        }
        if let (Some(name), Some((kind, is_def))) = (name_text, classified) {
            out.push(Tag {
                rel_fname: rel_fname.to_string(),
                line: matches_root_line_zero(m.captures, source),
                name,
                kind,
                is_def,
            });
        }
    }
    // Dedupe by (file, line, name): Rust's TAGS_QUERY emits both
    // `definition.function` and `definition.method` for the same impl method;
    // other grammars occasionally double-match too. Keep the first occurrence.
    out.sort_by(|a, b| {
        a.rel_fname
            .cmp(&b.rel_fname)
            .then(a.line.cmp(&b.line))
            .then(a.name.cmp(&b.name))
    });
    out.dedup_by(|a, b| a.rel_fname == b.rel_fname && a.line == b.line && a.name == b.name);
    out
}

/// Determine the 0-based line for a matched tag. Prefer the structural capture's
/// start position (the `definition.*`/`reference.*` node), falling back to the
/// `name` capture's line, then 0.
fn matches_root_line_zero(caps: &[tree_s::QueryCapture], source: &str) -> usize {
    // The non-`name` capture is the structural node; its start row is the line.
    for c in caps {
        if c.node.start_byte() <= source.len() {
            return c.node.start_position().row;
        }
    }
    0
}

// ───────────────────────── per-file extraction cache ─────────────────────────

struct CachedFile {
    mtime: SystemTime,
    tags: Arc<Vec<Tag>>,
}

/// Upper bound on cached files. A large repo scan must not grow the cache in
/// proportion to every file ever visited — each entry pins a full tag list.
const MAX_CACHED_FILES: usize = 1024;

#[derive(Default)]
struct FileCache {
    entries: HashMap<PathBuf, CachedFile>,
    /// Insertion order for FIFO eviction; hits do not reorder.
    order: VecDeque<PathBuf>,
}

static FILE_CACHE: std::sync::LazyLock<RwLock<FileCache>> =
    std::sync::LazyLock::new(|| RwLock::new(FileCache::default()));

/// Extract tags for `abs_path`, hitting the process cache when mtime is unchanged.
/// `rel_fname` is the display path stored on each tag. The tag list is shared
/// via `Arc` so repeated hits don't clone it just to keep the cache entry.
fn extract_cached(abs_path: &Path, rel_fname: &str, lang: Lang) -> Arc<Vec<Tag>> {
    let mtime = abs_path
        .metadata()
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);

    if let Ok(cache) = FILE_CACHE.read() {
        if let Some(hit) = cache.entries.get(abs_path) {
            if hit.mtime == mtime {
                return Arc::clone(&hit.tags);
            }
        }
    }

    let source = match std::fs::read_to_string(abs_path) {
        Ok(s) => s,
        Err(_) => return Arc::new(Vec::new()),
    };
    let tags = Arc::new(extract_tags(rel_fname, &source, lang));

    if let Ok(mut cache) = FILE_CACHE.write() {
        let replacing = cache.entries.contains_key(abs_path);
        if !replacing && cache.entries.len() >= MAX_CACHED_FILES {
            if let Some(oldest) = cache.order.pop_front() {
                cache.entries.remove(&oldest);
            }
        }
        cache.entries.insert(
            abs_path.to_path_buf(),
            CachedFile {
                mtime,
                tags: Arc::clone(&tags),
            },
        );
        if !replacing {
            cache.order.push_back(abs_path.to_path_buf());
        }
    }
    tags
}

// ───────────────────────── reference graph + PageRank ─────────────────────────

/// Build Aider-style file-level edges over the tag list and rank via PageRank.
///
/// Returns scores aligned with `tags` (index → PageRank value). Definitions get
/// their accumulated score; references participate as transmitters.
fn pagerank(tags: &[Tag], damping: f64, iters: usize, tol: f64) -> Vec<f64> {
    let n = tags.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![1.0];
    }

    // Index tags by file and by defined name (lowercased for cross-file match,
    // matching how a textual reference resolves without scope resolution).
    let mut tags_by_file: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut defs_by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, t) in tags.iter().enumerate() {
        tags_by_file
            .entry(t.rel_fname.as_str())
            .or_default()
            .push(i);
        if t.is_def {
            defs_by_name
                .entry(t.name.to_lowercase())
                .or_default()
                .push(i);
        }
    }

    // Edges: cross-file only. A reference to symbol S from file F draws edges
    // from every tag in F to S's definitions in OTHER files. Same-file
    // self-references (a file using its own symbols) carry no structural
    // information — that's just internal cohesion, not inter-file dependency.
    let mut out: Vec<HashSet<usize>> = vec![HashSet::new(); n];
    for (file, file_tag_idxs) in &tags_by_file {
        let mut referenced: HashSet<String> = HashSet::new();
        for &t in file_tag_idxs {
            referenced.insert(tags[t].name.to_lowercase());
        }
        for name in referenced {
            let Some(defs) = defs_by_name.get(&name) else {
                continue;
            };
            for &t in file_tag_idxs {
                for &d in defs {
                    if t != d && tags[d].rel_fname.as_str() != *file {
                        out[t].insert(d);
                    }
                }
            }
        }
    }

    // PageRank power iteration with dangling-mass redistribution.
    let mut rank = vec![1.0 / n as f64; n];
    let mut new_rank = vec![0.0_f64; n];
    for _ in 0..iters {
        new_rank.fill((1.0 - damping) / n as f64);

        // Sum dangling mass (nodes with no out-edges) for uniform redistribution.
        let mut dangling = 0.0_f64;
        for (i, neighbors) in out.iter().enumerate() {
            if neighbors.is_empty() {
                dangling += rank[i];
            }
        }
        let dangling_share = damping * dangling / n as f64;
        for v in new_rank.iter_mut() {
            *v += dangling_share;
        }

        for (i, neighbors) in out.iter().enumerate() {
            if !neighbors.is_empty() {
                let share = damping * rank[i] / neighbors.len() as f64;
                for &j in neighbors {
                    new_rank[j] += share;
                }
            }
        }

        let delta: f64 = new_rank.iter().zip(&rank).map(|(a, b)| (a - b).abs()).sum();
        std::mem::swap(&mut rank, &mut new_rank);
        if delta < tol {
            break;
        }
    }
    rank
}

// ───────────────────────── rendering ─────────────────────────

/// Render the top-ranked definition tags grouped by file into an outline,
/// honouring a rough token budget (~4 chars/token).
fn render_map(tags: &[Tag], scores: &[f64], max_tokens: usize) -> String {
    let mut ranked: Vec<(usize, f64)> = tags
        .iter()
        .enumerate()
        .filter(|(_, t)| t.is_def && !is_test_module(t))
        .map(|(i, _)| (i, scores[i]))
        .collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    let char_budget = max_tokens.saturating_mul(4);
    let mut by_file: HashMap<&str, Vec<&Tag>> = HashMap::new();
    let mut used = 0_usize;
    let mut count = 0_usize;
    for (i, _score) in ranked {
        let t = &tags[i];
        let entry_len = t.name.len() + t.kind.len() + t.rel_fname.len() + 8;
        if used + entry_len > char_budget && count > 0 {
            break;
        }
        by_file.entry(t.rel_fname.as_str()).or_default().push(t);
        used += entry_len;
        count += 1;
    }

    let mut files: Vec<&str> = by_file.keys().copied().collect();
    files.sort();
    let mut out = String::new();
    for f in files {
        out.push_str(f);
        out.push_str(":\n");
        let mut ts = by_file[f].clone();
        ts.sort_by_key(|t| t.line);
        for t in ts {
            out.push_str("  • ");
            out.push_str(t.kind);
            out.push(' ');
            out.push_str(&t.name);
            out.push('\n');
        }
        out.push('\n');
    }
    out.push_str(&format!("({} symbols, ~{} tokens)", count, used / 4));
    out
}

// ───────────────────────── directory walk ─────────────────────────

/// Default ignore directories (VCS, build artefacts, vendored deps).
const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".dtcloud-code",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "venv",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    "vendor",
    "Pods",
];

fn is_ignored_dir(name: &str) -> bool {
    IGNORED_DIRS.contains(&name)
}

/// Recursively collect source files under `root`, returning (abs, rel, lang).
fn collect_sources(root: &Path) -> Vec<(PathBuf, String, Lang)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for ent in entries.flatten() {
            let ft = match ent.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            let path = ent.path();
            if ft.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !is_ignored_dir(name) {
                    stack.push(path);
                }
            } else if ft.is_file() {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if let Some(lang) = lang_for_ext(&ext) {
                    let rel = path
                        .strip_prefix(root)
                        .ok()
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_else(|| path.to_string_lossy().into_owned());
                    out.push((path, rel, lang));
                }
            }
        }
    }
    out
}

// ───────────────────────── Tool impl ─────────────────────────

pub struct RepoMap;

#[derive(Deserialize)]
struct Args {
    /// Directory to map (default: current dir).
    #[serde(default)]
    path: Option<String>,
    /// Approx token budget for the rendered outline (default 1024).
    #[serde(default = "default_max_tokens")]
    max_tokens: usize,
}

fn default_max_tokens() -> usize {
    1024
}

#[async_trait]
impl Tool for RepoMap {
    fn name(&self) -> &'static str {
        "repo_map"
    }
    fn description(&self) -> &'static str {
        "Aider-style repo map: tree-sitter tag extraction + PageRank ranking. \
         Returns a token-budgeted outline of the most central symbols in the codebase, \
         grouped by file. Lets you see repository structure without scanning every file."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Directory to map (default: current dir)" },
                "max_tokens": { "type": "integer", "description": "Approx token budget for the outline (default 1024)" }
            }
        })
    }
    fn read_only(&self) -> bool {
        true
    }
    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;
        let root = args.path.unwrap_or_else(|| ".".to_string());
        let max_tokens = args.max_tokens;

        // Repo walk + per-file parse + pagerank are all filesystem + CPU bound
        // (walks every source file, parses each, runs 200-iter pagerank). On a
        // large repo this can run tens of milliseconds to seconds — offload to
        // a blocking thread so the async runtime's workers stay responsive.
        tokio::task::spawn_blocking(move || -> Result<String> {
            let root_path = PathBuf::from(&root);
            let canonical = std::fs::canonicalize(&root_path).unwrap_or(root_path);

            let sources = collect_sources(&canonical);
            if sources.is_empty() {
                return Ok(format!("No source files found under {root}"));
            }

            // Per-file tag extraction (cached). Parse is CPU-bound; the cache
            // keeps repeated runs cheap.
            let mut all_tags: Vec<Tag> = Vec::new();
            let mut file_count = 0_usize;
            for (abs, rel, lang) in &sources {
                let tags = extract_cached(abs, rel, *lang);
                if !tags.is_empty() {
                    file_count += 1;
                }
                all_tags.extend(tags.iter().cloned());
            }

            if all_tags.is_empty() {
                return Ok(format!(
                    "No symbols extracted from {} source files under {root}",
                    sources.len()
                ));
            }

            let scores = pagerank(&all_tags, 0.85, 200, 1e-6);
            let rendered = render_map(&all_tags, &scores, max_tokens);
            Ok(format!(
                "{rendered}\n\n(scanned {file_count} files, {total} tags)",
                total = all_tags.len()
            ))
        })
        .await
        .map_err(|e| CoreError::ToolError(format!("repo_map task failed: {e}")))?
    }
}

// Re-export so `lib.rs` can reference the tree-sitter crate types we alias.
mod tree_s {
    pub use tree_sitter::{Language, Parser, Query, QueryCapture, QueryCursor};
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract(src: &str, lang: Lang) -> Vec<Tag> {
        extract_tags("test.rs", src, lang)
    }

    #[test]
    fn rust_extracts_struct_fn_trait() {
        let tags = extract(
            r#"
struct Foo { x: i32 }
fn bar(a: i32) -> i32 { a + 1 }
trait T { fn t(&self); }
const K: i32 = 5;
"#,
            Lang::Rust,
        );
        let defs: Vec<&str> = tags
            .iter()
            .filter(|t| t.is_def)
            .map(|t| t.name.as_str())
            .collect();
        assert!(defs.contains(&"Foo"), "defs={defs:?}");
        assert!(defs.contains(&"bar"), "defs={defs:?}");
        assert!(defs.contains(&"T"), "defs={defs:?}");
    }

    #[test]
    fn python_extracts_def_class() {
        let tags = extract_tags(
            "test.py",
            r#"
class Foo:
    def bar(self):
        pass

def baz():
    pass
"#,
            Lang::Python,
        );
        let defs: Vec<&str> = tags
            .iter()
            .filter(|t| t.is_def)
            .map(|t| t.name.as_str())
            .collect();
        assert!(defs.contains(&"Foo"), "defs={defs:?}");
        assert!(defs.contains(&"baz"), "defs={defs:?}");
    }

    #[test]
    fn javascript_extracts_function_class() {
        let tags = extract_tags(
            "test.js",
            r#"
function foo() {}
class Bar {}
const baz = () => {};
"#,
            Lang::Javascript,
        );
        let defs: Vec<&str> = tags
            .iter()
            .filter(|t| t.is_def)
            .map(|t| t.name.as_str())
            .collect();
        assert!(defs.contains(&"foo"), "defs={defs:?}");
        assert!(defs.contains(&"Bar"), "defs={defs:?}");
    }

    #[test]
    fn go_extracts_func_type() {
        let tags = extract_tags(
            "test.go",
            r#"
package main

func foo() int { return 1 }

type Bar struct { X int }
"#,
            Lang::Go,
        );
        let defs: Vec<&str> = tags
            .iter()
            .filter(|t| t.is_def)
            .map(|t| t.name.as_str())
            .collect();
        assert!(defs.contains(&"foo"), "defs={defs:?}");
        assert!(defs.contains(&"Bar"), "defs={defs:?}");
    }

    #[test]
    fn typescript_extracts_interface() {
        // NOTE: tree-sitter-typescript's bundled TAGS_QUERY (~573 bytes) is
        // sparse — for this snippet it reliably extracts the interface but does
        // not emit captures for `function`/`class`. We assert what the grammar
        // actually guarantees; broader coverage depends on the upstream query.
        let tags = extract_tags(
            "test.ts",
            r#"
interface Foo { x: number }
function bar(): void {}
class Baz {}
"#,
            Lang::Typescript,
        );
        let defs: Vec<&str> = tags
            .iter()
            .filter(|t| t.is_def)
            .map(|t| t.name.as_str())
            .collect();
        assert!(defs.contains(&"Foo"), "defs={defs:?}");
    }

    #[test]
    fn pagerank_empty_single() {
        assert_eq!(pagerank(&[], 0.85, 10, 1e-6), Vec::<f64>::new());
        let one = pagerank(
            &[Tag {
                rel_fname: "a".into(),
                line: 0,
                name: "x".into(),
                kind: "function",
                is_def: true,
            }],
            0.85,
            10,
            1e-6,
        );
        assert_eq!(one, vec![1.0]);
    }

    #[test]
    fn pagerank_ranks_referenced_def_higher() {
        // a() defined in a.rs, referenced from b.rs and c.rs.
        // b() defined in a.rs, never referenced.
        // Expect a's score > b's score.
        let tags = vec![
            Tag {
                rel_fname: "a.rs".into(),
                line: 0,
                name: "a".into(),
                kind: "function",
                is_def: true,
            },
            Tag {
                rel_fname: "a.rs".into(),
                line: 1,
                name: "b".into(),
                kind: "function",
                is_def: true,
            },
            Tag {
                rel_fname: "b.rs".into(),
                line: 0,
                name: "caller1".into(),
                kind: "function",
                is_def: true,
            },
            Tag {
                rel_fname: "b.rs".into(),
                line: 1,
                name: "a".into(),
                kind: "function",
                is_def: false,
            },
            Tag {
                rel_fname: "c.rs".into(),
                line: 0,
                name: "caller2".into(),
                kind: "function",
                is_def: true,
            },
            Tag {
                rel_fname: "c.rs".into(),
                line: 1,
                name: "a".into(),
                kind: "function",
                is_def: false,
            },
        ];
        let s = pagerank(&tags, 0.85, 200, 1e-6);
        let a_score = s[0];
        let b_score = s[1];
        assert!(
            a_score > b_score,
            "a ({a_score}) should outrank b ({b_score})"
        );
    }

    #[test]
    fn render_map_respects_budget() {
        let tags = vec![
            Tag {
                rel_fname: "a.rs".into(),
                line: 0,
                name: "aaaa".into(),
                kind: "function",
                is_def: true,
            },
            Tag {
                rel_fname: "a.rs".into(),
                line: 1,
                name: "bbbb".into(),
                kind: "function",
                is_def: true,
            },
            Tag {
                rel_fname: "a.rs".into(),
                line: 2,
                name: "cccc".into(),
                kind: "function",
                is_def: true,
            },
        ];
        let scores = vec![0.5, 0.3, 0.2];
        let out = render_map(&tags, &scores, 5); // tiny budget → at least 1 symbol
        assert!(out.contains("a.rs"));
        assert!(out.contains("aaaa"));
    }

    #[test]
    fn classify_capture_known() {
        assert_eq!(
            classify_capture("definition.function"),
            Some(("function", true))
        );
        assert_eq!(
            classify_capture("reference.call"),
            Some(("function", false))
        );
        assert_eq!(classify_capture("definition.class"), Some(("class", true)));
        assert_eq!(classify_capture("name"), None);
        assert_eq!(
            classify_capture("definition.unknown"),
            Some(("symbol", true))
        );
    }

    #[test]
    fn lang_for_ext_known() {
        assert_eq!(lang_for_ext("rs"), Some(Lang::Rust));
        assert_eq!(lang_for_ext("py"), Some(Lang::Python));
        assert_eq!(lang_for_ext("tsx"), Some(Lang::Tsx));
        assert_eq!(lang_for_ext("md"), None);
    }

    #[test]
    fn collect_sources_ignores_dirs() {
        let dir = tempdir();
        std::fs::write(dir.join("a.rs"), "fn a() {}").unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::write(dir.join("target/b.rs"), "fn b() {}").unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git/c.rs"), "fn c() {}").unwrap();
        let sources = collect_sources(&dir);
        let rels: Vec<&str> = sources.iter().map(|(_, r, _)| r.as_str()).collect();
        assert!(rels.contains(&"a.rs"));
        assert!(!rels.iter().any(|r| r.contains("target")));
        assert!(!rels.iter().any(|r| r.contains(".git")));
    }

    fn tempdir() -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-repomap-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }
}
