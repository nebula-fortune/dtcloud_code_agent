//! 工具错误构造器——omp「错误文案即 API」的落地层（RFC batch8 S1）。
//!
//! 设计约束：
//! 1. 编辑类工具（`edit_file` / `apply_patch` / `write_file` / `search_replace`）
//!    的错误一律经本模块构造，文案逐字节稳定；文案变更必须改 fixture
//!    （`tool-builtin/tests/edit_fixtures/`），否则 harness 判红。
//! 2. 每条文案按「模型会照着做」来写：错在哪 + 常见原因 + 恢复路径；
//!    失败时给出下一步（closest match 行号、命中行清单、重发指引），
//!    而不是只报「失败」。
//! 3. [`ToolErrorKind`] 是机器可判的稳定分类，宿主据此统计/分流，
//!    绝不解析文案文本。
//!
//! 对标 omp：`crates/edit` 的错误回复即重发授权（mismatch 回显锚点上下文、
//! 多命中给前 5 窗口、not-found 给 closest match）。

use crate::error::{CoreError, ToolErrorKind};

/// closest-match 扫描的行数上限（错误路径只做有界扫描，不拖慢主路径）。
const MAX_SCAN_LINES: usize = 1_000;
/// 相似度比较与摘录的单行字符上限。
const MAX_COMPARE_CHARS: usize = 120;
/// 低于该相似度的 closest-match 不值得展示。
const MIN_SIMILARITY: f64 = 0.3;
/// ambiguous 文案列出的命中行数上限（omp：多命中前 5 窗口）。
const MAX_LISTED_OCCURRENCES: usize = 5;

fn typed(kind: ToolErrorKind, message: String) -> CoreError {
    CoreError::ToolErrorTyped { kind, message }
}

/// 工具入参不完整或不可解析。
pub fn invalid_args(detail: impl std::fmt::Display) -> CoreError {
    typed(
        ToolErrorKind::InvalidArgs,
        format!("invalid args: {detail}"),
    )
}

/// 目标文件无法读取。
pub fn read_failure(path: &str, source: impl std::fmt::Display) -> CoreError {
    typed(
        ToolErrorKind::ReadFailed,
        format!("failed to read {path}: {source}"),
    )
}

/// 落盘失败。
pub fn write_failure(path: &str, source: impl std::fmt::Display) -> CoreError {
    typed(
        ToolErrorKind::WriteFailed,
        format!("failed to write {path}: {source}"),
    )
}

/// 文件沙箱拒绝该路径。文案与 dispatch 侧既有 `Sandbox denied {path}: {reason}`
/// 逐字一致，供 S5 收口时切换到 typed 而不改变模型可见文本。
pub fn sandbox_denied(path: &str, reason: impl std::fmt::Display) -> CoreError {
    typed(
        ToolErrorKind::SandboxDenied,
        format!("Sandbox denied {path}: {reason}"),
    )
}

/// 补丁体不合法（S2 起由 `apply_patch` 使用）。reason 原文透传——
/// Display 已有 `[invalid_patch]` 分类前缀，不再叠加 "invalid patch:"。
pub fn invalid_patch(reason: impl std::fmt::Display) -> CoreError {
    typed(ToolErrorKind::InvalidPatch, reason.to_string())
}

/// loop_guard 判定的 identical-payload 循环（S4 接入 `loop_guard.rs` 后由
/// dispatch 使用；本切片仅提供构造器与文案回归锚点）。
pub fn loop_guard_block(tool: &str, guidance: &str) -> CoreError {
    typed(
        ToolErrorKind::LoopGuard,
        format!("identical payload rejected for `{tool}`; {guidance}"),
    )
}

/// 目标文件不存在（文件级缺失，区别于 old_string 未命中）。文案与
/// 既有 apply_patch 行为逐字一致（"File not found: {path}"）。
pub fn file_not_found(path: &str) -> CoreError {
    typed(ToolErrorKind::NotFound, format!("File not found: {path}"))
}

/// 陈旧读拦截。文案与既有 `edit_file` 行为逐字一致（`tag_tests` 锁定
/// "stale read detected" 短语）。
pub fn stale_tag(path: &str, expect: &str, current: u32) -> CoreError {
    typed(
        ToolErrorKind::StaleTag,
        stale_tag_base(path, expect, current),
    )
}

