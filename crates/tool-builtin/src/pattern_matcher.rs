//! 降级链产物 → 字节级 matcher（PCRE2 第三级接线，RFC batch10 D3 后补切片）。
//!
//! grep-matcher 的 `Matcher` trait 带泛型默认方法（非 dyn 安全），而两个消费
//! 方（grep_tool / service_ready）只用 `is_match`——用枚举而不是给
//! `pcre2::bytes::Regex` 写 trait 适配器，按链条的 degraded 标注选引擎，
//! 接线面最小。

use dtcloud_code_core::error::CoreError;
use grep_matcher::Matcher as _;
use grep_regex::RegexMatcher;

/// 按降级链结果选引擎的字节级 matcher。
pub enum PatternMatcher {
    /// regex 引擎（链条 1/2/4/5 级产物；pattern 已保证可编译）。
    Regex(RegexMatcher),
    /// PCRE2 引擎（链条第 3 级产物：regex 不认但 PCRE2 认的语法）。
    Pcre2(pcre2::bytes::Regex),
}

impl PatternMatcher {
    /// 走降级链编译并构建对应引擎的 matcher。除资源错误外不失败：regex
    /// 侧由字面量兜底保证可编译，pcre2 侧由链条第 3 级的可编译性判定
    /// 保证（此处重建只为拿到 matcher 实例）。
    pub fn compile(pattern: &str) -> Result<PatternMatcher, CoreError> {
        let compiled = dtcloud_code_core::pattern::compile_search_pattern(pattern);
        if compiled.degraded == Some("pcre2") {
            return pcre2::bytes::Regex::new(&compiled.pattern)
                .map(PatternMatcher::Pcre2)
                .map_err(|e| CoreError::ToolError(format!("invalid pattern: {e}")));
        }
        grep_regex::RegexMatcherBuilder::new()
            .build(&compiled.pattern)
            .map(PatternMatcher::Regex)
            .map_err(|e| CoreError::ToolError(format!("invalid pattern: {e}")))
    }

    /// 字节级匹配。引擎层错误按"不匹配"处理（与 S2 的 unwrap_or(false) 同语义）。
    pub fn is_match(&self, haystack: &[u8]) -> bool {
        match self {
            PatternMatcher::Regex(m) => m.is_match(haystack).unwrap_or(false),
            PatternMatcher::Pcre2(r) => r.is_match(haystack).unwrap_or(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcre2_degraded_pattern_routes_to_pcre2_engine() {
        let m = PatternMatcher::compile("foo(?=bar)").unwrap();
        assert!(matches!(m, PatternMatcher::Pcre2(_)));
        assert!(m.is_match(b"xxfoobar"));
        assert!(!m.is_match(b"xxbarfoo"));
    }

    #[test]
    fn plain_pattern_routes_to_regex_engine() {
        let m = PatternMatcher::compile(r"fn\s+\w+\(").unwrap();
        assert!(matches!(m, PatternMatcher::Regex(_)));
        assert!(m.is_match(b"call fn main("));
    }

    #[test]
    fn brace_degrade_still_routes_to_regex_engine() {
        // 破碎量词走第 2 级（仍 regex 引擎）；`$` 锚语义保持（omp 同款），
        // 故不用 ${x} 做可匹配断言。
        let m = PatternMatcher::compile("value{2").unwrap();
        assert!(matches!(m, PatternMatcher::Regex(_)));
        assert!(m.is_match(b"a value{2 b"));
    }
}
