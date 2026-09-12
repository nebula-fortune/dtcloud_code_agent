//! Tool output truncation: per-tool caps + universal line/char ceilings +
//! per-turn budget enforcement. Mirrors the reference agent `ctx/truncate.rs`
//! 軚量子集 — keeps long sessions from filling the context window with verbose
//! tool output (read_file / web_fetch / grep / bash), without the heavy
//! `CtxBuilder` trait / render pipeline / compression-plan machinery.
//!
//! The historical lesson (recorded in the reference agent) driving the
//! per-tool exemptions:
//!
//! - `bash` output is left alone here. The universal line/char caps below
//!   are purely numeric and technology-stack-neutral — earlier "smart
//!   extraction" assumed English error keywords and hardcoded build tool
//!   names, which silently dropped non-matching stderr (e.g. a 50-line
//!   Chinese compiler trace was collapsed with no diagnostic content
//!   surviving). Technology-stack neutrality is a project rule, and the
//!   cross-batch `loop_guard` now catches the retry-loop bug class that
//!   smart-extraction was trying to prevent.
//! - `read_file` is exempt from BOTH the universal 300-line cap AND the
//!   universal char cap. It has its own intelligent truncation
//!   (auto-skeleton + dynamic char-limit) inside the `read_file` tool itself.
//!   Applying the blanket caps here was the root cause of 26-turn
//!   exploration sessions: a 950-line file (38K chars) truncated to 8K
//!   (200 lines) forced 20+ turns of grep/read fragments to recover.

use crate::message::Message;
use crate::message::Role;

/// Per-tool output truncation policy. Returns the (possibly) truncated output
/// string for a single tool result.
///
/// Dispatch by tool name:
/// - `bash` / `read_file`: no per-tool truncation. The universal caps below
///   are sufficient. `read_file` owns its own intelligent truncation; touching
///   it here would invert that and shrink file contents to ~30 lines.
/// - `web_fetch`: `truncate_generic(result, 150, 20, 40)` — fetched pages are
///   verbose and rarely carry actionable content past the first 150 lines.
/// - everything else (grep / glob / ls / list_symbols / lsp_query / etc.):
///   `truncate_generic(result, 200, 30, 50)`.
///
/// After the per-tool pass, two universal ceilings apply regardless of tool
/// (except `read_file` which is exempt from both):
///
/// 1. **Universal line ceiling** (`UNIVERSAL_MAX_LINES = 300`): if output
///    exceeds 300 lines, keep the first `HEAD = 50` and last `TAIL = 50`
///    lines with a `[… N lines omitted …]` marker. Protects against unknown
///    tools with no per-tool logic, compile error compression that fails to
///    shrink, and edge-case formats with embedded huge blobs.
/// 2. **Universal char ceiling**: `hard_char_limit = (context_window / 8)
///    .min(32_000).max(8_000)` chars. When output exceeds it, keep the head
///    2/3 and tail 1/3 (tools often put errors/status at the end) with a
///    `[… N chars omitted …]` marker.
///
/// `context_window` is the effective token budget for this provider
/// (`provider.context_window`, clamped to a defensive minimum). 0 means
/// "no window known" — both universal ceilings fall back to defensive
/// floors (300 lines; 8_000 chars) so truncation still protects long
/// sessions when the provider hasn't reported a window.
#[must_use]
pub fn truncate_output(output: &str, tool_name: &str, context_window: usize) -> String {
    truncate_output_with_artifact(output, tool_name, context_window, None)
}

