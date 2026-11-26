//! codegraph 共享 tree-sitter AST 层（Batch 3 C1）。
//!
//! 语言枚举、grammar 注册与 TAGS_QUERY 缓存从 repo_map 下沉至此；
//! `definitions()` 给 list_symbols/read_symbol 提供精确符号定义（name +
//! 分类 + 行号 + 字节范围），`identifier_lines()` 给 find_references 及
//! trace/blast_radius 系列提供**标识符级**引用匹配——只命中真正的标识符
//! 节点，注释与字符串字面量中的同名词不再误报（regex 时代的主要精度问题）。
//!
//! 无 grammar 的语言（java/c/cpp 等）由各调用方回落既有 regex 路径。

use std::path::Path;
use streaming_iterator::StreamingIterator;

/// tree-sitter 支持的语言（有 grammar + TAGS_QUERY）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Lang {
    Rust,
    Python,
    Javascript,
    Typescript,
    Tsx,
    Go,
}

/// 按扩展名识别语言；无 grammar 返回 None。
pub fn lang_for_path(path: &Path) -> Option<Lang> {
    let ext = path.extension()?.to_str()?;
    lang_for_ext(ext)
}

/// 按扩展名字符串识别语言。
pub fn lang_for_ext(ext: &str) -> Option<Lang> {
    Some(match ext {
        "rs" => Lang::Rust,
        "py" => Lang::Python,
        "js" | "mjs" | "cjs" | "jsx" => Lang::Javascript,
        "ts" => Lang::Typescript,
        "tsx" => Lang::Tsx,
        "go" => Lang::Go,
        _ => return None,
    })
}

impl Lang {
    /// Return the tree-sitter `Language` and the bundled `TAGS_QUERY` source.
    pub fn language_and_query(self) -> (tree_sitter::Language, &'static str) {
        match self {
            Lang::Rust => (
                tree_sitter_rust::LANGUAGE.into(),
                tree_sitter_rust::TAGS_QUERY,
            ),
            Lang::Python => (
                tree_sitter_python::LANGUAGE.into(),
                tree_sitter_python::TAGS_QUERY,
            ),
            Lang::Javascript => (
                tree_sitter_javascript::LANGUAGE.into(),
                tree_sitter_javascript::TAGS_QUERY,
            ),
            Lang::Typescript => (
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
                tree_sitter_typescript::TAGS_QUERY,
            ),
            Lang::Tsx => (
                tree_sitter_typescript::LANGUAGE_TSX.into(),
                tree_sitter_typescript::TAGS_QUERY,
            ),
            Lang::Go => (tree_sitter_go::LANGUAGE.into(), tree_sitter_go::TAGS_QUERY),
        }
    }
}

/// 每语言编译一次的 TAGS_QUERY（`Query: Send + Sync`，静态缓存安全）。
pub fn lang_query(
    lang: Lang,
) -> std::result::Result<&'static tree_sitter::Query, &'static tree_sitter::QueryError> {
    use std::sync::LazyLock;
    use tree_sitter::Query;
    type Q = std::result::Result<Query, tree_sitter::QueryError>;
    fn compile(lang: Lang) -> Q {
        let (language, query_src) = lang.language_and_query();
        Query::new(&language, query_src)
    }
    static Q_RUST: LazyLock<Q> = LazyLock::new(|| compile(Lang::Rust));
    static Q_PYTHON: LazyLock<Q> = LazyLock::new(|| compile(Lang::Python));
    static Q_JAVASCRIPT: LazyLock<Q> = LazyLock::new(|| compile(Lang::Javascript));
    static Q_TYPESCRIPT: LazyLock<Q> = LazyLock::new(|| compile(Lang::Typescript));
    static Q_TSX: LazyLock<Q> = LazyLock::new(|| compile(Lang::Tsx));
    static Q_GO: LazyLock<Q> = LazyLock::new(|| compile(Lang::Go));
    let res: &'static Q = match lang {
        Lang::Rust => &Q_RUST,
        Lang::Python => &Q_PYTHON,
        Lang::Javascript => &Q_JAVASCRIPT,
        Lang::Typescript => &Q_TYPESCRIPT,
        Lang::Tsx => &Q_TSX,
        Lang::Go => &Q_GO,
    };
    res.as_ref()
}

