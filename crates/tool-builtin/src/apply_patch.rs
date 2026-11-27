//! `apply_patch`: apply a unified diff patch to a file.
//!
//! Supports standard unified diff format with hunk headers like:
//! ```diff
//! --- a/file.rs
//! +++ b/file.rs
//! @@ -1,5 +1,7 @@
//! ```
//! Falls back to fuzzy matching when exact context lines don't match.

use async_trait::async_trait;
use dtcloud_code_core::agent_utils::extract_apply_patch_body_paths;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use dtcloud_code_core::tool_errors;
use serde::Deserialize;
use std::path::{Component, Path};

/// Internal helper result type (plain String errors, not `CoreError`).
type IResult<T> = std::result::Result<T, String>;

pub struct ApplyPatch;

#[derive(Deserialize)]
struct Args {
    /// Path to the file to patch.
    path: String,
    /// The unified diff patch text (including ---/+++ headers and @@ hunks).
    patch: String,
    /// If true, strip leading "a/" and "b/" prefixes from paths in hunk headers (default: true).
    #[serde(default = "default_strip")]
    strip: bool,
    /// Allow fuzzy matching when exact context lines don't match (default: true).
    /// fuzzy=true tolerates leading/trailing whitespace drift only (exact → trim
    /// ladder); hunks whose context genuinely diverges are REJECTED, never guessed.
    #[serde(default = "default_fuzzy")]
    fuzzy: bool,
    /// The [content-tag:XXXX] value from the tail of your most recent read_file
    /// of this path. Optional but recommended: the edit is rejected as stale if
    /// the file changed on disk since (same semantics as edit_file).
    #[serde(default)]
    expect_tag: Option<String>,
    /// true = preview only: return the resulting unified diff (paths normalized,
    /// no-newline-at-eof preserved) plus a `git apply --check` self-verification,
    /// without writing anything (default false).
    #[serde(default)]
    dry_run: bool,
}

fn default_strip() -> bool {
    true
}
fn default_fuzzy() -> bool {
    true
}

/// Reject any `+++ b/<path>` line in the patch that points at an absolute
/// path or escapes the working tree via `..`. The Agent's primary sandbox
/// check only inspects `args.path`, so a malicious patch body could otherwise
/// smuggle a write to `/etc/passwd` (or anywhere outside the workspace) past
/// the gate while still appearing to touch an innocent file via the
/// top-level `path` arg.
///
/// This is an in-tool static policy — it doesn't need the live `FileSandbox`
/// instance, so direct test invocations of `apply_patch::execute` exercise
/// it identically to the dispatch path. Mirrors the sandbox intent ("writes
/// must stay inside the working tree") without depending on the concrete
/// sandbox type.
fn check_patch_body_paths(patch: &str, primary_path: &str) -> IResult<()> {
    for p in extract_apply_patch_body_paths(patch) {
        // has_root() 而非 is_absolute()：Windows 上 '/etc/passwd' 因无盘符
        // 不算 is_absolute，会逃过检查（补丁走私的真实漏洞，非测试问题）。
        // has_root() 对盘符绝对路径和 '/' 开头的 rooted 路径都为 true。
        if p.has_root() {
            return Err(format!(
                "sandbox violation: apply_patch body path '{}' is absolute; only paths inside the working tree are allowed (primary path: '{}')",
                p.display(),
                primary_path
            ));
        }
        if p.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(format!(
                "sandbox violation: apply_patch body path '{}' contains a '..' escape; only paths inside the working tree are allowed (primary path: '{}')",
                p.display(),
                primary_path
            ));
        }
    }
    Ok(())
}