/// 陈旧读拦截 + 失配恢复升级（RFC batch8 S3）：基础文案不变，追加——
/// (1) 当前真实 tag（4-hex，模型可直接回传 expect_tag 重发同一编辑）；
/// (2) `old_string` 在当前文件中的定位尝试：closest-match + 以命中行为
///     中心的 5 行窗口回显。模型据此判断「目标文本是否仍在」：仍在 →
///     免重读直接换 tag 重发同一编辑；已漂移 → 先重读再改。
/// (3) other-file 归属检测（RFC batch9 T3）：expect 命中登记表中另一个
///     路径时直接指认「拿错文件的 tag」，与「同文件过期读」区分开。
/// omp 第二级恢复（旧快照 remap）暂不做，config 开关已留位
/// （`[agent].expect_tag_remap`，默认关）。无 old_string 的通道
/// （如 apply_patch）传 `None`，只追加 tag 行。
pub fn stale_tag_recovery(
    path: &str,
    expect: &str,
    current: u32,
    old_string: Option<&str>,
    content: Option<&str>,
) -> CoreError {
    let mut message = stale_tag_base(path, expect, current);
    message.push_str(&format!(
        "\nCurrent file tag: [content-tag:{current:04X}] — pass this as expect_tag to retry the same edit."
    ));
    // T3 other-file 归属检测：expect 解析成功且命中登记表中另一个路径
    // 时追加指认行。同路径命中不追加（那就是普通的同文件过期读）；
    // 解析失败或未命中也不追加（保持既有恢复指引不变）。
    if let Ok(want) = u32::from_str_radix(expect.trim_start_matches("0x").trim(), 16) {
        if let Some(owner) = crate::read_tag_registry::owner_of(want) {
            if owner != path {
                message.push_str(&format!(
                    "\nOwnership hint: tag [content-tag:{expect}] belongs to {owner} — you passed a tag read from a different file. Re-read {path} and use the tag from ITS tail."
                ));
            }
        }
    }
    if let (Some(old_string), Some(content)) = (old_string, content) {
        match closest_match(content, old_string) {
            Some(cm) => {
                let pct = (cm.similarity * 100.0).round() as u32;
                message.push_str(&format!(
                    "\nClosest match for your old_string: line {} (similarity {pct}%); 5-line window:",
                    cm.line
                ));
                message.push_str(&render_window(content, cm.line));
                message.push_str(
                    "\nIf the window still shows your target text, re-send the same edit with the tag above; otherwise re-read the file first.",
                );
            }
            None => {
                message.push_str(
                    "\nClosest match for your old_string: none within line-level similarity — re-read the file to locate it.",
                );
            }
        }
    }
    typed(ToolErrorKind::StaleTag, message)
}

/// 基础文案（`stale_tag` / `stale_tag_recovery` 共享；单测逐字锁定）。
fn stale_tag_base(path: &str, expect: &str, current: u32) -> String {
    format!(
        "stale read detected: content-tag mismatch for {path} (expected {expect}, file now {current}). Recovery: re-read the file (read_file path={path}) and retry the edit with the new [content-tag:...] from its tail. The file changed since you last read it; editing on a stale view could corrupt concurrent changes."
    )
}

/// 以 closest-match 命中行为中心的 ≤5 行窗口（1-based 行号，命中行加
/// `>` 标记）。行文本按 [`MAX_COMPARE_CHARS`] 截断，文件首尾越界自动收缩。
fn render_window(content: &str, center: usize) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let start = center.saturating_sub(3);
    let end = (center + 2).min(lines.len());
    let mut out = String::new();
    for (idx, line) in lines[start..end].iter().enumerate() {
        let n = start + idx + 1;
        let clipped: String = line.chars().take(MAX_COMPARE_CHARS).collect();
        let marker = if n == center { ">" } else { " " };
        out.push_str(&format!("\n  {marker} {n}: {clipped}"));
    }
    out
}

