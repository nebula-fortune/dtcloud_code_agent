//! ast_find：ast-grep pattern DSL 的结构化检索工具（batch10 S4）。
//!
//! 语义适配 omp discovery.rs：1-based 行/列 + 字节偏移（range 0 基）、
//! captures 输出、`next_offset` 分页（未到总数才给）；5 秒扫描预算 +
//! 截断标注（与 ranked_find 同款纪律）。与 `ast_search` 的分工：
//! ast_search 收 tree-sitter Query S-expression（强类型、capture 显式），
//! 本工具收 ast-grep pattern——代码片段形态 + `$META` 元变量，
//! 更贴近「写出想找的代码长什么样」的使用方式。

use ast_grep_core::tree_sitter::LanguageExt;
use ast_grep_core::NodeMatch;
use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ast::{lang_for_path, Lang};
use crate::ast_grep_lang::compile_pattern;

/// 硬预算：超时即截断并标注（omp 同款 5 秒）。
const SCAN_BUDGET: Duration = Duration::from_secs(5);
/// 扫描文件数上限。
const MAX_FILES: usize = 10_000;
/// 单文件读入上限；超限计 skipped_oversized。
const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// 二进制检测窗口（S2 grep_tool 同语义）。
const BINARY_PROBE_BYTES: usize = 64 * 1024;
/// 命中文本展示宽度截断（omp 240 列）。
const EVIDENCE_COLUMNS: usize = 240;
const MAX_LIMIT: usize = 200;

pub struct AstFind {
    /// 本会话工作根：相对 `root` 参数解析到它下面（并行 + worktree 隔离需要）。
    workspace_root: Option<std::sync::Arc<std::path::PathBuf>>,
}

impl AstFind {
    #[must_use]
    pub fn new() -> Self {
        Self {
            workspace_root: None,
        }
    }

    /// 指定本会话工作根（缺省 = 按进程 cwd 解析，行为与改动前一致）。
    #[must_use]
    pub fn with_workspace_root(mut self, root: std::sync::Arc<std::path::PathBuf>) -> Self {
        self.workspace_root = Some(root);
        self
    }
}

impl Default for AstFind {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    /// ast-grep pattern：代码片段形态，`$A`/`$B` 为元变量，`$$$` 为多变量。
    pattern: String,
    /// 搜索根目录（默认当前目录）。
    #[serde(default)]
    root: Option<String>,
    /// 限定语言 rust|python|javascript|typescript|tsx|go（缺省按扩展名识别）。
    #[serde(default)]
    lang: Option<String>,
    /// 最大返回命中数（默认 50，上限 200）。
    #[serde(default = "default_limit")]
    limit: usize,
    /// 分页起点：跳过前 N 个命中（跨文件递减，omp 同语义）。
    #[serde(default)]
    offset: usize,
}

fn default_limit() -> usize {
    50
}

fn lang_from_name(name: &str) -> Option<Lang> {
    Some(match name.to_lowercase().as_str() {
        "rust" => Lang::Rust,
        "python" => Lang::Python,
        "javascript" | "js" => Lang::Javascript,
        "typescript" | "ts" => Lang::Typescript,
        "tsx" => Lang::Tsx,
        "go" => Lang::Go,
        _ => return None,
    })
}

/// 受支持扩展名集合（lang 限定时只收该语言的扩展名）。
fn ext_set(lang: Option<Lang>) -> HashSet<String> {
    let all = ["rs", "py", "js", "mjs", "cjs", "jsx", "ts", "tsx", "go"];
    all.iter()
        .filter(|ext| match lang {
            Some(l) => lang_for_ext_filter(ext, l),
            None => true,
        })
        .map(|ext| (*ext).to_string())
        .collect()
}

fn lang_for_ext_filter(ext: &str, want: Lang) -> bool {
    crate::ast::lang_for_ext(ext) == Some(want)
}

/// 异步收集候选文件（排序确定、跳过隐藏目录与构建产物；与 ast_search
/// 的 walk_and_search 同一套跳过规则，但只收集不处理）。
async fn collect_files(
    dir: &Path,
    exts: &HashSet<String>,
    files: &mut Vec<PathBuf>,
    truncated: &mut bool,
) {
    if files.len() >= MAX_FILES {
        *truncated = true;
        return;
    }
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(_) => return,
    };
    let mut children: Vec<PathBuf> = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        children.push(entry.path());
    }
    children.sort();
    for path in children {
        let Ok(ft) = tokio::fs::metadata(&path).await else {
            continue;
        };
        if ft.is_dir() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "target" | "node_modules" | "__pycache__" | "dist" | "build"
                )
            {
                continue;
            }
            Box::pin(collect_files(&path, exts, files, truncated)).await;
        } else if ft.is_file() {
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !exts.contains(ext) {
                continue;
            }
            if files.len() >= MAX_FILES {
                *truncated = true;
                return;
            }
            files.push(path);
        }
    }
}

