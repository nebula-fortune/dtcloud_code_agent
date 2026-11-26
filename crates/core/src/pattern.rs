//! Agent 生成模式的降级编译链（RFC batch10 S2，照抄 omp engine.rs 思想）。
//!
//! 模型写的"正则"经常是坏正则：把 `${x}` 的花括号当量词、括号不平衡、
//! 半截 pattern。严格编译直接报错会打断任务；降级链逐级放宽，**除字面量
//! 兜底仍编译失败外永不报错**（而 `regex::escape` 不会失败 → 实际永不报错）：
//!
//! 1. 原样编译；
//! 2. 转义不构成量词的花括号（`${x}` → 字面量；保留 `\p{..}`/`\x{..}` 与
//!    `{2,3}` 量词）；
//! 3. regex 不认但 PCRE2 认的语法（lookaround/反向引用等）交给 PCRE2
//!    引擎——原始 pattern 直接尝试（PCRE2 自把不成量词的 `{` 按字面量
//!    处理），degraded = "pcre2"，调用方据此选 PCRE2 matcher；
//! 4. 括号不平衡时转义裸括号重试；
//! 5. `regex::escape` 字面量兜底。
//!
//! 返回**最终编译成功**的 pattern 字符串（调用方用它构建 matcher），并在
//! 降级时说明降到了哪一级，便于调用方在结果里提示模型。

use regex::Regex;

/// 降级链的最终产物：编译成功的 pattern + 实际生效的级别。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledPattern {
    /// 编译成功的最终 pattern。
    pub pattern: String,
    /// 降级说明（None = 原样编译成功）。
    pub degraded: Option<&'static str>,
}

/// 按降级链编译 `pattern`。永不失败（字面量兜底保证）。
#[must_use]
pub fn compile_search_pattern(pattern: &str) -> CompiledPattern {
    if Regex::new(pattern).is_ok() {
        return CompiledPattern {
            pattern: pattern.to_string(),
            degraded: None,
        };
    }

    let braced = sanitize_braces(pattern);
    if !braced.is_empty() && Regex::new(&braced).is_ok() {
        return CompiledPattern {
            pattern: braced,
            degraded: Some("brace-escape"),
        };
    }

    // 第 3 级（RFC batch10 D3 后补切片）：regex 引擎不认、但 PCRE2 认的
    // 语法（lookaround、反向引用、possessive 量词等）。用原始 pattern 试
    // PCRE2——第 2 级的花括号转义产物只服务 regex 引擎，而 PCRE2 自身把
    // 不成量词的 `{` 按字面量处理，原样即可编译。判定即真实编译一次，
    // matcher 侧（tool-builtin PatternMatcher）按 degraded 标注重建实例。
    if pcre2::bytes::Regex::new(pattern).is_ok() {
        return CompiledPattern {
            pattern: pattern.to_string(),
            degraded: Some("pcre2"),
        };
    }

    let parens = escape_unbalanced_parens(pattern);
    if !parens.is_empty() && Regex::new(&parens).is_ok() {
        return CompiledPattern {
            pattern: parens,
            degraded: Some("paren-escape"),
        };
    }

    CompiledPattern {
        pattern: regex::escape(pattern),
        degraded: Some("literal"),
    }
}

