//! ast_edit：ast-grep pattern 的结构化改写工具（batch10 S4）。
//!
//! RFC 硬性要求（omp structural.rs 语义）：源文件 pre-parse 无错 + 改写
//! 结果强制 re-parse，任一有语法错误**整体拒绝**，绝不输出损坏代码；
//! `MatchStrictness` 可调（默认 Smart）。纯 CRLF 文件保持 CRLF。
//!
//! 写入路径与 edit_file 同规：`expect_tag` 陈旧校验（batch9 content-tag
//! 体系）、tokio 异步写盘、`read_only=false` 走既有权限门禁。预览优先：
//! 默认只报命中数与替换预览，`apply=true` 才写盘。
//!
//! 改写是**单趟**语义（sed s///g）：所有匹配基于改写前的源码一次算出，
//! 逆序 splice 应用；替换文本再次命中 pattern 不会引发多趟替换。

use ast_grep_core::tree_sitter::LanguageExt;
use ast_grep_core::MatchStrictness;
use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::path::Path;

use crate::ast::{lang_for_path, Lang};
use crate::ast_grep_lang::{compile_pattern, parse_has_errors};

/// 单文件读入上限（与 grep_tool / ast_find 对齐）。
const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// 预览里每条编辑展示的文本宽度。
const PREVIEW_COLUMNS: usize = 160;
/// 预览里最多列出的编辑条数。
const PREVIEW_MAX_ITEMS: usize = 5;

/// 单文件最大编辑数默认值：超过即整体拒绝（防替换自我放大；不给部分应用）。
const MAX_EDITS_DEFAULT: usize = 500;
const MAX_EDITS_CAP: usize = 2000;

pub struct AstEdit {
    /// 本会话工作根：相对 `path` 参数解析到它下面（并行 + worktree 隔离需要）。
    workspace_root: Option<std::sync::Arc<std::path::PathBuf>>,
}

impl AstEdit {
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

impl Default for AstEdit {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    /// 目标文件（单文件；跨文件用 ast_find 定位后逐个调用）。
    path: String,
    /// ast-grep pattern，`$A`/`$B` 为元变量，`$$$` 为多变量。
    pattern: String,
    /// 替换模板，元变量按命中替换（`$A` 引用捕获，`$$` 转义字面 `$`）。
    replacement: String,
    /// 匹配严格度 smart|cst|ast|relaxed|signature|template（默认 smart）。
    #[serde(default)]
    strictness: Option<String>,
    /// read_file 尾部的 [content-tag:XXXX]；文件自读取后变更则拒绝。
    #[serde(default)]
    expect_tag: Option<String>,
    /// false（默认）只预览；true 才写盘。
    #[serde(default)]
    apply: bool,
    /// 单文件最大编辑数（默认 500，上限 2000；超出整体拒绝）。
    #[serde(default = "default_max_edits")]
    max_edits: usize,
}

fn default_max_edits() -> usize {
    MAX_EDITS_DEFAULT
}

fn strictness_from_name(name: &str) -> Option<MatchStrictness> {
    Some(match name.to_lowercase().as_str() {
        "smart" => MatchStrictness::Smart,
        "cst" => MatchStrictness::Cst,
        "ast" => MatchStrictness::Ast,
        "relaxed" => MatchStrictness::Relaxed,
        "signature" => MatchStrictness::Signature,
        "template" => MatchStrictness::Template,
        _ => return None,
    })
}

/// 纯 CRLF 文件判定：每个 \n 前面都是 \r。
fn is_pure_crlf(src: &str) -> bool {
    src.contains("\r\n") && src.matches('\n').count() == src.matches("\r\n").count()
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        text.chars().take(max).collect::<String>() + "…"
    }
}

/// 编辑摘要（预览用；字节区间均基于改写前源码）。
struct EditSummary {
    position: usize,
    inserted: String,
    old_text: String,
}

struct RewriteOut {
    match_count: usize,
    /// 写盘用的最终文本（已恢复行尾风格）。
    new_src: String,
    previews: Vec<EditSummary>,
}