// 解析统一走 parse_cache（RFC batch10 S3）：内容寻址缓存 + 路径双缓冲，
// 原 fn parse 已收敛为 parse_cache::parse_tree。

/// 一个符号定义：来自 TAGS_QUERY 的 `definition.*` capture。
#[derive(Debug, Clone)]
pub struct SymbolDef {
    /// 符号名（identifier 文本）。
    pub name: String,
    /// TAGS 分类后缀（如 "function" / "class" / "struct"）。
    pub kind: String,
    /// 1-based 定义所在行。
    pub line: usize,
    /// 定义名节点的字节范围（供 read_symbol 精确定位）。
    pub start_byte: usize,
    pub end_byte: usize,
}

/// 提取一个源文件的全部符号定义（AST 精确；无 grammar 语言调用方回落 regex）。
pub fn definitions(path: &str, source: &str, lang: Lang) -> Vec<SymbolDef> {
    let query = match lang_query(lang) {
        Ok(q) => q,
        Err(e) => {
            tracing::warn!(error = %e, lang = ?lang, "TAGS_QUERY compile failed");
            return Vec::new();
        }
    };
    let Some(tree) = crate::parse_cache::cached(path, source, lang) else {
        return Vec::new();
    };
    let cap_names: Vec<&str> = query.capture_names().to_vec();
    let name_idx = cap_names.iter().position(|c| *c == "name");

    let mut cursor = tree_sitter::QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), source.as_bytes());
    let mut out = Vec::new();
    while let Some(m) = matches.next() {
        // 在每个 match 内：`name` capture 是标识符文本，`definition.*`
        // capture 给分类（reference.* 的 match 跳过——这里只要定义）。
        let mut name: Option<tree_sitter::Node> = None;
        let mut kind: Option<&str> = None;
        for cap in m.captures {
            let cap_name = cap_names[cap.index as usize];
            if Some(cap.index as usize) == name_idx {
                name = Some(cap.node);
            } else if let Some(suffix) = cap_name.strip_prefix("definition.") {
                // 同一 match 可能带多个 definition.* capture；保留首个。
                if kind.is_none() {
                    kind = Some(suffix);
                }
            }
        }
        let (Some(node), Some(kind)) = (name.as_ref(), kind) else {
            continue;
        };
        let text = &source[node.start_byte()..node.end_byte()];
        if text.is_empty() {
            continue;
        }
        out.push(SymbolDef {
            name: text.to_string(),
            kind: kind.to_string(),
            line: node.start_position().row + 1,
            start_byte: node.start_byte(),
            end_byte: node.end_byte(),
        });
    }
    out
}

/// 标识符节点 kind 集合（跨语言取并集；非标识符的节点不会命中）。
const IDENT_KINDS: &[&str] = &[
    "identifier",
    "field_identifier",
    "type_identifier",
    "property_identifier",
];

/// `identifier_lines`: 标识符级引用匹配——遍历 AST 只收集标识符叶子节点，
/// 注释/字符串字面量中的同名字符串天然不会命中。返回**升序去重的 1-based
/// 行号列表**；调用方按行取上下文。对无 grammar 的场景调用方回落 regex。
pub fn identifier_lines(path: &str, source: &str, name: &str, lang: Lang) -> Vec<usize> {
    let Some(tree) = crate::parse_cache::cached(path, source, lang) else {
        return Vec::new();
    };
    // byte offset → 行号前缀表（O(源长)）。
    let mut line_starts: Vec<usize> = vec![0];
    for (i, b) in source.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(i + 1);
        }
    }
    let byte_line = |byte: usize| -> usize {
        match line_starts.binary_search(&byte) {
            Ok(idx) => idx + 1,
            Err(idx) => idx,
        }
    };

    let mut lines = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if IDENT_KINDS.contains(&node.kind()) {
            if &source[node.start_byte()..node.end_byte()] == name {
                let line = byte_line(node.start_byte());
                if lines.last() != Some(&line) {
                    lines.push(line);
                }
            }
            // 标识符是叶子，无子节点可走。
            continue;
        }
        for i in 0..node.child_count() {
            if let Some(child) = node.child(i) {
                stack.push(child);
            }
        }
    }
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// 函数类定义的范围（供 trace_callers/trace_callees 判定"调用点属于哪个函数"）。
#[derive(Debug, Clone)]
pub struct FnDef {
    pub name: String,
    /// 1-based 起始行。
    pub line_start: usize,
    /// 1-based 结束行（含）。
    pub line_end: usize,
}

