//! 大小写不敏感的路径匹配原语。
//!
//! 调用方先把 query 转成小写，路径保持原样；ASCII 路径走逐字节快路径，
//! 避免每次按键为仓库里每个路径 `to_lowercase()` 分配一个 String。
//! 非 ASCII 路径仍回退到原有「整体转小写再匹配」的语义。

/// ASCII 大小写不敏感子串查找。`haystack` 必须是 ASCII，`needle` 必须已是
/// 小写；返回字节偏移，与 `haystack.to_lowercase().find(needle)` 等价。
pub fn find_ignore_ascii_case(haystack: &str, needle: &str) -> Option<usize> {
    debug_assert!(
        haystack.is_ascii(),
        "find_ignore_ascii_case 需要 ASCII 路径"
    );
    if needle.is_empty() {
        return Some(0);
    }
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&start| {
        hay[start..start + needle.len()]
            .iter()
            .zip(needle)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

/// ASCII 子序列匹配（模糊搜索），返回各字符命中位置之间的字节间隙总和。
/// 语义与对已小写路径逐字符 `find` 后累加 offset 的旧实现一致。
pub fn subsequence_gaps_ignore_ascii_case(haystack: &str, needle: &str) -> Option<usize> {
    debug_assert!(haystack.is_ascii(), "subsequence_gaps 需要 ASCII 路径");
    let hay = haystack.as_bytes();
    let mut cursor = 0usize;
    let mut gaps = 0usize;
    for &n in needle.as_bytes() {
        let found = hay[cursor..]
            .iter()
            .position(|b| b.eq_ignore_ascii_case(&n))?;
        gaps += found;
        cursor += found + 1;
    }
    Some(gaps)
}

#[cfg(test)]
mod tests {
    use super::{find_ignore_ascii_case, subsequence_gaps_ignore_ascii_case};

    #[test]
    fn find_matches_ascii_case_insensitively() {
        assert_eq!(find_ignore_ascii_case("Src/Main.RS", "main.rs"), Some(4));
        assert_eq!(find_ignore_ascii_case("src/main.rs", "main.rs"), Some(4));
        assert_eq!(find_ignore_ascii_case("src/lib.rs", "main"), None);
        assert_eq!(find_ignore_ascii_case("abc", ""), Some(0));
        assert_eq!(find_ignore_ascii_case("", "a"), None);
    }

    #[test]
    fn subsequence_gaps_match_lowercased_offsets() {
        // "SRC/Main.RS" 小写后 s(0) m(4) r(9)：间隙 0 + 3 + 4 = 7。
        assert_eq!(
            subsequence_gaps_ignore_ascii_case("SRC/Main.RS", "smr"),
            Some(7)
        );
        assert_eq!(
            subsequence_gaps_ignore_ascii_case("src/main.rs", "smr"),
            Some(7)
        );
        assert_eq!(
            subsequence_gaps_ignore_ascii_case("src/main.rs", ""),
            Some(0)
        );
        assert_eq!(subsequence_gaps_ignore_ascii_case("abc", "abd"), None);
    }
}