#[async_trait]
impl Tool for ApplyPatch {
    fn name(&self) -> &'static str {
        "apply_patch"
    }

    fn description(&self) -> &'static str {
        "Apply a unified diff patch to a file. Parses standard diff format (---/+++ headers, @@ hunks). Matching ladder: exact byte-equal context first, then (fuzzy=true) leading/trailing-whitespace tolerance; a hunk whose context genuinely diverges is REJECTED — re-read the file and copy context lines byte-exact. Pass expect_tag from the [content-tag:XXXX] trailer of your most recent read_file of this path to guard against stale reads. dry_run=true previews the resulting unified diff (self-verified with git apply --check) without writing."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the file to patch" },
                "patch": { "type": "string", "description": "Unified diff patch content" },
                "strip": { "type": "boolean", "description": "Strip leading a/b prefixes from hunk header paths (default true)" },
                "fuzzy": { "type": "boolean", "description": "Tolerate leading/trailing whitespace drift in context lines after exact match fails; partial matches are always rejected (default true)" },
                "expect_tag": { "type": "string", "description": "The [content-tag:XXXX] value from the tail of your most recent read_file of this path. Optional but recommended: rejects the patch as stale if the file changed on disk since you read it." },
                "dry_run": { "type": "boolean", "description": "Preview only: return the unified diff the patch would produce plus a git apply --check self-verification, without modifying the file (default false)" }
            },
            "required": ["path", "patch"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // Refuse any `+++ b/<path>` in the patch body that points outside the
        // working tree before we touch the filesystem. The Agent's sandbox
        // check only sees `args.path`; the patch body would otherwise be a
        // free write to anything the model pleases to smuggle in. See
        // `check_patch_body_paths` for the policy.
        if let Err(e) = check_patch_body_paths(&args.patch, &args.path) {
            return Err(dtcloud_code_core::error::CoreError::ToolError(e));
        }

        let file_path = Path::new(&args.path);
        if !tokio::fs::try_exists(file_path).await.unwrap_or(false) {
            return Err(tool_errors::file_not_found(&args.path));
        }

        let content = tokio::fs::read_to_string(file_path)
            .await
            .map_err(|e| tool_errors::read_failure(&args.path, &e))?;

        // hashline-lite 陈旧校验：与 edit_file 同语义——expect_tag 来自模型
        // 最近一次 read_file 的输出尾部，与磁盘现状不符即拒绝落地，堵住
        // 「edit_file 有 tag 保护、apply_patch 没有」的通道不对等。
        if let Some(expect) = &args.expect_tag {
            let current = dtcloud_code_core::content_tag::file_tag(&args.path, &content);
            let expected =
                u32::from_str_radix(expect.trim_start_matches("0x").trim(), 16).unwrap_or(u32::MAX);
            if current != expected {
                return Err(tool_errors::stale_tag_recovery(
                    &args.path, expect, current, None, None,
                ));
            }
        }

        let had_trailing_nl = content.ends_with('\n');
        let lines: Vec<&str> = content.lines().collect();
        let patch_lines: Vec<&str> = args.patch.lines().collect();

        // Strip "a/" and "b/" prefixes from diff header lines when requested.
        let patch_lines: Vec<&str> = if args.strip {
            patch_lines
                .iter()
                .map(|&line| {
                    if (line.starts_with("--- a/") || line.starts_with("+++ b/")) && line.len() > 6
                    {
                        &line[..4] // keep "--- " or "+++ "
                    } else {
                        line
                    }
                })
                .collect()
        } else {
            patch_lines
        };

        let (new_lines, strategy) =
            apply_patch_internal(&lines, &patch_lines, args.fuzzy).map_err(|e| {
                tool_errors::invalid_patch(format!(
                    "Patch failed: {e} No files were modified. Recovery: fix the issue above and re-apply the full patch (patches are atomic, never partially applied)."
                ))
            })?;

        let mut modified = new_lines.join("\n");
        if had_trailing_nl {
            modified.push('\n');
        }

        // dry_run：只预览不落盘（RFC batch8 S2「预览即补丁」契约）。预览是
        // 尽力而为：git 不可用时静默降级为行数摘要，不阻塞主流程。
        if args.dry_run {
            return Ok(dry_run_report(&args.path, &content, &modified).await);
        }

        if modified != content {
            // T4 决策（RFC batch9，已拍板）：落盘前不强制前置 `git apply
            // --check`。理由：(1) 引擎含 trim 匹配档（fuzzy=true 容忍首尾
            // 空白漂移），git 在部分形态（如 hunk 以 + 行结尾且不在文件
            // EOF，见 tests/git_apply_parity.rs）会拒绝可正确应用的
            // patch——git 拒 ≠ 引擎错，前置校验会把合法编辑误杀；
            // (2) 预览/自检出口已由 dry_run=true 提供（内部 git diff
            // --no-index + git apply --check），模型需要确认时可主动
            // 预检；(3) 真实保护来自 expect_tag 陈旧校验与原子写，
            // 双保险不依赖 git。对拍矩阵（T1）持续锁定引擎↔git 一致域。
            crate::fs_atomic::atomic_write(file_path, modified.as_bytes())
                .await
                .map_err(|e| {
                    crate::fs_atomic::symlink_refusal(&args.path, &e)
                        .unwrap_or_else(|| tool_errors::write_failure(&args.path, &e))
                })?;
        }
        let mut out = format!(
            "✅ Patch applied to {}. {} lines → {} lines.",
            args.path,
            lines.len(),
            new_lines.len(),
        );
        out.push_str(strategy_warning(strategy));
        // LSP-in-write：patch 成功后拉诊断。
        Ok(crate::diag_feedback::attach_diagnostics(&args.path, out).await)
    }
}