/// 各语言"函数类"节点 kind（call graph 语义：可作为调用主体/被调用物）。
fn fn_kinds(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Rust => &["function_item", "function_signature_item"],
        Lang::Python => &["function_definition"],
        Lang::Javascript | Lang::Typescript | Lang::Tsx => &[
            "function_declaration",
            "method_definition",
            "arrow_function",
            "function_expression",
        ],
        Lang::Go => &["function_declaration", "method_declaration"],
    }
}

/// 调用表达式节点 kind：Rust `call_expression`、Python `call`、
/// JS/TS `call_expression`、Go `call_expression`。
fn call_kinds(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Rust => &["call_expression", "macro_invocation"],
        Lang::Python => &["call"],
        Lang::Javascript | Lang::Typescript | Lang::Tsx => &["call_expression", "new_expression"],
        Lang::Go => &["call_expression"],
    }
}

/// 函数名子节点 kind（按语言；找不到则跳过该节点——匿名函数无名字）。
const NAME_KINDS: &[&str] = &["identifier", "field_identifier", "type_identifier"];

/// 提取函数类定义及范围（AST；无 grammar 语言调用方回落 regex）。
pub fn function_defs(path: &str, source: &str, lang: Lang) -> Vec<FnDef> {
    let Some(tree) = crate::parse_cache::cached(path, source, lang) else {
        return Vec::new();
    };
    let kinds = fn_kinds(lang);
    let mut out = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if kinds.contains(&node.kind()) {
            // 名字 = 第一个 identifier 类直接子节点（Rust fn name、
            // python def name、go method 名等都是直接子节点）。
            let name = (0..node.child_count())
                .filter_map(|i| node.child(i))
                .find(|c| NAME_KINDS.contains(&c.kind()))
                .map(|c| source[c.start_byte()..c.end_byte()].to_string());
            if let Some(name) = name {
                out.push(FnDef {
                    name,
                    line_start: node.start_position().row + 1,
                    line_end: node.end_position().row + 1,
                });
                // 函数体内部的嵌套函数也走同一遍历（stack 继续下探）。
            }
        }
        for i in 0..node.child_count() {
            if let Some(child) = node.child(i) {
                stack.push(child);
            }
        }
    }
    out.sort_by_key(|f| f.line_start);
    out
}

/// 调用点：`(被调名, 1-based 行号)`。取调用表达式的函数位标识符
/// （`obj.method()` 取 `method`——与 regex 时代 `name(` 的粒度一致）。
pub fn call_sites(path: &str, source: &str, lang: Lang) -> Vec<(String, usize)> {
    let Some(tree) = crate::parse_cache::cached(path, source, lang) else {
        return Vec::new();
    };
    let kinds = call_kinds(lang);
    let mut out = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if kinds.contains(&node.kind()) {
            // 函数位 = 第一个 identifier 类直接子节点（call_expression 的
            // 第一个子节点是被调表达式：identifier / field_expression /
            // member_expression——后者需再下钻取属性名）。
            let callee = (0..node.child_count())
                .filter_map(|i| node.child(i))
                .find_map(|c| callee_name(source, &c));
            if let Some(name) = callee {
                out.push((name.to_string(), node.start_position().row + 1));
            }
        }
        for i in 0..node.child_count() {
            if let Some(child) = node.child(i) {
                stack.push(child);
            }
        }
    }
    out
}

