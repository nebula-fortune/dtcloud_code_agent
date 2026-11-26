//! ast-grep-core 与本仓五种语言 grammar 的桥接（batch10 S4）。
//!
//! ast-grep-core 0.39.9 只带引擎不带语言（D2 拍板版本，依赖 tree-sitter
//! 0.25 的最后一代）：`Language`/`LanguageExt` 由我们按 `ast::Lang` 实装，
//! grammar 与 `ast.rs` 同源（同代 tree-sitter 0.25，不引入第二份解析栈）。
//!
//! 元变量机制：pattern 里的 `$A` 先经 `pre_process_pattern` 换成 expando
//! 字符再 parse——Rust/Python/Go 的标识符不接受 `$`，用 `_`（`$$$` 多变量
//! → `___` 同为合法标识符）；JS/TS 家族 `$` 本身就是合法标识符字符。
//! `extract_meta_var` 在匹配时按 expando 识别元变量，两侧字符必须一致。

use ast_grep_core::matcher::PatternBuilder;
use ast_grep_core::tree_sitter::{LanguageExt, StrDoc, TSLanguage};
use ast_grep_core::{Language, Pattern, PatternError};
use std::borrow::Cow;

use crate::ast::Lang;

impl LanguageExt for Lang {
    fn get_ts_language(&self) -> TSLanguage {
        self.language_and_query().0
    }
}

impl Language for Lang {
    fn pre_process_pattern<'q>(&self, query: &'q str) -> Cow<'q, str> {
        match self {
            Lang::Rust | Lang::Python | Lang::Go => Cow::Owned(query.replace('$', "_")),
            _ => Cow::Borrowed(query),
        }
    }

    fn expando_char(&self) -> char {
        match self {
            Lang::Rust | Lang::Python | Lang::Go => '_',
            _ => '$',
        }
    }

    fn kind_to_id(&self, kind: &str) -> u16 {
        self.get_ts_language().id_for_node_kind(kind, true)
    }

    fn field_to_id(&self, field: &str) -> Option<u16> {
        self.get_ts_language()
            .field_id_for_name(field)
            .map(|f| f.get())
    }

    fn build_pattern(&self, builder: &PatternBuilder) -> Result<Pattern, PatternError> {
        builder.build(|src| StrDoc::try_new(src, *self))
    }
}

/// 编译 ast-grep pattern：显式 `try_new`，不走会 panic 的 `Pattern::new`。
pub(crate) fn compile_pattern(lang: Lang, pattern: &str) -> Result<Pattern, String> {
    Pattern::try_new(pattern, lang).map_err(|e| e.to_string())
}

/// 语法错误检测：tree-sitter 容错解析产生 ERROR/MISSING 节点即视为有错。
///
/// S4 硬性要求（RFC）：源文件与改写结果都必须无语法错误才允许输出；
/// 改写产物的 re-parse 校验在 `ast_edit` 的写盘前强制执行。
pub(crate) fn parse_has_errors(lang: Lang, src: &str) -> bool {
    let (ts, _) = lang.language_and_query();
    let mut parser = tree_sitter::Parser::new();
    if parser.set_language(&ts).is_err() {
        return true;
    }
    parser
        .parse(src, None)
        .map(|tree| tree.root_node().has_error())
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_pattern_with_meta_var_matches() {
        // 关键回归：Rust 语句级 pattern（顶层非 item）经 ERROR 包裹下降
        // + expando 替换后仍能命中目标节点并提取元变量。
        let lang = Lang::Rust;
        let pattern = compile_pattern(lang, "$A.unwrap()").expect("pattern compiles");
        let grep = lang.ast_grep("fn f() { v.unwrap(); }");
        let hits: Vec<_> = grep.root().find_all(&pattern).collect();
        assert_eq!(hits.len(), 1, "方法调用应命中一次");
        let env = hits[0].get_env();
        let a = env.get_match("A").expect("capture A");
        assert_eq!(a.text(), "v");
    }

    #[test]
    fn python_pattern_with_meta_var_matches() {
        let lang = Lang::Python;
        let pattern = compile_pattern(lang, "print($A)").expect("pattern compiles");
        let grep = lang.ast_grep("print(42)\nprint('hi')\n");
        let hits: Vec<_> = grep.root().find_all(&pattern).collect();
        assert_eq!(hits.len(), 2, "print 调用应命中两次");
    }

    #[test]
    fn go_pattern_with_meta_var_matches() {
        let lang = Lang::Go;
        // Go 顶层裸表达式会被 ERROR 包裹且形状不稳定（可能不下降）；
        // 多顶层项会报 MultipleNodes。单条函数声明是稳定形态。
        let pattern =
            compile_pattern(lang, "func $NAME() { fmt.Println($A) }").expect("pattern compiles");
        let grep = lang.ast_grep("package main\nfunc f() { fmt.Println(1) }\n");
        let hits: Vec<_> = grep.root().find_all(&pattern).collect();
        assert_eq!(hits.len(), 1, "函数声明应命中一次");
        let env = hits[0].get_env();
        assert_eq!(env.get_match("A").expect("capture A").text(), "1");
    }

    #[test]
    fn rust_statement_pattern_via_error_recovery() {
        // Rust 语句级 pattern（let 非 item）靠 ERROR 单子节点下降命中。
        let lang = Lang::Rust;
        let pattern = compile_pattern(lang, "let $A = $B").expect("pattern compiles");
        let grep = lang.ast_grep("fn f() { let x = 1; }");
        let hits: Vec<_> = grep.root().find_all(&pattern).collect();
        assert_eq!(hits.len(), 1, "let 声明应命中一次");
        assert_eq!(hits[0].get_env().get_match("A").unwrap().text(), "x");
    }

    #[test]
    fn error_recovered_pattern_compiles_leniently() {
        // ast-grep pattern 语法非法时经 ERROR 恢复仍能编译（多节点列表
        // pattern），真正编译失败极罕见——“invalid pattern”防御路径只
        // 给真正的 PatternError 留位。
        let pattern = compile_pattern(Lang::Rust, "fn $$$A((");
        assert!(pattern.is_ok(), "{pattern:?}");
    }

    #[test]
    fn parse_error_detection() {
        assert!(!parse_has_errors(Lang::Rust, "fn ok() {}"));
        assert!(parse_has_errors(Lang::Rust, "fn broken( {"));
        assert!(parse_has_errors(Lang::Python, "def f(:\n"));
    }
}