/// 带找回路径的截断（omp artifact 模式）：当输出被实际截短时，
/// 原文全文写入 `artifact_dir` 下的 `<seq>_<tool>.log`，截断标记中带
/// `artifact://<file>` 引用——模型/用户可按需找回，上下文只装头部。
/// `artifact_dir` 为 None 时退化为纯截断（现有行为）。
#[must_use]
pub fn truncate_output_with_artifact(
    output: &str,
    tool_name: &str,
    context_window: usize,
    artifact_dir: Option<&std::path::Path>,
) -> String {
    let mut s = output.to_string();

    // Per-tool truncation. `bash` and `read_file` get no per-tool pass —
    // bash is handled by output_clean.rs (Token Efficient Mode) and the
    // universal caps below; read_file owns its own intelligent truncation.
    match tool_name {
        "bash" | "read_file" => {}
        "web_fetch" => s = truncate_generic(&s, 150, 20, 40),
        _ => s = truncate_generic(&s, 200, 30, 50),
    }

    // ── Universal line-count ceiling ──
    // Applies after per-tool truncate. SKIP for read_file: it has its own
    // 2000-line intelligent truncation (auto-skeleton + outline) inside the
    // tool. The 300-line blanket cap is too aggressive for typical source
    // files (Vue SFC 300-500 lines, Java 200-400 lines) — it cuts navItems /
    // data definitions in the middle, causing edit_file old_string mismatch
    // on the next turn. The hard_char_limit below still applies as the
    // safety net.
    if tool_name != "read_file" {
        const UNIVERSAL_MAX_LINES: usize = 300;
        // Collect lines once — calling `.lines().count()` + `.lines().collect()`
        // walks the slice twice for zero gain (count == vec.len()), mirroring
        // the M8 single-pass refactor in `truncate_generic`.
        let lines: Vec<&str> = s.lines().collect();
        let line_count = lines.len();
        if line_count > UNIVERSAL_MAX_LINES {
            const HEAD: usize = 50;
            const TAIL: usize = 50;
            let head_part = lines[..HEAD.min(lines.len())].join("\n");
            let tail_part = lines[lines.len().saturating_sub(TAIL)..].join("\n");
            let omitted = line_count.saturating_sub(HEAD + TAIL);
            s = format!(
                "{head_part}\n\n[... {omitted} lines omitted (universal 300-line cap) ...]\n\n{tail_part}"
            );
        }
    }

    // ── Universal char-count ceiling ──
    // INVARIANT: read_file MUST be skipped here too. read_file has its own
    // truncation (auto_skeleton + dynamic char_limit) in read_file.rs.
    // Other tools (bash, grep, etc.) still get the char cap.
    if tool_name == "read_file" {
        // read_file: no char cap. Managed by read_file.rs internally.
    } else {
        let hard_char_limit = (context_window / 8).clamp(8_000, 32_000);
        if s.len() > hard_char_limit {
            let chars: Vec<char> = s.chars().collect();
            let head_chars = hard_char_limit * 2 / 3;
            let tail_chars = hard_char_limit / 3;
            let head_part: String = chars[..head_chars.min(chars.len())].iter().collect();
            let tail_part: String = chars[chars.len().saturating_sub(tail_chars)..]
                .iter()
                .collect();
            let omitted = chars.len().saturating_sub(head_chars + tail_chars);
            s = format!(
                "{head_part}\n\n[... {omitted} chars omitted (universal {hard_char_limit} char cap) ...]\n\n{tail_part}"
            );
        }
    }

    // 截短确实发生且提供了 artifact 目录：原文落盘，引用嵌入标记。
    if s.len() < output.len() {
        if let Some(dir) = artifact_dir {
            if let Some(file) = save_artifact(dir, tool_name, output) {
                s.push_str(&format!("\n[full output saved: artifact://{file}]"));
            }
        }
    }
    s
}

/// 原子写原文到 artifact 目录，返回文件名。
fn save_artifact(dir: &std::path::Path, tool: &str, content: &str) -> Option<String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    static LAST_MINUTE: std::sync::Mutex<(u64, u64)> = std::sync::Mutex::new((0, 0));
    // 每分钟序列 + 进程内原子计数，文件名可读且基本不冲突。
    let minute = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 60)
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let safe_tool: String = tool
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = format!("{minute:x}_{seq:03x}_{safe_tool}.log");
    let _ = LAST_MINUTE.lock().map(|mut g| *g = (minute, seq));
    let path = dir.join(&name);
    std::fs::write(&path, content).ok()?;
    Some(name)
}