/// 被调表达式的名字：identifier 直接取；field/member 表达式取属性名。
fn callee_name<'a>(source: &'a str, node: &tree_sitter::Node<'_>) -> Option<&'a str> {
    if IDENT_KINDS.contains(&node.kind()) {
        return Some(&source[node.start_byte()..node.end_byte()]);
    }
    if matches!(node.kind(), "field_expression" | "member_expression") {
        // obj.method()：方法名是 field/property_identifier 子节点（最后一个），
        // 接收者 obj 是 identifier——优先取属性名（与 regex 时代 name( 粒度一致）。
        for i in (0..node.child_count()).rev() {
            if let Some(child) = node.child(i) {
                if matches!(child.kind(), "field_identifier" | "property_identifier") {
                    return Some(&source[child.start_byte()..child.end_byte()]);
                }
            }
        }
    }
    None
}

/// 一次 tree-sitter Query 命中：行号 + 该行片段 + capture 名值对。
#[derive(Debug, Clone)]
pub struct QueryHit {
    /// 1-based 行号（match 首节点所在行）。
    pub line: usize,
    /// 命中节点的行文本（供模型直接看上下文）。
    pub snippet: String,
    /// capture 名 → 文本（同组查询可有多个 capture）。
    pub captures: Vec<(String, String)>,
}

/// 对单文件执行 tree-sitter Query（S-expression pattern）。
/// `query_src` 按 tree-sitter Query 语法书写，例如：
/// `(call_expression function: (identifier) @callee (#eq? @callee "unwrap"))`。
pub fn run_query(
    path: &str,
    source: &str,
    lang: Lang,
    query_src: &str,
) -> std::result::Result<Vec<QueryHit>, String> {
    let language = lang.language_and_query().0;
    let query =
        tree_sitter::Query::new(&language, query_src).map_err(|e| format!("invalid query: {e}"))?;
    Ok(run_compiled_query(path, source, lang, &query))
}

/// 对单文件执行**已编译**的查询（ast_search 每语言编译一次后复用）。
pub fn run_compiled_query(
    path: &str,
    source: &str,
    lang: Lang,
    query: &tree_sitter::Query,
) -> Vec<QueryHit> {
    let Some(tree) = crate::parse_cache::cached(path, source, lang) else {
        return Vec::new();
    };
    let cap_names: Vec<&str> = query.capture_names().to_vec();
    let mut cursor = tree_sitter::QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), source.as_bytes());
    let lines: Vec<&str> = source.lines().collect();
    let mut line_starts: Vec<usize> = vec![0];
    for (i, b) in source.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(i + 1);
        }
    }
    let byte_line = |byte: usize| -> usize {
        match line_starts.binary_search(&byte) {
            Ok(idx) => idx + 1,
            Err(idx) => idx,
        }
    };
    let mut out = Vec::new();
    while let Some(m) = matches.next() {
        let Some(first) = m.captures.first() else {
            continue;
        };
        let line = byte_line(first.node.start_byte());
        let snippet = lines.get(line - 1).copied().unwrap_or("").to_string();
        let mut captures = Vec::new();
        for cap in m.captures {
            let name = cap_names[cap.index as usize].to_string();
            let text = source[cap.node.start_byte()..cap.node.end_byte()].to_string();
            captures.push((name, text));
        }
        out.push(QueryHit {
            line,
            snippet,
            captures,
        });
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;

    const RUST_SRC: &str = r#"// fn fake_in_comment() {}
const S: &str = "fn fake_in_string() {}";

pub fn alpha(x: i32) -> i32 {
    x + 1
}

struct Widget;

impl Widget {
    fn hi(&self) -> i32 { alpha(1) }
}
"#;

    #[test]
    fn definitions_rust_fn_struct() {
        let defs = definitions("test.rs", RUST_SRC, Lang::Rust);
        let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"alpha"), "got: {names:?}");
        assert!(names.contains(&"Widget"), "got: {names:?}");
        assert!(
            !names.contains(&"fake_in_comment"),
            "comment leaked: {names:?}"
        );
        assert!(
            !names.contains(&"fake_in_string"),
            "string leaked: {names:?}"
        );
        let w = defs.iter().find(|d| d.name == "Widget").unwrap();
        assert_eq!(w.line, 8);
    }

    #[test]
    fn identifier_lines_excludes_comments_and_strings() {
        // `alpha` 出现在注释、字符串、真实调用处——只有调用处（1 处）应命中，
        // 加上无（此源码里 def 行是 pub fn alpha —— 标识符节点也算，应命中 def 行）。
        let src = "// alpha in comment\nlet s = \"alpha in string\";\nfn alpha() {}\nfn call() { alpha(); }\n";
        let lines = identifier_lines("test.rs", src, "alpha", Lang::Rust);
        assert_eq!(lines, vec![3, 4], "got: {lines:?}");
        // 部分词不命中。
        let lines2 = identifier_lines("test.rs", src, "alph", Lang::Rust);
        assert!(lines2.is_empty(), "partial word matched: {lines2:?}");
    }

    #[test]
    fn identifier_lines_python() {
        let src = "def alpha():\n    return 1\n\ndef beta():\n    # alpha\n    return alpha()\n";
        let lines = identifier_lines("test.py", src, "alpha", Lang::Python);
        assert_eq!(lines, vec![1, 6], "got: {lines:?}");
    }

    #[test]
    fn function_defs_rust_ranges() {
        let src = "fn a() {
    let x = 1;
}

