//! Tool-output byte budget shared by read-side tools (RFC batch8 S6).
//!
//! omp 给所有出参一个硬预算，防止一次工具调用把上下文灌满。这里取最小
//! 落地：`read_file` / `grep_tool` / `ls` 的最终输出统一过
//! [`truncate_utf8_safe_lines`]——按整行保留、UTF-8 字符边界安全、超预算
//! 追加固定尾标 [`CLIPPED_MARKER`]。这是工具层预算：agent 层的
//! `truncate::truncate_output` 通用上限（含 read_file 豁免）语义不变，
//! 两层各司其职。
//!
//! 设计约束：
//! - 按行截断：只在行边界丢内容，保证行号/上下文可读。
//! - UTF-8 边界安全：单行超预算时按字节预算回退到最近字符边界（中文、
//!   emoji 等 2–4 字节字符不会被切出半个），永不产生 U+FFFD。
//! - 固定尾标：`[Preview clipped]` 前缀恒定，消费方（模型/测试）可靠识别；
//!   后附 kept/total 行数与预算字节数。

/// 默认出参预算：12 KiB。
pub const DEFAULT_OUTPUT_BUDGET: usize = 12 * 1024;

/// 固定尾标前缀。
pub const CLIPPED_MARKER: &str = "[Preview clipped]";

/// 用默认预算（12 KiB）截断。
#[must_use]
pub fn truncate_utf8_safe_lines(body: &str) -> String {
    truncate_utf8_safe_lines_with(body, DEFAULT_OUTPUT_BUDGET)
}

/// 把 `body` 截到 `budget` 字节内：按整行保留（行 + 换行计 1 字节），
/// 超预算处停止并追加尾标。首行单独超预算时按字符边界截断该行。
/// CRLF 行尾按 `str::lines` 语义归一为 `\n`（body 本来就是合法 UTF-8，
/// 行内容不会出现半个字符；只有手工切字节才需要边界回退）。
#[must_use]
pub fn truncate_utf8_safe_lines_with(body: &str, budget: usize) -> String {
    if body.len() <= budget {
        return body.to_string();
    }
    let total_lines = body.lines().count();
    let mut kept = 0usize;
    let mut used = 0usize;
    for line in body.lines() {
        let add = line.len() + 1; // 行内容 + 换行
        if used + add > budget {
            break;
        }
        used += add;
        kept += 1;
    }

    // 首行单独超预算时按字符边界截断展示部分行——统计上计为已展示 1 行
    // （部分行也给了模型可读内容，报 0 会误导）。
    let (head, shown) = if kept == 0 {
        (
            cut_at_char_boundary(body, budget.saturating_sub(1)).to_string(),
            1usize,
        )
    } else {
        (body.lines().take(kept).collect::<Vec<_>>().join("\n"), kept)
    };

    format!(
        "{head}\n{CLIPPED_MARKER} {shown} of {total_lines} lines shown (output budget {budget} bytes)."
    )
}

/// 返回 `s` 前 `max_bytes` 字节内最近的 UTF-8 字符边界截断。
fn cut_at_char_boundary(s: &str, max_bytes: usize) -> &str {
    if max_bytes >= s.len() {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_body_passes_through_unchanged() {
        let body = "alpha\nbeta\ngamma\n";
        assert_eq!(truncate_utf8_safe_lines(body), body);
    }

    #[test]
    fn clips_on_line_boundary_under_default_budget() {
        // ~40 B × 500 行 = ~20 KiB > 12 KiB → 截断在整行边界。
        let line = "x".repeat(39); // 40 字节含换行
        let body = vec![line.as_str(); 500].join("\n");
        let out = truncate_utf8_safe_lines(&body);
        assert!(out.contains(CLIPPED_MARKER), "tail marker missing: {out}");
        // 保留的都是完整行（40 B/行）：40×307=12280 ≤ 12288 < 40×308。
        let kept_lines = out.lines().count() - 1; // 去掉尾标行
        assert_eq!(kept_lines, 307, "kept lines must be whole");
        assert!(out.ends_with(&format!(
            "{CLIPPED_MARKER} 307 of 500 lines shown (output budget 12288 bytes)."
        )));
    }

    #[test]
    fn chinese_multibyte_cut_is_char_boundary_safe() {
        // 单行中文超预算：预算切点落在 3 字节汉字中间 → 回退到边界，
        // 绝不切出半个字（不会出现 U+FFFD）。
        let body: String = "甲乙丙丁".repeat(2048); // 8 KiB 汉字
        let out = truncate_utf8_safe_lines_with(&body, 1000);
        assert!(out.contains(CLIPPED_MARKER), "{out}");
        let head = out
            .split(CLIPPED_MARKER)
            .next()
            .unwrap_or("")
            .strip_suffix('\n')
            .unwrap_or("");
        assert_eq!(head.len(), 999, "999 = 1000-1 回退到边界");
        // 999 % 3 == 0 → 恰好 333 个完整汉字；第 333 个（0-based 332）在
        // 甲乙丙丁周期内落回 '甲'（332 % 4 == 0）。
        assert_eq!(head.chars().filter(|c| *c == '甲').count(), 84);
        assert_eq!(head.chars().last().unwrap_or_default(), '甲');
        assert!(!head.contains('\u{FFFD}'));
    }

    #[test]
    fn emoji_cut_skips_full_surrogate_pair() {
        // emoji 4 字节：预算切点落在字符内部 → 回退到边界，emoji 完整。
        let body: String = "😀".repeat(100); // 400 B
        let out = truncate_utf8_safe_lines_with(&body, 10);
        let head = out
            .split(CLIPPED_MARKER)
            .next()
            .unwrap_or("")
            .strip_suffix('\n')
            .unwrap_or("");
        // 9 字节 = 2 个完整 emoji + 1 字节 → 回退到 8 字节 = 2 个 emoji。
        assert_eq!(head, "😀😀");
    }

    #[test]
    fn first_line_huge_keeps_partial_line_and_reports_one_line() {
        let first = "a".repeat(20_000);
        let body = format!("{first}\nsecond line\n");
        let out = truncate_utf8_safe_lines(&body);
        assert!(out.contains(CLIPPED_MARKER), "{out}");
        assert!(out.contains("1 of 2 lines shown"), "{out}");
        // 截断后的首行长度 = 预算内边界（12288-1 = 12287 个 'a'）。
        let head_len = out.split(CLIPPED_MARKER).next().unwrap_or("").len() - 1; // 减换行
        assert_eq!(head_len, 12287);
    }

    #[test]
    fn crlf_lines_normalized_when_clipped() {
        // 预算内的 body 原样直通（不改写 CRLF）；只有截断路径才按
        // str::lines 归一为 \n。预算 4 B：a(2)+b(2) 保留，c 丢弃。
        let body = "a\r\nb\r\nc\r\n";
        let out = truncate_utf8_safe_lines_with(body, 4);
        assert!(out.starts_with("a\nb\n"), "{out}");
        assert!(out.contains("2 of 3 lines shown"), "{out}");
    }
}