/// Internal patch application logic, operating on Vec<&str> slices.
/// 返回（新内容，本次应用用到的最宽匹配策略）。
fn apply_patch_internal(
    content: &[&str],
    patch: &[&str],
    fuzzy: bool,
) -> IResult<(Vec<String>, MatchStrategy)> {
    // Find all hunk headers (lines starting with @@).
    let mut hunks: Vec<(usize, &[&str])> = Vec::new();
    let mut i = 0;
    while i < patch.len() {
        if patch[i].starts_with("@@") {
            let start = i;
            i += 1;
            while i < patch.len() && !patch[i].starts_with("@@") && !patch[i].starts_with("---") {
                i += 1;
            }
            hunks.push((start, &patch[start..i]));
        } else {
            i += 1;
        }
    }

    if hunks.is_empty() {
        return Err("No valid hunk headers (@@) found in patch".to_string());
    }

    let mut current_lines: Vec<String> = content.iter().map(|&s| s.to_string()).collect();
    let mut total_applied = 0usize;
    let mut strategy = MatchStrategy::Exact;

    for (idx, (_hunk_start, hunk_lines)) in hunks.iter().enumerate() {
        match apply_hunk(&current_lines, hunk_lines, fuzzy) {
            Ok((new_lines, used)) => {
                current_lines = new_lines;
                if used == MatchStrategy::Trim {
                    strategy = MatchStrategy::Trim;
                }
                total_applied += 1;
            }
            Err(e) => {
                return Err(format!("Hunk #{} failed: {}", idx + 1, e));
            }
        }
    }

    if total_applied == 0 {
        return Err("No hunks were applied".to_string());
    }

    Ok((current_lines, strategy))
}

/// Apply a single hunk (the @@ header + context/lines) to the buffer.
/// Returns (new buffer, match strategy used for this hunk).
fn apply_hunk(
    lines: &[String],
    hunk_lines: &[&str],
    fuzzy: bool,
) -> IResult<(Vec<String>, MatchStrategy)> {
    // Parse hunk header: @@ -line[,count] +line[,count] @@
    let header = hunk_lines[0];
    let (old_line, _old_count, _new_line, _new_count) = parse_hunk_header(header)?;

    // Parse hunk body into tagged entries, preserving order.
    struct Entry {
        kind: char,
        text: String,
    }
    let mut entries: Vec<Entry> = Vec::new();
    for line in &hunk_lines[1..] {
        if line.is_empty() {
            continue;
        }
        // `line` is non-empty here, so this never yields None; handle it
        // gracefully anyway instead of panicking.
        let Some(c) = line.chars().next() else {
            continue;
        };
        if c == ' ' || c == '-' || c == '+' {
            let rest = line
                .char_indices()
                .nth(1)
                .map(|(i, _)| &line[i..])
                .unwrap_or("");
            entries.push(Entry {
                kind: c,
                text: rest.to_string(),
            });
        }
    }

    // orig lines (context + removed) for position matching — same order as patch.
    let orig_lines: Vec<String> = entries
        .iter()
        .filter(|e| e.kind != '+')
        .map(|e| e.text.clone())
        .collect();

    // Find position where orig_lines match the file.
    let (pos, strategy) = find_hunk_position(
        lines,
        &orig_lines
            .iter()
            .map(std::string::String::as_str)
            .collect::<Vec<&str>>(),
        old_line,
        fuzzy,
    )?;

    // Build the new lines: keep context (' '), add added ('+'), skip removed ('-').
    // trim 命中时上下文行保留文件原字节（不做空白归一化）——patch 文本里
    // 的空白差异不代表模型想改未触碰的行。
    let mut orig_index = 0usize;
    let mut result: Vec<String> =
        Vec::with_capacity(lines.len() + entries.len() - orig_lines.len());
    result.extend_from_slice(&lines[..pos]);
    for e in &entries {
        match e.kind {
            '-' => {
                orig_index += 1;
            }
            ' ' if strategy == MatchStrategy::Trim => {
                result.push(lines[pos + orig_index].clone());
                orig_index += 1;
            }
            _ => {
                result.push(e.text.clone());
                if e.kind == ' ' {
                    orig_index += 1;
                }
            }
        }
    }
    result.extend_from_slice(&lines[pos + orig_lines.len()..]);

    Ok((result, strategy))
}