/// 单个命中（打平为 JSON 友好结构）。
struct Hit {
    path: String,
    kind: String,
    text: String,
    /// (1-based line, 1-based char column, 0-based byte offset)
    start: (usize, usize, usize),
    end: (usize, usize, usize),
    /// capture 名 → 文本（截断后）。
    captures: Vec<(String, String)>,
}

/// 节点命中字段（kind/文本/起止位置），避免过长的元组类型。
struct HitFields {
    kind: String,
    text: String,
    start: (usize, usize, usize),
    end: (usize, usize, usize),
}

struct ScanOut {
    files_scanned: usize,
    skipped_oversized: usize,
    scan_truncated: bool,
    /// offset 分页跳过后收集的命中。
    hits: Vec<Hit>,
    /// true 表示命中数超过 limit，还有更多（next_offset = offset+limit）。
    hits_truncated: bool,
    /// pattern 在某些语言的 grammar 下编译失败（跨语言扫描时跳过该语言）。
    lang_compile_skips: Vec<String>,
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        text.chars().take(max).collect::<String>() + "…"
    }
}

fn node_hit_fields(m: &NodeMatch<'_, ast_grep_core::tree_sitter::StrDoc<Lang>>) -> HitFields {
    let node = m.get_node();
    let range = node.range();
    let sp = node.start_pos();
    let ep = node.end_pos();
    HitFields {
        kind: node.kind().to_string(),
        text: truncate_chars(&node.text(), EVIDENCE_COLUMNS),
        start: (sp.line() + 1, sp.column(node) + 1, range.start),
        end: (ep.line() + 1, ep.column(node) + 1, range.end),
    }
}