/// not-found：教学式文案（omp 风格）+ closest match 定位。
///
/// `content` 是当前磁盘内容，用于计算 closest match（行号 + 相似度），
/// 让模型不用整读文件即可判断「写错了什么」。
pub fn not_found(path: &str, old_string: &str, content: &str) -> CoreError {
    let head: String = old_string.chars().take(80).collect();
    let mut message = format!(
        "old_string not found in {path}. Recovery: re-read the file (read_file path={path}) and copy old_string EXACTLY from current content, including indentation and whitespace. Common causes: (1) the file changed since you last read it; (2) leading/trailing whitespace mismatch (match is byte-exact); (3) old_string recalled from memory instead of copied from the file. First 80 chars searched: {head:?}"
    );
    if let Some(cm) = closest_match(content, old_string) {
        let pct = (cm.similarity * 100.0).round() as u32;
        message.push_str(&format!(
            "\nClosest match: line {} (similarity {pct}%): {:?}",
            cm.line, cm.excerpt
        ));
    }
    typed(ToolErrorKind::NotFound, message)
}

/// 多命中拒绝：既有文案 + 前 5 个命中行号（omp：多命中前 5 窗口）。
pub fn ambiguous(path: &str, old_string: &str, count: usize, content: &str) -> CoreError {
    let (lines, total) = occurrence_lines(content, old_string, MAX_LISTED_OCCURRENCES);
    let mut message = format!(
        "old_string found {count} times in {path}; set replace_all=true or make old_string unique"
    );
    if !lines.is_empty() {
        let listed: Vec<String> = lines.iter().map(|n| format!("line {n}")).collect();
        message.push_str(&format!(". Occurrence line(s): {}", listed.join(", ")));
        let overflow = total.saturating_sub(lines.len());
        if overflow > 0 {
            message.push_str(&format!(" (+{overflow} more)"));
        }
        message.push('.');
    }
    typed(ToolErrorKind::AmbiguousMatch, message)
}

/// closest match 定位结果。
pub(crate) struct ClosestMatch {
    /// 1-based 行号。
    pub line: usize,
    /// 0.0–1.0 相似度（LCS 比率）。
    pub similarity: f64,
    /// 该行摘录（截断到 `MAX_COMPARE_CHARS`）。
    pub excerpt: String,
}

/// 在 `content` 中找与 `needle` 首行最相似的一行（omp：closest match 预览）。
///
/// 有界扫描：最多 `MAX_SCAN_LINES` 行、每行/每针最多 `MAX_COMPARE_CHARS`
/// 字符参与 LCS；低于 [`MIN_SIMILARITY`] 返回 `None`。
pub(crate) fn closest_match(content: &str, needle: &str) -> Option<ClosestMatch> {
    let needle_first = needle.lines().next().unwrap_or(needle);
    if needle_first.trim().is_empty() {
        return None;
    }
    let target: String = needle_first.chars().take(MAX_COMPARE_CHARS).collect();
    let mut best: Option<(usize, f64, &str)> = None;
    for (idx, line) in content.lines().enumerate().take(MAX_SCAN_LINES) {
        let candidate: String = line.chars().take(MAX_COMPARE_CHARS).collect();
        let score = lcs_ratio(&target, &candidate);
        if best.is_none_or(|(_, s, _)| score > s) {
            best = Some((idx + 1, score, line));
        }
        if score >= 1.0 {
            break;
        }
    }
    let (line, score, raw) = best?;
    if score < MIN_SIMILARITY {
        return None;
    }
    let excerpt: String = raw.chars().take(MAX_COMPARE_CHARS).collect();
    Some(ClosestMatch {
        line,
        similarity: score,
        excerpt,
    })
}

/// 字符级 LCS 相似度（比率 0.0–1.0）。两侧先按 `MAX_COMPARE_CHARS` 截断，
/// 单次代价 O(120×120)，错误路径专用。
fn lcs_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().take(MAX_COMPARE_CHARS).collect();
    let b: Vec<char> = b.chars().take(MAX_COMPARE_CHARS).collect();
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut table = vec![0u32; (a.len() + 1) * (b.len() + 1)];
    let width = b.len() + 1;
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            table[i * width + j] = if a[i - 1] == b[j - 1] {
                table[(i - 1) * width + (j - 1)] + 1
            } else {
                table[(i - 1) * width + j].max(table[i * width + (j - 1)])
            };
        }
    }
    let lcs = table[a.len() * width + b.len()];
    f64::from(lcs) / a.len().max(b.len()) as f64
}