/// Generic head+tail truncation by line count. If `output` has more than
/// `max_lines` lines, keep the first `head_lines` and last `tail_lines`
/// lines with a marker noting how many were omitted. Output under the cap
/// is returned unchanged.
///
/// Used by [`truncate_output`] for `web_fetch` and the catch-all branch.
/// Pure numeric caps — no "smart extraction" pattern matching (the reference
/// agent retired that for technology-stack neutrality; the cross-batch
/// `loop_guard` catches the retry-loop bug class it was trying to prevent).
#[must_use]
pub fn truncate_generic(
    output: &str,
    max_lines: usize,
    head_lines: usize,
    tail_lines: usize,
) -> String {
    // Collect lines once — calling `.lines().count()` + `.lines().collect()`
    // walks the slice twice for zero gain (count == vec.len()).
    let lines: Vec<&str> = output.lines().collect();
    let line_count = lines.len();
    if line_count <= max_lines {
        return output.to_string();
    }
    let head_part = lines[..head_lines.min(lines.len())].join("\n");
    let tail_part = lines[lines.len().saturating_sub(tail_lines)..].join("\n");
    let omitted = line_count.saturating_sub(head_lines + tail_lines);
    format!("{head_part}\n\n[... {omitted} lines omitted ...]\n\n{tail_part}")
}

/// Per-turn budget enforcement. After all tool calls in this LLM round have
/// been truncated individually by [`truncate_output`], inspect the just-pushed
/// Tool messages and shrink any that still exceed the per-turn budget.
///
/// `messages` is the full session message vec; `tool_count` is how many Tool
/// messages were pushed this round (the trailing `tool_count` messages). We
/// key each result by the real tool that produced it (via `call_id_to_tool`
/// when supplied, or by scanning ALL messages as a fallback) so a mixed-tool
/// turn (e.g. read_file → bash) is truncated by each result's own rules.
///
/// `call_id_to_tool`: optional pre-built `(call_id, tool_name)` map from the
/// ATC message that triggered this round. When supplied, the O(n) full-session
/// scan is skipped entirely — for a 200-message session this cuts ~200
/// allocations per LLM round. Pass `None` for the legacy fallback (scan all
/// messages).
///
/// Per-turn budget: `(context_window / 4).min(64_000).max(4_000)` chars.
/// When total chars exceed it, shrink every result proportionally (keep head
/// 2/3 + tail 1/3 + marker). This keeps the turn's tool output collectively
/// under budget so the model can correlate multi-read fragments without each
/// re-read showing different truncated slices.
///
/// Mirrors the reference agent `post_process_tool_results`.
///
/// Operates **in place** on `messages`: only the trailing `tool_count`
/// Tool-role messages are mutated (truncated / budgeted); the head is
/// untouched. This avoids cloning the entire conversation history every
/// LLM round (the previous `&[Message] -> Vec<Message>` form did a full
/// `to_vec()` of the history each turn — O(n²) over a long session).
pub fn post_process_tool_results(
    messages: &mut [Message],
    tool_count: usize,
    current_tool_name: &str,
    context_window: usize,
    call_id_to_tool: Option<Vec<(String, String)>>,
) {
    post_process_tool_results_with_artifacts(
        messages,
        tool_count,
        current_tool_name,
        context_window,
        call_id_to_tool,
        None,
    )
}