/// 上下文匹配严格度（RFC batch8 S2：渐进梯 exact→trim，宁拒勿改）。
///
/// 对标 omp `modes/patch.rs` 的分级思想但只取前两级：更深的模糊档
/// （子串/相似度猜测）会静默改写未匹配区域，明确不做——宁可拒绝。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchStrategy {
    /// 上下文整行字节相等。
    Exact,
    /// 首尾空白容忍（trim 后相等；仅 fuzzy=true 启用）。
    Trim,
}

/// trim 档命中时附加的策略警告（omp：策略进警告，模型可自查）。
fn strategy_warning(strategy: MatchStrategy) -> &'static str {
    match strategy {
        MatchStrategy::Exact => "",
        MatchStrategy::Trim => "\n⚠️ matched via trim strategy (some context lines differed by leading/trailing whitespace). Re-read the file if the result is not what you intended.",
    }
}

/// Find the position in `lines` where the original hunk lines match.
///
/// 渐进梯：exact（hint 首选 → 向后 → 向前）→ trim（仅 fuzzy=true）。
/// 找不到就拒绝——不再按「打分最高的窗口」猜测。旧实现在模糊档按
/// 行相等计数选最佳窗口后盲目替换，上下文只匹配一部分也会静默改写
/// 未匹配行；现在上下文对不上的 hunk 一律打回，由模型重读后重出补丁。
fn find_hunk_position(
    lines: &[String],
    orig: &[&str],
    hint_line: usize,
    fuzzy: bool,
) -> IResult<(usize, MatchStrategy)> {
    let hint = hint_line.saturating_sub(1);
    if orig.is_empty() {
        // 纯插入 hunk（无上下文锚点）：按 hint 位置插入。
        return Ok((hint.min(lines.len()), MatchStrategy::Exact));
    }
    if orig.len() > lines.len() {
        return Err(no_context_match_error(hint_line, orig.len()));
    }
    if let Some(pos) = scan_match(lines, orig, hint, |a: &str, b: &str| a == b) {
        return Ok((pos, MatchStrategy::Exact));
    }
    if fuzzy {
        if let Some(pos) = scan_match(lines, orig, hint, |a: &str, b: &str| a.trim() == b.trim()) {
            return Ok((pos, MatchStrategy::Trim));
        }
    }
    Err(no_context_match_error(hint_line, orig.len()))
}

fn no_context_match_error(hint_line: usize, orig_len: usize) -> String {
    format!(
        "Cannot find matching context near line {hint_line}. Hunk context: {orig_len} lines. Recovery: the file's current content diverges from your patch's context lines — re-read the file (read_file), regenerate the hunk with an @@ header matching current line numbers, and copy context lines byte-exact. fuzzy=true tolerates leading/trailing whitespace drift only; partial matches are rejected."
    )
}

/// 以 hint 为中心扫描匹配窗口：hint 首选 → 向后 → 向前。
fn scan_match(
    lines: &[String],
    orig: &[&str],
    hint: usize,
    eq: impl Fn(&str, &str) -> bool,
) -> Option<usize> {
    if orig.len() > lines.len() {
        return None;
    }
    let max_start = lines.len() - orig.len();
    let window_eq = |start: usize| -> bool {
        lines[start..start + orig.len()]
            .iter()
            .zip(orig.iter())
            .all(|(line, orig_line)| eq(line, orig_line))
    };
    if hint <= max_start && window_eq(hint) {
        return Some(hint);
    }
    for start in (hint + 1)..=max_start {
        if window_eq(start) {
            return Some(start);
        }
    }
    (0..hint.min(max_start + 1))
        .rev()
        .find(|&start| window_eq(start))
}