/// 同步改写主流程：normalize → pre-parse 校验 → 单趟 replace_all →
/// splice → post-parse 校验 → 行尾还原。任何一步失败即整体拒绝。
fn rewrite(lang: Lang, src: &str, args: &Args) -> Result<RewriteOut> {
    let crlf = is_pure_crlf(src);
    let normalized = if crlf {
        src.replace("\r\n", "\n")
    } else {
        src.to_string()
    };

    // 改写前校验：源文件必须先无语法错误（omp fail_on_parse_error 语义）。
    if parse_has_errors(lang, &normalized) {
        return Err(CoreError::ToolError(
            "source file has syntax errors — refusing to rewrite. Fix the file first (it may have been hand-edited or is in a broken state); ast_edit never edits files it cannot parse cleanly.".to_string(),
        ));
    }
    let pattern = compile_pattern(lang, &args.pattern)
        .map_err(|e| CoreError::ToolError(format!("invalid pattern: {e}")))?;
    let strictness = match &args.strictness {
        Some(name) => strictness_from_name(name).ok_or_else(|| {
            CoreError::ToolError(format!(
                "unsupported strictness {name:?}: use smart|cst|ast|relaxed|signature|template"
            ))
        })?,
        None => MatchStrictness::Smart,
    };
    let pattern = pattern.with_strictness(strictness);

    let grep = lang.ast_grep(&normalized);
    let edits = grep.root().replace_all(&pattern, args.replacement.as_str());
    let match_count = edits.len();
    if match_count == 0 {
        return Ok(RewriteOut {
            match_count: 0,
            new_src: src.to_string(),
            previews: Vec::new(),
        });
    }
    if match_count > args.max_edits {
        return Err(CoreError::ToolError(format!(
            "pattern matches {match_count} sites, exceeding max_edits={} — narrow the pattern (more context, fewer metavariables), edit per-site with a unique pattern, or raise max_edits deliberately. Partial application is never attempted.",
            args.max_edits
        )));
    }

    // 逆序 splice：所有编辑区间来自同一棵树，互不重叠。
    let mut sorted: Vec<&ast_grep_core::source::Edit<String>> = edits.iter().collect();
    sorted.sort_by_key(|e| std::cmp::Reverse(e.position));
    let mut new_bytes = normalized.clone().into_bytes();
    let src_bytes = normalized.as_bytes();
    for e in &sorted {
        let start = e.position;
        let end = start + e.deleted_length;
        if end > new_bytes.len() {
            return Err(CoreError::ToolError(
                "internal: edit range out of bounds after splicing".to_string(),
            ));
        }
        new_bytes.splice(start..end, e.inserted_text.iter().copied());
    }
    let new_normalized = String::from_utf8(new_bytes).map_err(|_| {
        CoreError::ToolError("internal: rewrite produced non-UTF-8 output".to_string())
    })?;

    // 改写后强制 re-parse：有语法错误整体拒绝（RFC S4）。
    if parse_has_errors(lang, &new_normalized) {
        return Err(CoreError::ToolError(format!(
            "rewrite rejected: the replacement produced syntax errors (re-parse failed). \
Pattern: {pat:?} → replacement {rep:?}. Fix the replacement template and retry; the file on disk is untouched.",
            pat = args.pattern,
            rep = args.replacement
        )));
    }

    let previews: Vec<EditSummary> = sorted
        .iter()
        .take(PREVIEW_MAX_ITEMS)
        .map(|e| {
            let start = e.position;
            let end = start + e.deleted_length;
            let old =
                String::from_utf8_lossy(&src_bytes[start..end.min(src_bytes.len())]).to_string();
            let inserted = String::from_utf8_lossy(&e.inserted_text).to_string();
            EditSummary {
                position: start,
                inserted: truncate_chars(&inserted, PREVIEW_COLUMNS),
                old_text: truncate_chars(&old, PREVIEW_COLUMNS),
            }
        })
        .collect();

    let final_src = if crlf {
        new_normalized.replace('\n', "\r\n")
    } else {
        new_normalized
    };
    Ok(RewriteOut {
        match_count,
        new_src: final_src,
        previews,
    })
}