/// 统计 `needle` 在 `content` 中的命中行号，最多返回 `cap` 个，另返回总数。
fn occurrence_lines(content: &str, needle: &str, cap: usize) -> (Vec<usize>, usize) {
    let mut lines = Vec::new();
    let mut total = 0usize;
    let mut offset = 0usize;
    while let Some(found) = content.get(offset..).and_then(|rest| rest.find(needle)) {
        total += 1;
        let abs = offset + found;
        if lines.len() < cap {
            lines.push(content[..abs].matches('\n').count() + 1);
        }
        offset = abs + needle.len().max(1);
        if offset > content.len() {
            break;
        }
    }
    (lines, total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_display_is_snake_case_and_stable() {
        let cases = [
            (ToolErrorKind::NotFound, "not_found"),
            (ToolErrorKind::ReadFailed, "read_failed"),
            (ToolErrorKind::AmbiguousMatch, "ambiguous_match"),
            (ToolErrorKind::StaleTag, "stale_tag"),
            (ToolErrorKind::SandboxDenied, "sandbox_denied"),
            (ToolErrorKind::InvalidArgs, "invalid_args"),
            (ToolErrorKind::InvalidPatch, "invalid_patch"),
            (ToolErrorKind::WriteFailed, "write_failed"),
            (ToolErrorKind::LoopGuard, "loop_guard"),
        ];
        for (kind, name) in cases {
            assert_eq!(kind.to_string(), name);
            // Display 逐字节稳定：两次格式化一致。
            assert_eq!(kind.to_string(), kind.to_string());
        }
    }

    #[test]
    fn typed_display_is_kind_prefixed() {
        let err = invalid_args("missing field `old_string`");
        assert_eq!(
            err.to_string(),
            "[invalid_args] invalid args: missing field `old_string`"
        );
    }

    #[test]
    fn not_found_appends_closest_match() {
        let err = not_found("code.rs", "fn main() {", "fn main() {}\nlet x = 1;\n");
        let msg = err.to_string();
        assert!(
            msg.starts_with("[not_found] old_string not found in code.rs."),
            "{msg}"
        );
        assert!(msg.contains("Closest match: line 1"), "{msg}");
        assert!(msg.contains("First 80 chars searched:"), "{msg}");
    }

    #[test]
    fn not_found_without_closest_match_omits_section() {
        let err = not_found("a.txt", "zzz_unrelated_zzz", "hello world\n");
        let msg = err.to_string();
        assert!(!msg.contains("Closest match"), "{msg}");
    }

    #[test]
    fn ambiguous_lists_lines_and_caps_at_five() {
        let content = "x\nx\nx\nx\nx\nx\nx\n";
        let err = ambiguous("x.txt", "x", 7, content);
        let msg = err.to_string();
        assert!(msg.contains("old_string found 7 times in x.txt"), "{msg}");
        assert!(
            msg.contains("Occurrence line(s): line 1, line 2, line 3, line 4, line 5 (+2 more)."),
            "{msg}"
        );
    }

    #[test]
    fn stale_tag_text_is_locked() {
        let err = stale_tag("v.txt", "0001", 0x00ff);
        let msg = err.to_string();
        assert!(
            msg.starts_with("[stale_tag] stale read detected: content-tag mismatch for v.txt (expected 0001, file now 255)."),
            "{msg}"
        );
    }

    #[test]
    fn stale_tag_recovery_appends_fresh_tag_and_window() {
        // S3 恢复升级：基础文案不动，追加 4-hex 当前 tag + closest-match 窗口。
        let content = "alpha\nbeta\ntarget line\nafter1\nafter2\nafter3\n";
        let err = stale_tag_recovery("v.txt", "0001", 0x00ff, Some("target line"), Some(content));
        let msg = err.to_string();
        assert!(
            msg.starts_with("[stale_tag] stale read detected: content-tag mismatch for v.txt (expected 0001, file now 255)."),
            "{msg}"
        );
        assert!(
            msg.contains("Current file tag: [content-tag:00FF]"),
            "{msg}"
        );
        assert!(
            msg.contains("Closest match for your old_string: line 3"),
            "{msg}"
        );
        assert!(msg.contains("> 3: target line"), "{msg}");
        // 窗口以命中行为中心，首尾越界自动收缩：7 行文件中心在第 3 行 → 1..=5。
        assert!(msg.contains("1: alpha"), "{msg}");
        assert!(msg.contains("5: after2"), "{msg}");
        assert!(!msg.contains("after3"), "{msg}");
        assert!(
            msg.contains("re-send the same edit with the tag above"),
            "{msg}"
        );
    }

    #[test]
    fn stale_tag_recovery_without_locate_only_appends_tag() {
        // apply_patch 通道（无 old_string）：只追加 tag 行，不出窗口段。
        let err = stale_tag_recovery("p.txt", "ABCD", 0x1234, None, None);
        let msg = err.to_string();
        assert!(
            msg.contains("Current file tag: [content-tag:1234]"),
            "{msg}"
        );
        assert!(!msg.contains("Closest match"), "{msg}");
    }

    #[test]
    fn stale_tag_recovery_points_to_owner_file_when_tag_from_other_file() {
        // T3 归属检测：expect 命中另一个路径的登记 → 追加 Ownership hint。
        // 用独立 tag 值，避免与同进程其他测试/fixture 的登记互扰。
        let tag = 0x7E5A_0001;
        crate::read_tag_registry::record("/tmp/owner/other.txt", tag);
        let expect = format!("{tag:04X}");
        let err = stale_tag_recovery("p.txt", &expect, 0x1234, None, None);
        let msg = err.to_string();
        assert!(
            msg.contains(&format!(
                "Ownership hint: tag [content-tag:{expect}] belongs to /tmp/owner/other.txt"
            )),
            "{msg}"
        );
        assert!(
            msg.contains("Re-read p.txt and use the tag from ITS tail"),
            "{msg}"
        );
    }

    #[test]
    fn stale_tag_recovery_omits_hint_for_same_path_or_unknown() {
        // 同路径命中：就是普通同文件过期读，不追加归属提示。
        let same = 0x7E5A_0002;
        crate::read_tag_registry::record("/tmp/owner/same.txt", same);
        let err = stale_tag_recovery(
            "/tmp/owner/same.txt",
            &format!("{same:04X}"),
            0x9999,
            None,
            None,
        );
        assert!(!err.to_string().contains("Ownership hint"));
        // 未登记的 tag：不追加。
        let err = stale_tag_recovery("p.txt", "DEAD", 0x1234, None, None);
        assert!(!err.to_string().contains("Ownership hint"));
    }

    #[test]
    fn stale_tag_recovery_reports_no_close_match() {
        // old_string 与文件各行完全不像：给「无近似命中」指引而不是空窗口。
        let content = "11111\n22222\n33333\n";
        let err = stale_tag_recovery(
            "n.txt",
            "0001",
            0x0001,
            Some("Zzzz qqqq wwww"),
            Some(content),
        );
        let msg = err.to_string();
        assert!(msg.contains("none within line-level similarity"), "{msg}");
    }

    #[test]
    fn file_not_found_text_is_locked() {
        let err = file_not_found("gone.txt");
        assert_eq!(err.to_string(), "[not_found] File not found: gone.txt");
    }

    #[test]
    fn occurrence_lines_finds_multiline_needle() {
        let content = "a\nBEGIN\nbody\nEND\nb\nBEGIN\nbody2\nEND\nc\n";
        let (lines, total) = occurrence_lines(content, "BEGIN\nbody", 5);
        assert_eq!(lines, vec![2, 6]);
        assert_eq!(total, 2);
    }

    #[test]
    fn lcs_ratio_bounds() {
        assert_eq!(lcs_ratio("abc", "abc"), 1.0);
        assert_eq!(lcs_ratio("abc", "xyz"), 0.0);
        assert!(lcs_ratio("fn main() {", "fn main() {}") > 0.9);
    }
}