/// Parse "@@ -line,count +line,count @@" → (`old_line`, `old_count`, `new_line`, `new_count`).
fn parse_hunk_header(header: &str) -> IResult<(usize, usize, usize, usize)> {
    // Strip @@ markers.
    let inner = header
        .trim()
        .trim_start_matches("@@ ")
        .trim_end_matches(" @@");
    let parts: Vec<&str> = inner.split(' ').collect();
    if parts.len() < 2 {
        return Err(format!(
            "Invalid hunk header: {header:?}. Expected format: @@ -oldStart,oldCount +newStart,newCount @@. Recovery: fix the header line and re-apply."
        ));
    }

    let parse_chunk = |s: &str| -> IResult<(usize, usize)> {
        let s = s.trim_start_matches('-').trim_start_matches('+');
        if let Some((line_str, count_str)) = s.split_once(',') {
            let line = line_str
                .parse::<usize>()
                .map_err(|e| format!("Invalid line number '{line_str}': {e}"))?;
            let count = count_str
                .parse::<usize>()
                .map_err(|e| format!("Invalid count '{count_str}': {e}"))?;
            Ok((line, count))
        } else {
            let line = s
                .parse::<usize>()
                .map_err(|e| format!("Invalid line number '{s}': {e}"))?;
            Ok((line, 1))
        }
    };

    let (old_line, old_count) = parse_chunk(parts[0])?;
    let (new_line, new_count) = parse_chunk(parts[1])?;

    Ok((old_line, old_count, new_line, new_count))
}

/// dry_run 预览报告（RFC batch8 S2「预览即补丁」契约）。
///
/// 用 `git diff --no-index` 生成 unified diff（no-newline-at-eof 标记由
/// git 原生保证），并在临时副本上跑 `git apply --check` 自检——把「这个
/// diff 是否合法可应用」从模型判断变成机器验证。git 不可用时静默降级
/// 为行数摘要，不阻塞主流程（对标 diag_feedback 的降级纪律）。
async fn dry_run_report(path: &str, before: &str, after: &str) -> String {
    let mut report = format!(
        "🔍 Dry run — no files were modified. {} → {} lines.",
        before.lines().count(),
        after.lines().count()
    );
    if before == after {
        report.push_str("\nPatch is a no-op for the current content.");
        return report;
    }
    let (diff, check) = git_diff_and_check(path, before, after).await;
    match diff {
        Some(diff) => {
            report.push_str(&format!(
                "\n--- unified diff (paths normalized to the file name; hunk line numbers are relative to the file) ---\n{diff}--- end of diff ---\ngit apply --check: {check}"
            ));
        }
        None => {
            report.push_str("\ngit unavailable — unified diff preview and apply-check omitted.");
        }
    }
    report
}