#[async_trait]
impl Tool for AstEdit {
    fn name(&self) -> &'static str {
        "ast_edit"
    }

    fn description(&self) -> &'static str {
        "Rewrite code by ast-grep pattern in one file: pattern matches are replaced with a template referencing the same metavariables (e.g. pattern `let $A = $B` → replacement `let $A = $B;`). \
Safety rails: source must parse cleanly BEFORE the rewrite; the result is re-parsed AFTER and the whole edit is rejected on any syntax error (file never corrupted); single-pass semantics; hard cap on edit count (no partial application); pure-CRLF files keep CRLF. \
Default is preview-only — pass apply=true to write. Pass expect_tag from your latest read_file to reject stale edits. Read-only until apply."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Target file (single file)" },
                "pattern": { "type": "string", "description": "ast-grep pattern with metavariables, e.g. \"let $A = $B\"" },
                "replacement": { "type": "string", "description": "Replacement template referencing the same metavariables, e.g. \"let $A = $B;\"" },
                "strictness": { "type": "string", "enum": ["smart", "cst", "ast", "relaxed", "signature", "template"], "description": "Match strictness (default smart)" },
                "expect_tag": { "type": "string", "description": "The [content-tag:XXXX] from your latest read_file of this path; rejects stale edits" },
                "apply": { "type": "boolean", "description": "false (default) = preview only; true = write to disk" },
                "max_edits": { "type": "integer", "description": "Max sites rewritten (default 500, max 2000); exceeding it rejects the whole edit" }
            },
            "required": ["path", "pattern", "replacement"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    fn parallel_safe(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;
        if args.pattern.trim().is_empty() {
            return Err(CoreError::ToolError(
                "pattern must not be empty".to_string(),
            ));
        }
        let args = Args {
            max_edits: args.max_edits.clamp(1, MAX_EDITS_CAP),
            ..args
        };
        let path_str = args.path.clone();

        // 与检索类工具同策略：拒绝把改写目标指到文件系统根。
        if let Some(reason) = dtcloud_code_core::util::filesystem_root_scope_rejection(&path_str) {
            return Err(CoreError::ToolError(reason));
        }
        // 相对 path 解析到本会话工作根；没有根时原样（行为与改动前一致）。
        let path_str = dtcloud_code_core::util::resolve_in_root(
            self.workspace_root.as_deref().map(|p| p.as_path()),
            &path_str,
        )
        .display()
        .to_string();
        let pattern_str = args.pattern.clone();
        let apply = args.apply;
        let meta = tokio::fs::metadata(&path_str)
            .await
            .map_err(|e| CoreError::ToolError(format!("cannot access {path_str}: {e}")))?;
        if meta.len() > MAX_FILE_BYTES {
            return Err(CoreError::ToolError(format!(
                "{path_str} is {} bytes, over the {} limit — edit it with edit_file on smaller sections",
                meta.len(),
                MAX_FILE_BYTES
            )));
        }
        let content = tokio::fs::read_to_string(&path_str).await.map_err(|e| {
            CoreError::ToolError(format!(
                "cannot read {path_str} as UTF-8 text: {e} (binary files are not supported)"
            ))
        })?;

        // batch9 content-tag 陈旧校验：与 edit_file 同语义同文案骨架。
        if let Some(expect) = &args.expect_tag {
            let current = dtcloud_code_core::content_tag::file_tag(&path_str, &content);
            let expected =
                u32::from_str_radix(expect.trim_start_matches("0x").trim(), 16).unwrap_or(u32::MAX);
            if current != expected {
                return Err(CoreError::ToolError(format!(
                    "stale read detected: content-tag mismatch for {path_str} (expected {expect}, file now {current}). Recovery: re-read the file (read_file path={path_str}) and retry the edit with the new [content-tag:...] from its tail."
                )));
            }
        }
        let lang = lang_for_path(Path::new(&path_str)).ok_or_else(|| {
            CoreError::ToolError(format!(
                "{path_str}: unsupported language for ast_edit (supported: .rs .py .js .ts .tsx .go)"
            ))
        })?;

        let out = tokio::task::spawn_blocking(move || rewrite(lang, &content, &args))
            .await
            .map_err(|e| CoreError::ToolError(format!("rewrite task failed: {e}")))??;

        if out.match_count == 0 {
            return Ok(format!(
                "No matches for pattern {pattern_str:?} in {path_str} (file unchanged)"
            ));
        }

        if apply {
            tokio::fs::write(&path_str, &out.new_src)
                .await
                .map_err(|e| CoreError::ToolError(format!("failed to write {path_str}: {e}")))?;
        }

        let preview_items: Vec<serde_json::Value> = out
            .previews
            .iter()
            .map(|p| {
                serde_json::json!({
                    "byte_offset": p.position,
                    "old": p.old_text,
                    "new": p.inserted,
                })
            })
            .collect();
        let body = serde_json::json!({
            "path": path_str,
            "match_count": out.match_count,
            "applied": apply,
            "previews": preview_items,
            "note": if apply {
                format!("{} edit(s) written to {path_str}", out.match_count)
            } else {
                format!("preview only — {}/{} sites listed; re-run with apply=true to write", out.previews.len(), out.match_count)
            },
        });
        Ok(serde_json::to_string_pretty(&body).unwrap_or_else(|_| "{}".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp_file(label: &str, content: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-astedit-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        p.set_extension("rs");
        std::fs::write(&p, content).unwrap();
        p
    }

    const PATTERN: &str = "$A.unwrap()";
    const REPLACEMENT: &str = "$A.expect(\"msg\")";

    async fn run(path: &Path, extra: serde_json::Value) -> std::result::Result<String, String> {
        let mut args = json!({
            "path": path.to_string_lossy(),
            "pattern": PATTERN,
            "replacement": REPLACEMENT,
        });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().cloned().unwrap());
        AstEdit::new()
            .execute(args)
            .await
            .map_err(|e| e.to_string())
    }

    /// 改写目标指到文件系统根：在读文件之前就拒绝。
    #[tokio::test]
    async fn rejects_filesystem_root_target() {
        let err = AstEdit::new()
            .execute(json!({ "path": "/", "pattern": PATTERN, "replacement": REPLACEMENT }))
            .await
            .expect_err("root target must be rejected");
        assert!(err.to_string().contains("filesystem root"), "got: {err}");
    }

    #[tokio::test]
    async fn preview_leaves_file_untouched_and_reports_matches() {
        let path = tmp_file("preview", "fn f() { v.unwrap(); w.unwrap(); }\n");
        let out = run(&path, json!({})).await.unwrap();
        assert!(out.contains("\"match_count\": 2"), "{out}");
        assert!(out.contains("\"applied\": false"), "{out}");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap().trim(),
            "fn f() { v.unwrap(); w.unwrap(); }"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn apply_writes_metavar_substitution() {
        let path = tmp_file(
            "apply",
            "fn f(v: Option<i32>) -> i32 {\n    v.unwrap()\n}\n",
        );
        let out = run(&path, json!({ "apply": true })).await.unwrap();
        assert!(out.contains("\"applied\": true"), "{out}");
        assert!(out.contains("\"match_count\": 1"), "{out}");
        let new = std::fs::read_to_string(&path).unwrap();
        assert!(new.contains("v.expect(\"msg\")"), "{new}");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn broken_replacement_is_rejected_and_file_untouched() {
        // RFC 硬性要求：改写产物 re-parse 有语法错误 → 整体拒绝。
        let path = tmp_file("reject", "fn f() { v.unwrap(); }\n");
        let before = std::fs::read_to_string(&path).unwrap();
        let out = run(
            &path,
            json!({
                "pattern": "$A.unwrap()",
                "replacement": "$A.expect(\"msg\"",
                "apply": true,
            }),
        )
        .await;
        let err = out.unwrap_err();
        assert!(err.contains("rewrite rejected"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn unparseable_source_is_rejected_upfront() {
        let path = tmp_file("broken-src", "fn broken( {\n");
        let err = run(&path, json!({})).await.unwrap_err();
        assert!(err.contains("syntax errors"), "{err}");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn expect_tag_mismatch_rejects() {
        let path = tmp_file("tag", "fn f() { v.unwrap(); }\n");
        let err = run(&path, json!({ "expect_tag": "0BAD" }))
            .await
            .unwrap_err();
        assert!(err.contains("stale read detected"), "{err}");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn pure_crlf_file_keeps_crlf() {
        let path = tmp_file(
            "crlf",
            "fn f(v: Option<i32>) -> i32 {\r\n    v.unwrap()\r\n}\r\n",
        );
        let out = run(&path, json!({ "apply": true })).await.unwrap();
        assert!(out.contains("\"match_count\": 1"), "{out}");
        let new = std::fs::read_to_string(&path).unwrap();
        assert!(
            new.contains("v.expect(\"msg\")\r\n"),
            "CRLF 应保持: {new:?}"
        );
        assert!(!new.contains("\n\r"), "不应出现混合行尾: {new:?}");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn exceeding_max_edits_rejects_whole_edit() {
        let body = "fn a() { a.unwrap(); }\nfn b() { b.unwrap(); }\nfn c() { c.unwrap(); }\n";
        let path = tmp_file("cap", body);
        let err = run(&path, json!({ "max_edits": 2, "apply": true }))
            .await
            .unwrap_err();
        assert!(err.contains("exceeding max_edits=2"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn no_matches_reports_cleanly() {
        let path = tmp_file("nomatch", "fn f() {}\n");
        let out = run(&path, json!({})).await.unwrap();
        assert!(out.contains("No matches"), "{out}");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn unsupported_language_rejected() {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-astedit-lang-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&p, "hello\n").unwrap();
        let out = run(&p, json!({})).await;
        let err = out.unwrap_err();
        assert!(err.contains("unsupported language"), "{err}");
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn invalid_strictness_rejected() {
        let path = tmp_file("strict", "fn f() { v.unwrap(); }\n");
        let err = run(&path, json!({ "strictness": "fuzzy" }))
            .await
            .unwrap_err();
        assert!(err.contains("unsupported strictness"), "{err}");
        let _ = std::fs::remove_file(&path);
    }
}