/// 转义不构成量词/字符类转义的花括号。保留：
/// - 已转义的 `\{`/`\}`；
/// - `\p{..}`/`\P{..}`/`\x{..}`（上一段是 `\p`/`\P`/`\x`）；
/// - 量词 `{2}`/`{2,}`/`{2,10}`（整个 span 原样保留）。
///
/// 其余 `{`/`}` 转义为 `\{`/`\}`（`${x}` → 字面量）。
fn sanitize_braces(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut i = 0usize;
    // 打开且待配对的花括号深度（\p{ / \x{ 会压栈）。
    let mut open_kept: usize = 0;

    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            // 转义段原样照抄两个字符。
            out.push('\\');
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '{' {
            // 量词 lookahead：{digits(,digits?)?} 整段原样保留。
            if let Some(end) = quantifier_span(&chars[i..]) {
                out.extend(&chars[i..=end]);
                i = end + 1;
                continue;
            }
            // \p{ \P{ \x{（前两个字符是 \p/\P/\x）。
            let class_escape =
                i >= 2 && chars[i - 2] == '\\' && matches!(chars[i - 1], 'p' | 'P' | 'x');
            if class_escape {
                out.push('{');
                open_kept += 1;
                i += 1;
                continue;
            }
            out.push_str("\\{");
            i += 1;
            continue;
        }
        if c == '}' {
            if open_kept > 0 {
                open_kept -= 1;
                out.push('}');
            } else {
                out.push_str("\\}");
            }
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// `chars` 以 `{` 开头时，判断是否为 `{n}`/`{n,}`/`{n,m}` 量词；
/// 是则返回闭括号下标（相对切片），否则 None。
fn quantifier_span(chars: &[char]) -> Option<usize> {
    let mut j = 1usize;
    let mut digits = 0usize;
    while j < chars.len() && chars[j].is_ascii_digit() {
        j += 1;
        digits += 1;
    }
    if digits == 0 {
        return None;
    }
    if j < chars.len() && chars[j] == ',' {
        j += 1;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
    }
    if j < chars.len() && chars[j] == '}' {
        Some(j)
    } else {
        None
    }
}

/// 括号不平衡时转义全部裸括号（omp engine 第四级）。已转义的 `\(` 保持。
fn escape_unbalanced_parens(pattern: &str) -> String {
    let mut open = 0usize;
    let mut close = 0usize;
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        match chars[i] {
            '(' => open += 1,
            ')' => close += 1,
            _ => {}
        }
        i += 1;
    }
    if open == close {
        // 平衡：本档不适用（返回原文，由字面量兜底处理其它错误）。
        return String::new();
    }
    let mut out = String::with_capacity(pattern.len() + 4);
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            out.push('\\');
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '(' || c == ')' {
            out.push('\\');
        }
        out.push(c);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(pattern: &str) -> CompiledPattern {
        compile_search_pattern(pattern)
    }

    #[test]
    fn valid_pattern_passes_through_untouched() {
        let c = compile(r"fn\s+\w+\(");
        assert_eq!(c.pattern, r"fn\s+\w+\(");
        assert_eq!(c.degraded, None);
    }

    #[test]
    fn brace_degrade_escapes_non_quantifier_braces() {
        // `${x}`：`$` 保持锚语义（omp 同款——逐行扫描下 $ = 行尾；模型要字面
        // 量 $ 应显式转义 \$，见下一个用例），不构成量词的花括号被转义。
        let c = compile("${x}");
        assert_eq!(c.pattern, "$\\{x\\}");
        assert_eq!(c.degraded, Some("brace-escape"));

        // 显式转义的 shell 变量引用（常见 agent 写法）原样通过。
        let c = compile("env\\$\\{HOME\\}");
        assert_eq!(c.pattern, "env\\$\\{HOME\\}");
        assert_eq!(c.degraded, None, "转义过的花括号本来就能编译");
    }

    #[test]
    fn quantifier_and_class_braces_are_preserved() {
        // 量词与 \p/\x 花括号不能被转义（转义了反而编译失败或语义丢失）。
        let c = compile("a{2,3}");
        assert_eq!(c.pattern, "a{2,3}");
        assert_eq!(c.degraded, None);

        let c = compile(r"\p{L}{2}");
        assert_eq!(c.pattern, r"\p{L}{2}");
        assert_eq!(c.degraded, None);
    }

    #[test]
    fn broken_quantifier_braces_get_escaped() {
        // `value{2` 不是完整量词 → 档2 转义后按字面量花括号匹配。
        let c = compile("value{2");
        assert_eq!(c.pattern, "value\\{2");
        assert_eq!(c.degraded, Some("brace-escape"));
    }

    #[test]
    fn unbalanced_parens_fall_to_paren_escape() {
        // `fn(` 括号不平衡 → 档4 转义裸括号。
        let c = compile("fn(");
        assert_eq!(c.pattern, "fn\\(");
        assert_eq!(c.degraded, Some("paren-escape"));
    }

    #[test]
    fn impossible_pattern_falls_to_literal() {
        // 转义括号也不合法（裸 `*` 开头）→ 字面量兜底，永不报错。
        let c = compile("*not a regex(");
        assert_eq!(c.pattern, regex::escape("*not a regex("));
        assert_eq!(c.degraded, Some("literal"));
        // 兜底结果必然可编译。
        assert!(Regex::new(&c.pattern).is_ok());
    }

    #[test]
    fn literal_fallback_matches_verbatim_text() {
        let c = compile("use std::fs::{self, File};");
        let re = Regex::new(&c.pattern).unwrap();
        assert!(re.is_match("use std::fs::{self, File};"));
    }

    #[test]
    fn pcre2_level_rescues_lookaround_and_backreference() {
        // regex 引擎不支持 lookaround/反向引用；无花括号可修（第 2 级产物
        // 原样再失败），第 3 级 PCRE2 原样编译成功。
        let c = compile("foo(?=bar)");
        assert_eq!(c.pattern, "foo(?=bar)");
        assert_eq!(c.degraded, Some("pcre2"));

        let c = compile(r"(a)\1");
        assert_eq!(c.degraded, Some("pcre2"));
    }

    #[test]
    fn pcre2_level_tries_original_pattern() {
        // 坏花括号 + lookahead：第 2 级产物 regex 仍不认，第 3 级用**原始**
        // pattern 过 PCRE2（PCRE2 把不成量词的 `{` 当字面量）。
        let c = compile("${x}(?=y)");
        assert_eq!(c.pattern, "${x}(?=y)");
        assert_eq!(c.degraded, Some("pcre2"));
    }

    #[test]
    fn pattern_invalid_in_both_engines_keeps_falling() {
        // 两引擎都不认（裸 `*` 开头）→ 继续走第 4/5 级，S2 行为不变。
        let c = compile("*foo(?=bar)");
        assert_eq!(c.degraded, Some("literal"));
    }
}