/// 生成 before→after 的 unified diff 并自检。返回（diff，自检结果）。
async fn git_diff_and_check(path: &str, before: &str, after: &str) -> (Option<String>, String) {
    use std::process::Stdio;

    let dir = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(_) => return (None, "skipped (no temp dir)".to_string()),
    };
    let name = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());

    // tmp/a/<name> 与 tmp/b/<name>：同名文件才能产出干净的头。
    let old = dir.path().join("a").join(&name);
    let new = dir.path().join("b").join(&name);
    for parent in [old.parent(), new.parent()].into_iter().flatten() {
        if std::fs::create_dir_all(parent).is_err() {
            return (None, "skipped (temp setup failed)".to_string());
        }
    }
    if std::fs::write(&old, before).is_err() || std::fs::write(&new, after).is_err() {
        return (None, "skipped (temp write failed)".to_string());
    }

    // git diff --no-index：有差异时退出码为 1（属正常，不是错误）。
    // 用正斜杠相对路径（cwd=dir）让头部保持 a/<name> 形态且不带引号。
    let raw = match tokio::process::Command::new("git")
        .args(["diff", "--no-index", "--"])
        .arg(format!("a/{name}"))
        .arg(format!("b/{name}"))
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .output()
        .await
    {
        Ok(out) if matches!(out.status.code(), Some(0) | Some(1)) => {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            if text.is_empty() {
                return (None, "skipped (empty diff)".to_string());
            }
            text
        }
        _ => return (None, "skipped (git unavailable)".to_string()),
    };

    // 头部归一化：a/a/<name> → a/<name>、b/b/<name> → b/<name>。hunk 体不动。
    // 注意保留 raw 的末尾换行（.lines() 会吞掉它，而补丁必须以换行结尾）。
    let mut normalized = raw
        .lines()
        .map(|line| {
            if line.starts_with("diff --git ")
                || line.starts_with("--- ")
                || line.starts_with("+++ ")
            {
                line.replacen("a/a/", "a/", 1).replacen("b/b/", "b/", 1)
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if raw.ends_with('\n') {
        normalized.push('\n');
    }
    let diff = normalized;

    // 自检：before 写进临时工作副本，验证归一化后的 diff 能被 git 应用
    // （git apply -p1 剥前缀后目标正是 work/<name>）。补丁文件也放 work 内。
    let work_dir = dir.path().join("work");
    let work = work_dir.join(&name);
    let check = if std::fs::create_dir_all(&work_dir).is_ok()
        && std::fs::write(&work, before).is_ok()
        && std::fs::write(work_dir.join("preview.patch"), &diff).is_ok()
    {
        match tokio::process::Command::new("git")
            .args(["apply", "--check", "preview.patch"])
            .current_dir(dir.path().join("work"))
            .stdin(Stdio::null())
            .output()
            .await
        {
            Ok(out) if out.status.success() => "PASS".to_string(),
            Ok(out) => format!("FAIL: {}", String::from_utf8_lossy(&out.stderr).trim()),
            Err(_) => "skipped (git spawn failed)".to_string(),
        }
    } else {
        "skipped (temp setup failed)".to_string()
    };

    (Some(diff), check)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_simple_patch() {
        let content = vec!["fn hello() {", "    println!(\"old\");", "}"];
        let patch = vec![
            "@@ -1,3 +1,3 @@",
            " fn hello() {",
            "-    println!(\"old\");",
            "+    println!(\"new\");",
            " }",
        ];
        let (result, strategy) = apply_patch_internal(&content, &patch, false).unwrap();
        assert_eq!(strategy, MatchStrategy::Exact);
        assert_eq!(result[1], "    println!(\"new\");");
    }

    #[test]
    fn test_fuzzy_match() {
        let content = vec![
            "// some comment",
            "fn hello() {",
            "    println!(\"old\");",
            "}",
            "// trailing",
        ];
        let patch = vec![
            "@@ -2,3 +2,3 @@",
            " fn hello() {",
            "-    println!(\"old\");",
            "+    println!(\"new\");",
            " }",
        ];
        let (result, strategy) = apply_patch_internal(&content, &patch, true).unwrap();
        assert_eq!(strategy, MatchStrategy::Exact);
        assert_eq!(result[2], "    println!(\"new\");");
    }

    #[test]
    fn test_fuzzy_fallback() {
        // Hunk hints at line 5 but content has only 4 lines before the match.
        let content = vec!["line1", "line2", "fn old_func() {", "    return 1;", "}"];
        let patch = vec![
            "@@ -3,3 +3,3 @@",
            " fn old_func() {",
            "-    return 1;",
            "+    return 42;",
            " }",
        ];
        let (result, strategy) = apply_patch_internal(&content, &patch, true).unwrap();
        assert_eq!(strategy, MatchStrategy::Exact);
        assert_eq!(result[3], "    return 42;");
    }

    #[test]
    fn test_add_lines() {
        let content = vec!["fn main() {", "    let x = 1;", "}"];
        let patch = vec![
            "@@ -1,3 +1,5 @@",
            " fn main() {",
            "+    println!(\"start\");",
            "     let x = 1;",
            "+    println!(\"end\");",
            " }",
        ];
        let (result, strategy) = apply_patch_internal(&content, &patch, false).unwrap();
        assert_eq!(strategy, MatchStrategy::Exact);
        assert_eq!(result.len(), 5);
        assert_eq!(result[1], "    println!(\"start\");");
        assert_eq!(result[3], "    println!(\"end\");");
    }

    #[test]
    fn test_remove_lines() {
        let content = vec![
            "fn main() {",
            "    println!(\"hello\");",
            "    println!(\"world\");",
            "}",
        ];
        let patch = vec![
            "@@ -1,4 +1,2 @@",
            " fn main() {",
            "-    println!(\"hello\");",
            "-    println!(\"world\");",
            " }",
        ];
        let (result, strategy) = apply_patch_internal(&content, &patch, false).unwrap();
        assert_eq!(strategy, MatchStrategy::Exact);
        assert_eq!(result.len(), 2);
    }

    // ── S2：匹配阶梯 + 宁拒勿改 + 陈旧读校验 + dry_run ──

    #[test]
    fn ladder_trims_whitespace_and_preserves_context_bytes() {
        let content = vec!["alpha  ", "beta"];
        let patch = vec!["@@ -1,2 +1,2 @@", " alpha", "-beta", "+beta2"];
        let (result, strategy) = apply_patch_internal(&content, &patch, true).unwrap();
        // trim 命中：上下文行保留文件原字节（不做空白归一化）。
        assert_eq!(result[0], "alpha  ");
        assert_eq!(result[1], "beta2");
        assert_eq!(strategy, MatchStrategy::Trim);
        assert!(strategy_warning(strategy).contains("matched via trim strategy"));
    }

    #[test]
    fn ladder_exact_only_when_fuzzy_disabled() {
        let content = vec!["alpha  ", "beta"];
        let patch = vec!["@@ -1,2 +1,2 @@", " alpha", "-beta", "+beta2"];
        let err = apply_patch_internal(&content, &patch, false).unwrap_err();
        assert!(err.contains("Cannot find matching context"), "{err}");
    }

    #[test]
    fn ladder_scans_backward_from_hint() {
        // hint 指向文件尾部，但真实位置在头部——exact 档向前扫描兜住。
        let content = vec!["fn old() {}", "x", "y", "z"];
        let patch = vec!["@@ -9,1 +9,1 @@", "-fn old() {}", "+fn new() {}"];
        let (result, strategy) = apply_patch_internal(&content, &patch, false).unwrap();
        assert_eq!(result[0], "fn new() {}");
        assert_eq!(strategy, MatchStrategy::Exact);
    }

    #[test]
    fn partial_context_divergence_rejected_even_fuzzy() {
        // 中间行真的变了：trim 也救不了 → 拒绝，绝不猜。
        // 旧行为会按打分选窗口后盲改，此测试锁住宁拒勿改语义。
        let content = vec!["alpha", "beta", "gamma"];
        let patch = vec!["@@ -1,2 +1,2 @@", " alpha", "-WRONG", "+fixed"];
        let err = apply_patch_internal(&content, &patch, true).unwrap_err();
        assert!(err.contains("Cannot find matching context"), "{err}");
    }

    #[test]
    fn interior_whitespace_divergence_rejected() {
        // 内部空白差异：trim 只容忍首尾，内部差异必须拒绝。
        let content = vec!["alpha beta", "gamma"];
        let patch = vec!["@@ -1,1 +1,1 @@", "-alpha  beta", "+fixed"];
        let err = apply_patch_internal(&content, &patch, true).unwrap_err();
        assert!(err.contains("Cannot find matching context"), "{err}");
    }

    #[tokio::test]
    async fn apply_patch_expect_tag_stale_rejects() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("v.txt");
        std::fs::write(&file, "v1 content\n").unwrap();
        let args = serde_json::json!({
            "path": file.to_string_lossy(),
            "patch": "--- a/v.txt\n+++ b/v.txt\n@@ -1 +1 @@\n-v1 content\n+v2\n",
            "expect_tag": "ZZZZ",
        });
        let err = ApplyPatch.execute(args).await.unwrap_err();
        assert!(err.to_string().contains("stale read detected"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "v1 content\n",
            "陈旧补丁不得落盘"
        );
    }

    #[tokio::test]
    async fn apply_patch_dry_run_previews_without_writing() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("code.txt");
        std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
        let args = serde_json::json!({
            "path": file.to_string_lossy(),
            "patch": "--- a/code.txt\n+++ b/code.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n",
            "dry_run": true,
        });
        let out = ApplyPatch.execute(args).await.unwrap();
        assert!(out.contains("Dry run — no files were modified"), "{out}");
        assert!(out.contains("+TWO"), "{out}");
        assert!(
            out.contains("git apply --check: PASS") || out.contains("git unavailable"),
            "{out}"
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "one\ntwo\nthree\n",
            "dry_run 不得落盘"
        );
    }

    #[tokio::test]
    async fn apply_patch_dry_run_marks_missing_trailing_newline() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("eof.txt");
        std::fs::write(&file, "one\ntwo").unwrap(); // 无结尾换行
        let args = serde_json::json!({
            "path": file.to_string_lossy(),
            "patch": "--- a/eof.txt\n+++ b/eof.txt\n@@ -1,2 +1,2 @@\n one\n-two\n+TWO",
            "dry_run": true,
        });
        let out = ApplyPatch.execute(args).await.unwrap();
        assert!(out.contains("Dry run"), "{out}");
        assert!(
            out.contains("\\ No newline at end of file") || out.contains("git unavailable"),
            "{out}"
        );
    }

    // ── patch body path safety (sandbox bypass defense) ──

    #[test]
    fn check_patch_body_paths_allows_relative_inside_tree() {
        let patch = "--- a/src/foo.rs\n+++ b/src/foo.rs\n@@ -1 +1 @@\n-old\n+new\n";
        assert!(check_patch_body_paths(patch, "src/foo.rs").is_ok());
    }

    #[test]
    fn check_patch_body_paths_rejects_absolute_etc_passwd() {
        // `+++ b//etc/passwd` parses to path `/etc/passwd` after the `b/`
        // convention prefix is stripped — the leading `/` survives and the
        // path is absolute. This is the canonical smuggling form: a patch
        // whose `+++ b/` header carries an absolute target past the top-level
        // `args.path` sandbox check.
        let patch = "--- a/src/foo.rs\n+++ b//etc/passwd\n@@ -1 +1 @@\n-old\n+new\n";
        let err = check_patch_body_paths(patch, "src/foo.rs").unwrap_err();
        assert!(err.contains("sandbox violation"), "got: {err}");
        assert!(err.contains("/etc/passwd"), "got: {err}");
    }

    #[test]
    fn check_patch_body_paths_rejects_dotdot_escape() {
        // `+++ b../../etc/passwd` is relative but escapes the working tree
        // via `..`. The `b/` prefix strips to `../../etc/passwd` — relative
        // but Component::ParentDir shows up.
        let patch = "--- a/x\n+++ b../../etc/passwd\n@@ -1 +1 @@\n-a\n+b\n";
        let err = check_patch_body_paths(patch, "x").unwrap_err();
        assert!(err.contains("sandbox violation"), "got: {err}");
        assert!(err.contains("'..' escape"), "got: {err}");
    }

    #[tokio::test]
    async fn apply_patch_rejects_sandbox_violation_in_body() {
        // End-to-end at the `Tool::execute` boundary: a patch whose `+++ b/`
        // header smuggles `/etc/passwd` while the top-level `args.path` looks
        // innocent. The tool must refuse with a sandbox-violation message
        // before reading or writing anything.
        let dir = tempdir().unwrap();
        let innocent = dir.path().join("foo.rs");
        std::fs::write(&innocent, "line1\nline2\nline3\n").unwrap();
        let malicious_patch =
            "--- a/foo.rs\n+++ b//etc/passwd\n@@ -1,2 +1,2 @@\n line1\n-line2\n+EVIL\n line3\n"
                .to_string();
        let args = serde_json::json!({
            "path": innocent.to_string_lossy(),
            "patch": malicious_patch,
        });
        let err = ApplyPatch.execute(args).await.unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("sandbox violation"),
            "tool must surface sandbox violation, got: {msg}"
        );
        assert!(
            msg.contains("/etc/passwd"),
            "error must name the smuggled path, got: {msg}"
        );

        // Side-effect check: the innocent file must NOT have been touched.
        let after = std::fs::read_to_string(&innocent).unwrap();
        assert_eq!(after, "line1\nline2\nline3\n");
    }
}