fn b() {
    a();
}
";
        let defs = function_defs("test.rs", src, Lang::Rust);
        let names: Vec<(&str, usize, usize)> = defs
            .iter()
            .map(|d| (d.name.as_str(), d.line_start, d.line_end))
            .collect();
        assert!(names.contains(&("a", 1, 3)), "got: {names:?}");
        assert!(names.contains(&("b", 5, 7)), "got: {names:?}");
    }

    #[test]
    fn call_sites_rust_and_method_calls() {
        let src = "fn main() {
    helper();
    obj.method();
}
";
        let calls = call_sites("test.rs", src, Lang::Rust);
        let names: Vec<&str> = calls.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains(&"helper"), "got: {names:?}");
        assert!(names.contains(&"method"), "got: {names:?}");
        assert_eq!(calls.len(), 2, "got: {calls:?}");
    }

    #[test]
    fn call_sites_python_excludes_comment_fake() {
        let src = "def main():
    # helper()
    helper()
";
        let calls = call_sites("test.py", src, Lang::Python);
        assert_eq!(calls.len(), 1, "got: {calls:?}");
        assert_eq!(calls[0].0, "helper");
    }

    #[test]
    fn run_query_finds_unwrap_calls() {
        let src = "fn a() { let x = maybe().unwrap(); }
fn b() { let y = 1; }
";
        let hits = run_query(
            "test.rs",
            src,
            Lang::Rust,
            "(call_expression function: (identifier) @callee)",
        )
        .unwrap();
        let callees: Vec<&str> = hits
            .iter()
            .flat_map(|h| h.captures.iter().map(|(n, t)| (n.as_str(), t.as_str())))
            .filter(|(n, _)| *n == "callee")
            .map(|(_, t)| t)
            .collect();
        assert!(callees.contains(&"maybe"), "got: {callees:?}");
    }

    #[test]
    fn run_query_invalid_pattern_errors() {
        let err = run_query("t.rs", "fn a() {}", Lang::Rust, "(not_a_node").unwrap_err();
        assert!(err.contains("invalid query"), "got: {err}");
    }
    #[test]
    fn lang_for_path_known_and_unknown() {
        assert_eq!(lang_for_path(Path::new("a.rs")), Some(Lang::Rust));
        assert_eq!(lang_for_path(Path::new("a.tsx")), Some(Lang::Tsx));
        assert_eq!(lang_for_path(Path::new("a.java")), None);
    }
}