/// 同步扫描：逐文件 parse + find_all，预算/上限在循环内检查。
fn scan(
    pattern_src: &str,
    lang_filter: Option<Lang>,
    files: &[PathBuf],
    offset: usize,
    limit: usize,
) -> ScanOut {
    let started = Instant::now();
    let mut out = ScanOut {
        files_scanned: 0,
        skipped_oversized: 0,
        scan_truncated: false,
        hits: Vec::new(),
        hits_truncated: false,
        lang_compile_skips: Vec::new(),
    };

    // 每语言只编译一次：compile 失败在跨语言扫描时跳过该语言；
    // lang_filter 指定时失败即整体报错（调用方区分）。
    let mut patterns: HashMap<Lang, Option<Arc<ast_grep_core::Pattern>>> = HashMap::new();
    let collect_hit = |m: &NodeMatch<'_, ast_grep_core::tree_sitter::StrDoc<Lang>>,
                       path: &str,
                       out: &mut ScanOut| {
        let HitFields {
            kind,
            text,
            start,
            end,
        } = node_hit_fields(m);
        let env = m.get_env();
        let mut captures = Vec::new();
        for var in env.get_matched_variables() {
            if let ast_grep_core::meta_var::MetaVariable::Capture(id, _) = var {
                if let Some(cap) = env.get_match(&id) {
                    captures.push((id.clone(), truncate_chars(&cap.text(), EVIDENCE_COLUMNS)));
                }
            }
        }
        out.hits.push(Hit {
            path: path.to_string(),
            kind,
            text,
            start,
            end,
            captures,
        });
    };

    let mut skip = offset;
    for path in files {
        if started.elapsed() >= SCAN_BUDGET {
            out.scan_truncated = true;
            break;
        }
        if out.hits.len() > limit {
            // 已拿到 limit+1 个命中：足以判定还有更多，无需继续。
            break;
        }
        let Ok(md) = std::fs::metadata(path) else {
            continue;
        };
        if md.len() > MAX_FILE_BYTES {
            out.skipped_oversized += 1;
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if bytes.iter().take(BINARY_PROBE_BYTES).any(|&b| b == 0) {
            continue;
        }
        let lang = lang_filter.or_else(|| lang_for_path(path));
        let Some(lang) = lang else {
            continue;
        };
        let compiled =
            patterns
                .entry(lang)
                .or_insert_with(|| match compile_pattern(lang, pattern_src) {
                    Ok(p) => Some(Arc::new(p)),
                    Err(e) => {
                        out.lang_compile_skips.push(format!("{lang:?}: {e}"));
                        None
                    }
                });
        let Some(pattern) = compiled.clone() else {
            continue;
        };
        out.files_scanned += 1;
        let src = String::from_utf8_lossy(&bytes).to_string();
        let grep = lang.ast_grep(&src);
        let root = grep.root();
        for m in root.find_all(pattern.as_ref()) {
            if out.hits.len() > limit {
                break;
            }
            // offset 是跨文件全局的：逐命中递减跳过（omp 同语义）。
            if skip > 0 {
                skip -= 1;
                continue;
            }
            collect_hit(&m, &path.to_string_lossy(), &mut out);
        }
    }
    if out.hits.len() > limit {
        out.hits_truncated = true;
        out.hits.truncate(limit);
    }
    out
}

#[async_trait]
impl Tool for AstFind {
    fn name(&self) -> &'static str {
        "ast_find"
    }

    fn description(&self) -> &'static str {
        "Find code by ast-grep pattern (snippet-like pattern with $META metavariables, $$$ for multi). \
Unlike ast_search (tree-sitter S-expression), you just write the shape of the code you want: e.g. `let $A = $B` (Rust), `print($A)` (Python), `$A.to_string()` (Rust calls), `func $NAME() { fmt.Println($A) }` (Go). \
Patterns must parse as a complete node: bare statements in Go/TS may need a valid wrapper (wrap in the enclosing fn). \
Scans .rs/.py/.js/.ts/.tsx/.go files under root, skips binary/build dirs, 5s budget with truncation flags. \
Returns path + 1-based line/column + byte offsets + captures; paginate with offset. Read-only."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "ast-grep pattern with metavariables, e.g. \"let $A = $B\"" },
                "root": { "type": "string", "description": "Directory to scan (default: current dir)" },
                "lang": { "type": "string", "enum": ["rust", "python", "javascript", "typescript", "tsx", "go"], "description": "Restrict to one language (default: by file extension)" },
                "limit": { "type": "integer", "description": "Max hits returned (default 50, max 200)" },
                "offset": { "type": "integer", "description": "Skip first N hits for pagination" }
            },
            "required": ["pattern"]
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
        let lang_filter = match &args.lang {
            Some(name) => Some(lang_from_name(name).ok_or_else(|| {
                CoreError::ToolError(format!(
                    "unsupported lang {name:?}: use rust|python|javascript|typescript|tsx|go"
                ))
            })?),
            None => None,
        };
        // lang 限定时先验证 pattern 能在该语言编译，错误立刻可读。
        if let Some(lang) = lang_filter {
            if let Err(e) = compile_pattern(lang, &args.pattern) {
                return Err(CoreError::ToolError(format!(
                    "invalid pattern for {name}: {e}",
                    name = args.lang.as_deref().unwrap_or_default()
                )));
            }
        }

        let limit = args.limit.clamp(1, MAX_LIMIT);
        let root = args.root.clone().unwrap_or_else(|| ".".to_string());

        // 全盘 AST 扫描比 grep 更贵（每文件都要 parse）：同样拒绝根范围。
        if let Some(reason) = dtcloud_code_core::util::filesystem_root_scope_rejection(&root) {
            return Err(CoreError::ToolError(reason));
        }
        // 相对 root 解析到本会话工作根；没有根时原样（行为与改动前一致）。
        let root = dtcloud_code_core::util::resolve_in_root(
            self.workspace_root.as_deref().map(|p| p.as_path()),
            &root,
        )
        .display()
        .to_string();
        let exts = ext_set(lang_filter);
        let mut files = Vec::new();
        let mut files_truncated = false;
        collect_files(Path::new(&root), &exts, &mut files, &mut files_truncated).await;

        let pattern_src = args.pattern.clone();
        let out = tokio::task::spawn_blocking(move || {
            scan(&pattern_src, lang_filter, &files, args.offset, limit)
        })
        .await
        .map_err(|e| CoreError::ToolError(format!("scan task failed: {e}")))?;

        let hits_json: Vec<serde_json::Value> = out
            .hits
            .iter()
            .map(|h| {
                serde_json::json!({
                    "path": h.path,
                    "kind": h.kind,
                    "text": h.text,
                    "start": { "line": h.start.0, "column": h.start.1, "byte_offset": h.start.2 },
                    "end": { "line": h.end.0, "column": h.end.1, "byte_offset": h.end.2 },
                    "captures": h.captures.iter()
                        .map(|(k, v)| serde_json::json!({ "name": k, "text": v }))
                        .collect::<Vec<_>>(),
                })
            })
            .collect();

        let mut body = serde_json::json!({
            "pattern": args.pattern,
            "files_scanned": out.files_scanned,
            "skipped_oversized": out.skipped_oversized,
            "scan_truncated": out.scan_truncated,
            "files_truncated": files_truncated,
            "hits": hits_json,
        });
        if !out.lang_compile_skips.is_empty() {
            body["pattern_skipped_languages"] = serde_json::json!(out.lang_compile_skips);
        }
        if out.hits_truncated {
            body["next_offset"] = serde_json::json!(args.offset + limit);
        }
        Ok(serde_json::to_string_pretty(&body).unwrap_or_else(|_| "{}".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp_dir(label: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-astfind-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    async fn run(extra: serde_json::Value) -> Result<String> {
        let mut args = json!({
            "pattern": "$A.unwrap()",
            "lang": "rust",
        });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().cloned().unwrap());
        AstFind::new().execute(args).await
    }

    /// 全盘 AST 扫描比 grep 更贵（每文件都要 parse）：根范围一律拒绝。
    #[tokio::test]
    async fn rejects_filesystem_root_scope() {
        let err = run(json!({ "root": "/" }))
            .await
            .expect_err("root scope must be rejected");
        assert!(err.to_string().contains("filesystem root"), "got: {err}");
    }

    #[tokio::test]
    async fn finds_hits_with_positions_and_captures() {
        let dir = tmp_dir("basic");
        std::fs::write(
            dir.join("a.rs"),
            "fn f(v: Option<i32>) -> i32 {\n    v.unwrap()\n}\n",
        )
        .unwrap();
        let out = run(json!({ "root": dir.to_str().unwrap() })).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let hits = v["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 1, "{out}");
        assert_eq!(hits[0]["start"]["line"].as_u64(), Some(2));
        assert!(hits[0]["start"]["byte_offset"].as_u64().is_some());
        let caps = hits[0]["captures"].as_array().unwrap();
        assert_eq!(caps[0]["name"].as_str(), Some("A"));
        assert_eq!(caps[0]["text"].as_str(), Some("v"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn offset_pagination_across_files() {
        let dir = tmp_dir("paging");
        for name in ["a.rs", "b.rs"] {
            std::fs::write(
                dir.join(name),
                "fn f(v: Option<i32>) -> i32 {\n    v.unwrap();\n    v.unwrap();\n}\n",
            )
            .unwrap();
        }
        let root = dir.to_str().unwrap().to_string();
        let out = run(json!({ "limit": 2, "root": root.clone() }))
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["hits"].as_array().unwrap().len(), 2);
        assert_eq!(v["next_offset"].as_u64(), Some(2));
        let out = run(json!({ "limit": 2, "offset": 2, "root": root }))
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["hits"].as_array().unwrap().len(), 2);
        assert!(
            v.get("next_offset").is_none(),
            "总数已达尽头不应给 next_offset"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn lang_filter_excludes_other_extensions() {
        let dir = tmp_dir("langfilter");
        std::fs::write(dir.join("only.py"), "print(v.unwrap())\n").unwrap();
        let out = run(json!({ "root": dir.to_str().unwrap() })).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["files_scanned"].as_u64(), Some(0));
        assert_eq!(v["hits"].as_array().unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn binary_file_skipped() {
        let dir = tmp_dir("binary");
        let mut blob = vec![0u8; 128];
        blob.extend_from_slice(b"v.unwrap()");
        std::fs::write(dir.join("blob.rs"), &blob).unwrap();
        let out = run(json!({ "root": dir.to_str().unwrap() })).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["files_scanned"].as_u64(), Some(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pattern_without_hits_reports_empty() {
        // ast-grep pattern 容错：几乎不会编译失败（ERROR 恢复），语义上
        // 找不到就返回空 hits，而不是报错。
        let dir = tmp_dir("nohit");
        std::fs::write(dir.join("a.rs"), "fn f() {}\n").unwrap();
        let out = run(json!({
            "root": dir.to_str().unwrap(),
            "pattern": "$A.unwrap()",
        }))
        .await
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["hits"].as_array().unwrap().len(), 0);
        assert_eq!(v["files_scanned"].as_u64(), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn unknown_lang_rejected() {
        let err = AstFind::new()
            .execute(json!({ "pattern": "$A.unwrap()", "lang": "ruby" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("unsupported lang"), "{err}");
    }
}