/// 带 artifact 目录的版本：截短发生时原文落盘，截断标记带 artifact:// 引用。
pub fn post_process_tool_results_with_artifacts(
    messages: &mut [Message],
    tool_count: usize,
    current_tool_name: &str,
    context_window: usize,
    call_id_to_tool: Option<Vec<(String, String)>>,
    artifact_dir: Option<&std::path::Path>,
) {
    let len = messages.len();
    let start = len.saturating_sub(tool_count);
    if start >= len {
        return;
    }

    // Build call_id → real tool_name lookup so each ToolResult is truncated
    // by the rules of the tool that actually produced it. When `call_id_to_tool`
    // is supplied (the common path from the agent loop), we skip the O(n)
    // full-session scan entirely — only the ATC message's tool_call entries
    // need to be indexed.
    let lookup: std::collections::HashMap<String, String> = match call_id_to_tool {
        Some(pairs) => pairs.into_iter().collect(),
        None => {
            let mut m = std::collections::HashMap::new();
            for msg in messages.iter() {
                for tc in &msg.tool_calls {
                    m.insert(tc.id.clone(), tc.name.clone());
                }
            }
            m
        }
    };

    // Pass 1: per-result truncation, keyed by each result's real tool.
    // `current_tool_name` is the fallback for results with no paired
    // ATC in the message vec (e.g. orphaned test fixtures).
    for msg in messages[start..len].iter_mut() {
        let tool_name = msg
            .tool_call_id
            .as_deref()
            .and_then(|id| lookup.get(id).map(String::as_str))
            .unwrap_or(current_tool_name);
        // Only truncate Tool-role messages; skip anything else that might
        // have landed in the tail (defensive — the run loop only pushes Tool
        // messages here, but a malformed caller shouldn't corrupt other roles).
        if msg.role != Role::Tool {
            continue;
        }
        let truncated =
            truncate_output_with_artifact(&msg.content, tool_name, context_window, artifact_dir);
        if truncated != msg.content {
            msg.content = truncated;
        }
    }

    // Pass 2: per-turn budget enforcement.
    // INVARIANT: turn_budget must scale with context_window. A fixed 16K cap
    // at a 128K ctx meant a single turn of 3 file reads got "trimmed to fit
    // turn budget" — the model saw different fragments each re-read and
    // couldn't correlate them. Now: ctx/4 with cap at 64K chars, floor 4K.
    let turn_budget = (context_window / 4).clamp(4_000, 64_000);
    let mut total_chars: usize = 0;
    for msg in messages[start..len].iter() {
        if msg.role == Role::Tool {
            total_chars += msg.content.len();
        }
    }

    if total_chars > turn_budget {
        let ratio = turn_budget as f64 / total_chars as f64;
        for msg in messages[start..len].iter_mut() {
            if msg.role != Role::Tool {
                continue;
            }
            let target = (msg.content.len() as f64 * ratio) as usize;
            if msg.content.len() > target && target > 200 {
                let chars: Vec<char> = msg.content.chars().collect();
                let head = target * 2 / 3;
                let tail = target / 3;
                let head_part: String = chars[..head.min(chars.len())].iter().collect();
                let tail_part: String = chars[chars.len().saturating_sub(tail)..].iter().collect();
                msg.content =
                    format!("{head_part}\n[... trimmed to fit turn budget ...]\n{tail_part}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{Message, Role, ToolCall};

    fn make_tool_result(call_id: &str, output: &str) -> Message {
        Message {
            role: Role::Tool,
            content: output.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: Some(call_id.to_string()),
            is_error: Some(false),
            attachments: Vec::new(),
        }
    }

    fn make_atc(call_id: &str, tool_name: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: String::new(),
            tool_calls: vec![ToolCall {
                id: call_id.to_string(),
                name: tool_name.to_string(),
                arguments: String::new(),
            }],
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        }
    }

    fn make_user(text: &str) -> Message {
        Message::user(text)
    }

    // ── truncate_generic ──

    #[test]
    fn truncate_generic_under_limit_unchanged() {
        let s = "line1\nline2\nline3";
        assert_eq!(truncate_generic(s, 10, 1, 1), s);
    }

    #[test]
    fn truncate_generic_over_limit_has_head_and_tail() {
        let s: String = (1..=10)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let out = truncate_generic(&s, 5, 2, 1);
        assert!(out.starts_with("line1\nline2"));
        assert!(out.contains("lines omitted"));
        assert!(out.contains("line10"));
        // head + marker + tail structure
        assert!(out.contains("\n\n[..."));
    }

    #[test]
    fn truncate_generic_empty_input() {
        assert_eq!(truncate_generic("", 10, 1, 1), "");
    }

    #[test]
    fn truncate_generic_exact_limit_unchanged() {
        let s = "a\nb\nc";
        // 3 lines, limit 3 → unchanged
        assert_eq!(truncate_generic(s, 3, 1, 1), s);
    }

    // ── truncate_output per-tool dispatch ──

    #[test]
    fn truncate_output_bash_short_passes_through_verbatim() {
        // bash has no per-tool truncation; only universal caps apply.
        let out = truncate_output("hello\nworld", "bash", 128_000);
        assert_eq!(out, "hello\nworld");
    }

    #[test]
    fn truncate_output_read_file_short_passes_through_verbatim() {
        let out = truncate_output("line1\nline2", "read_file", 128_000);
        assert_eq!(out, "line1\nline2");
    }

    #[test]
    fn truncate_output_bash_huge_output_hits_universal_line_cap_only() {
        // 400 short lines, ctx 128K → hard_char_limit = 16K, far above output.
        // But UNIVERSAL_MAX_LINES = 300 → head 50 + tail 50 + marker.
        let s: String = (1..=400)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let out = truncate_output(&s, "bash", 128_000);
        assert!(out.contains("lines omitted (universal 300-line cap)"));
        assert!(out.starts_with("line1\n"));
        assert!(out.contains("line400"));
        // 400 - 100 = 300 omitted
        assert!(out.contains("300 lines omitted"));
    }

    #[test]
    fn truncate_output_universal_cap_is_single_pass() {
        // Perf characteristic, not strict timing. M8 single-pass refactor
        // (commit `405e545c`) made `truncate_generic` collect lines once and
        // derive `line_count` from `lines.len()`. The parallel block in
        // `truncate_output`'s universal line cap was missed; it still walked
        // the slice twice (`.lines().count()` + `.lines().collect()`).
        //
        // Verify the output is correct for a 1.2K-line input (well above the
        // 300-line universal cap). The visible contract is unchanged; we
        // only assert the result is right so the refactor can't silently
        // shift the line boundaries.
        let n = 1_200usize;
        let s: String = (1..=n)
            .map(|i| format!("L{i:04}"))
            .collect::<Vec<_>>()
            .join("\n");
        let out = truncate_output(&s, "bash", 128_000);
        // Head: lines 1..=50. Tail: lines n-49..=n (50 lines).
        assert!(out.starts_with("L0001\n"), "head line 1 should survive");
        assert!(
            out.starts_with("L0001\nL0002\n"),
            "head 50 lines should survive"
        );
        assert!(
            out.contains(&format!("L{n:04}")),
            "tail line {n} should survive"
        );
        assert!(out.contains("lines omitted (universal 300-line cap)"));
        // 1200 - 50 - 50 = 1100 omitted
        assert!(out.contains("1100 lines omitted"));
    }

    #[test]
    fn truncate_output_bash_huge_chars_hits_universal_char_cap() {
        // A few very long lines: under line cap, over char cap.
        // ctx 8000 → hard_char_limit = 8000/8 = 1000, floor 8000 → 8000.
        // Wait: (8000/8).min(32_000).max(8_000) = 1000.max(8000) = 8000.
        // So hard_char_limit = 8000. Build a 10K-char single line.
        let huge = "a".repeat(10_000);
        let out = truncate_output(&huge, "bash", 8_000);
        assert!(out.contains("chars omitted (universal"));
        assert!(out.contains("8000 char cap"));
    }

    #[test]
    fn truncate_output_read_file_exempt_from_universal_line_cap() {
        // 400 lines under read_file → no universal 300-line cap applied.
        let s: String = (1..=400)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let out = truncate_output(&s, "read_file", 128_000);
        // No 300-line marker, content preserved (char cap is 16K > ~1.8K).
        assert!(!out.contains("universal 300-line cap"));
        assert_eq!(out, s);
    }

    #[test]
    fn truncate_output_read_file_exempt_from_universal_char_cap() {
        // 10K chars under read_file → exempt from universal char cap.
        let huge = "a".repeat(10_000);
        let out = truncate_output(&huge, "read_file", 8_000);
        assert_eq!(out, huge);
    }

    #[test]
    fn truncate_output_web_fetch_150_line_cap() {
        // 200 short lines under web_fetch → per-tool 150-line cap kicks in
        // BEFORE universal 300-line cap (output after per-tool is ~110 lines
        // → under 300 → no second truncation).
        let s: String = (1..=200)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let out = truncate_output(&s, "web_fetch", 128_000);
        assert!(out.contains("lines omitted"));
        assert!(out.starts_with("line1\n"));
        // head 20 + tail 40 = 60 lines + marker; no "universal" suffix
        assert!(!out.contains("universal"));
    }

    #[test]
    fn truncate_output_generic_tool_200_line_cap() {
        // 250 lines under catch-all → 200-line cap → head 30 + tail 50.
        let s: String = (1..=250)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let out = truncate_output(&s, "grep", 128_000);
        assert!(out.contains("lines omitted"));
        assert!(out.starts_with("line1\n"));
        assert!(!out.contains("universal"));
    }

    #[test]
    fn truncate_output_chinese_stderr_survives_truncation() {
        // Regression: "smart extraction" used to collapse non-English stderr.
        // Now we just keep head+tail — Chinese content must survive verbatim.
        let lines: Vec<String> = (1..=400).map(|i| format!("错误{i}: 类型不符")).collect();
        let s = lines.join("\n");
        let out = truncate_output(&s, "bash", 128_000);
        // head must contain Chinese content verbatim (no mojibake / collapse)
        assert!(out.starts_with("错误1: 类型不符"));
        assert!(out.contains("错误400: 类型不符"));
    }

    #[test]
    fn truncate_output_caps_never_grow_with_huge_window() {
        // ctx 1_000_000 → hard_char_limit = (1M/8).min(32K).max(8K) = 32K.
        // Build 40K single line → should hit 32K cap.
        let huge = "a".repeat(40_000);
        let out = truncate_output(&huge, "bash", 1_000_000);
        assert!(out.contains("32000 char cap"));
    }

    #[test]
    fn truncate_output_zero_context_window_uses_defensive_floor() {
        // ctx 0 → hard_char_limit = (0/8).min(32K).max(8K) = 8K.
        let huge = "a".repeat(10_000);
        let out = truncate_output(&huge, "bash", 0);
        assert!(out.contains("8000 char cap"));
    }

    // ── post_process_tool_results ──

    #[test]
    fn post_process_empty_messages_unchanged() {
        let mut msgs: Vec<Message> = vec![];
        post_process_tool_results(&mut msgs, 0, "bash", 128_000, None);
        assert!(msgs.is_empty());
    }

    #[test]
    fn post_process_no_tool_messages_unchanged() {
        let mut msgs = vec![make_user("hello"), make_user("world")];
        post_process_tool_results(&mut msgs, 0, "bash", 128_000, None);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].content, "hello");
        assert_eq!(msgs[1].content, "world");
    }

    #[test]
    fn post_process_truncates_large_tool_result_by_real_tool() {
        // Mixed-tool turn: read_file (exempt from caps) → bash (capped).
        // Without call_id keying, bash would be truncated under read_file's
        // exemption — invert that and you shrink file contents to ~30 lines.
        let bash_call_id = "call_bash";
        let read_call_id = "call_read";
        let bash_huge: String = (1..=400)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let read_huge: String = (1..=400)
            .map(|i| format!("readline{i}"))
            .collect::<Vec<_>>()
            .join("\n");

        let mut msgs = vec![
            make_atc(read_call_id, "read_file"),
            make_atc(bash_call_id, "bash"),
            make_tool_result(read_call_id, &read_huge),
            make_tool_result(bash_call_id, &bash_huge),
        ];
        // 2 tool results this round:
        post_process_tool_results(&mut msgs, 2, "bash", 128_000, None);
        // read_file result exempt → unchanged
        assert_eq!(msgs[2].content, read_huge);
        // bash result hit universal 300-line cap
        assert!(msgs[3].content.contains("universal 300-line cap"));
    }

    #[test]
    fn post_process_keys_truncation_by_each_result_tool_not_current() {
        // Regression: if we keyed by `current_tool_name` only, a read_file
        // result in a turn whose last tool was bash would be truncated under
        // bash's caps, inverting read_file's exemption. Verify keying.
        let read_call_id = "call_read";
        let read_huge: String = (1..=400)
            .map(|i| format!("readline{i}"))
            .collect::<Vec<_>>()
            .join("\n");

        let mut msgs = vec![
            make_atc(read_call_id, "read_file"),
            // current_tool_name passed as "bash" — but read_call_id maps to read_file
            make_tool_result(read_call_id, &read_huge),
        ];
        post_process_tool_results(&mut msgs, 1, "bash", 128_000, None);
        // read_file keyed → exempt → unchanged
        assert_eq!(msgs[1].content, read_huge);
    }

    #[test]
    fn post_process_per_turn_budget_shrinks_all_results_proportionally() {
        // Build two tool results totaling over turn_budget. With ctx=0,
        // turn_budget = (0/4).clamp(4K, 64K) = 4K (defensive floor).
        // Two results of 2500 chars each = 5000 > 4000 → ratio 0.8 → each
        // shrunk to ~2000 chars (above the 200-char floor).
        let r1: String = "a".repeat(2500);
        let r2: String = "b".repeat(2500);
        let mut msgs = vec![
            make_atc("c1", "bash"),
            make_atc("c2", "bash"),
            make_tool_result("c1", &r1),
            make_tool_result("c2", &r2),
        ];
        post_process_tool_results(&mut msgs, 2, "bash", 0, None);
        assert!(msgs[2].content.contains("trimmed to fit turn budget"));
        assert!(msgs[3].content.contains("trimmed to fit turn budget"));
        // Each shrunk: content < original 2500
        assert!(msgs[2].content.len() < 2500);
        assert!(msgs[3].content.len() < 2500);
        // Head/tail preserved (b's tail should survive)
        assert!(msgs[2].content.starts_with('a'));
        assert!(msgs[3].content.contains('b'));
    }

    #[test]
    fn post_process_small_results_unchanged() {
        let mut msgs = vec![
            make_atc("c1", "bash"),
            make_tool_result("c1", "small output"),
        ];
        post_process_tool_results(&mut msgs, 1, "bash", 128_000, None);
        assert_eq!(msgs[1].content, "small output");
    }

    #[test]
    fn post_process_skips_non_tool_messages_in_tail() {
        // Defensive: if a caller accidentally included a non-Tool message in
        // the tail, we must not corrupt it (treat it as already-truncated).
        let mut msgs = vec![
            make_atc("c1", "bash"),
            make_tool_result("c1", "tool output"),
            make_user("interleaved user msg"), // shouldn't be here but defensive
        ];
        post_process_tool_results(&mut msgs, 2, "bash", 128_000, None);
        // The user msg should survive verbatim (not treated as a Tool result)
        assert_eq!(msgs[2].role, Role::User);
        assert_eq!(msgs[2].content, "interleaved user msg");
    }
}
