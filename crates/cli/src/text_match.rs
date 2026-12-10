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

/// 路径模糊匹配打分（供 TUI 文件侧栏与 WebUI 文件搜索共用）。
///
/// `query` 必须是**已小写**的查询串。ASCII 路径走无分配快路径，避免每键
/// 为全仓每个路径 `to_lowercase()`；非 ASCII 路径回退整体转小写。
///
/// 打分语义：子串命中按命中偏移（basename 命中不加罚），子序列命中在偏移
/// 基础上加 200 罚分——越小越靠前。
#[must_use]
pub fn fuzzy_path_score(path: &str, query: &str) -> Option<usize> {
    if path.is_ascii() {
        return fuzzy_path_score_ascii(path, query);
    }
    fuzzy_path_score_lowercased(&path.to_lowercase(), query)
}

fn fuzzy_path_score_ascii(path: &str, query: &str) -> Option<usize> {
    if let Some(index) = find_ignore_ascii_case(path, query) {
        let basename = path.rsplit('/').next().unwrap_or(path);
        return Some(
            index
                + if find_ignore_ascii_case(basename, query).is_some() {
                    0
                } else {
                    100
                },
        );
    }
    Some(200 + subsequence_gaps_ignore_ascii_case(path, query)?)
}

fn fuzzy_path_score_lowercased(path: &str, query: &str) -> Option<usize> {
    if let Some(index) = path.find(query) {
        let basename = path.rsplit('/').next().unwrap_or(path);
        return Some(index + if basename.contains(query) { 0 } else { 100 });
    }
    Some(200 + subsequence_gaps_lowercased(path, query)?)
}

/// 非 ASCII 路径的子序列间隙总和（路径与 query 都已小写）。
fn subsequence_gaps_lowercased(path: &str, query: &str) -> Option<usize> {
    let mut cursor = 0usize;
    let mut gaps = 0usize;
    for needle in query.chars() {
        let offset = path[cursor..].find(needle)?;
        gaps += offset;
        cursor += offset + needle.len_utf8();
    }
    Some(gaps)
}

#[cfg(test)]
mod tests {
    use super::{find_ignore_ascii_case, fuzzy_path_score, subsequence_gaps_ignore_ascii_case};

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

    // ── fuzzy_path_score（TUI 侧栏与 WebUI 搜索共用）──

    #[test]
    fn fuzzy_path_score_is_ascii_case_insensitive() {
        assert_eq!(
            fuzzy_path_score("Src/Main.RS", "main"),
            fuzzy_path_score("src/main.rs", "main")
        );
        assert_eq!(
            fuzzy_path_score("Src/Main.RS", "smr"),
            fuzzy_path_score("src/main.rs", "smr")
        );
        // 非 ASCII 路径保留整体转小写的回退语义。
        assert_eq!(
            fuzzy_path_score("文档/Src/Main.RS", "main"),
            fuzzy_path_score("文档/src/main.rs", "main")
        );
    }

    #[test]
    fn fuzzy_path_score_prefers_basename_and_exact_substring() {
        // basename 命中（无 100 罚分）优于只在目录段命中。
        let basename_hit = fuzzy_path_score("src/main.rs", "main").unwrap();
        let dir_hit = fuzzy_path_score("main/src/lib.rs", "main").expect("dir hit");
        assert!(
            basename_hit < dir_hit,
            "basename hit {basename_hit} should beat dir hit {dir_hit}"
        );
        // 非匹配返回 None。
        assert_eq!(fuzzy_path_score("src/lib.rs", "zzz"), None);
    }
}
