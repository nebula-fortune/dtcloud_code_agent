//! 代码符号提取（预编译正则）。原 build_index / search_symbols 命令已删除，
//! 此模块仅供单元测试使用（`#[cfg(test)]` 编译）。

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct SymbolInfo {
    pub name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
}

/// 预编译的符号提取正则（按扩展名分组），进程内只编译一次。
static SYMBOL_PATTERNS: once_cell::sync::Lazy<
    std::collections::HashMap<&'static str, Vec<(regex::Regex, &'static str)>>,
> = once_cell::sync::Lazy::new(|| {
    let raw: &[(&str, &[(&str, &str)])] = &[
        (
            "py",
            &[
                (r"^\s*class\s+(\w+)", "class"),
                (r"^\s*def\s+(\w+)", "function"),
                (r"^\s*async\s+def\s+(\w+)", "async_function"),
            ],
        ),
        (
            "rs",
            &[
                (r"^\s*(pub\s+)?(async\s+)?fn\s+(\w+)", "function"),
                (r"^\s*(pub\s+)?struct\s+(\w+)", "struct"),
                (r"^\s*(pub\s+)?enum\s+(\w+)", "enum"),
                (r"^\s*(pub\s+)?trait\s+(\w+)", "trait"),
                (r"^\s*impl\s+(\w+)", "impl"),
            ],
        ),
        (
            "js",
            &[
                (r"^\s*(export\s+)?(async\s+)?function\s+(\w+)", "function"),
                (r"^\s*(export\s+)?class\s+(\w+)", "class"),
                (r"^\s*(export\s+)?const\s+(\w+)", "const"),
            ],
        ),
        (
            "ts",
            &[
                (r"^\s*(export\s+)?(async\s+)?function\s+(\w+)", "function"),
                (r"^\s*(export\s+)?class\s+(\w+)", "class"),
                (r"^\s*(export\s+)?const\s+(\w+)", "const"),
            ],
        ),
        (
            "go",
            &[
                (r"^\s*func\s+(\w+)", "function"),
                (r"^\s*type\s+(\w+)\s+struct", "struct"),
                (r"^\s*type\s+(\w+)\s+interface", "interface"),
            ],
        ),
        (
            "java",
            &[
                (r"^\s*(public|private|protected)?\s*class\s+(\w+)", "class"),
                (
                    r"^\s*(public|private|protected)?\s*.*\s+(\w+)\s*\(",
                    "method",
                ),
            ],
        ),
    ];
    raw.iter()
        .map(|(ext, patterns)| {
            let compiled = patterns
                .iter()
                .filter_map(|(pat, kind)| regex::Regex::new(pat).ok().map(|re| (re, *kind)))
                .collect();
            (*ext, compiled)
        })
        .collect()
});

/// 从源码中提取符号（预编译正则匹配）。
fn extract_symbols(content: &str, ext: &str, file: &str) -> Vec<SymbolInfo> {
    let mut symbols = Vec::new();
    let file_name = file.split('/').next_back().unwrap_or(file);

    let Some(patterns) = SYMBOL_PATTERNS.get(ext) else {
        return symbols;
    };

    for (line_num, line) in content.lines().enumerate() {
        for (pattern, kind) in patterns {
            if let Some(name) = regex_extract(pattern, line) {
                symbols.push(SymbolInfo {
                    name,
                    kind: kind.to_string(),
                    file: file_name.to_string(),
                    line: (line_num + 1) as u32,
                });
            }
        }
    }

    symbols
}

/// 用正则匹配文本，取最后一个捕获组作为符号名。
fn regex_extract(pattern: &regex::Regex, text: &str) -> Option<String> {
    let caps = pattern.captures(text)?;
    // 可选修饰组（pub/async/export 等）可能未参与匹配，从后往前取第一个命中的组。
    for i in (1..caps.len()).rev() {
        if let Some(m) = caps.get(i) {
            return Some(m.as_str().to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_python_symbols() {
        let content = "class Foo:\n    pass\n\ndef bar():\n    pass\nasync def baz():\n    pass\n";
        let symbols = extract_symbols(content, "py", "x.py");
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Foo"), "缺 class Foo: {names:?}");
        assert!(names.contains(&"bar"), "缺 def bar: {names:?}");
        assert!(names.contains(&"baz"), "缺 async def baz: {names:?}");
    }

    #[test]
    fn extracts_rust_symbols() {
        let content = "pub struct Config {}\nfn main() {}\npub async fn run() {}\nimpl Agent {}\n";
        let symbols = extract_symbols(content, "rs", "x.rs");
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Config"), "缺 struct: {names:?}");
        assert!(names.contains(&"main"), "缺 fn: {names:?}");
        assert!(names.contains(&"run"), "缺 async fn: {names:?}");
        assert!(names.contains(&"Agent"), "缺 impl: {names:?}");
    }

    #[test]
    fn extracts_js_ts_symbols() {
        let content = "export function helper() {}\nclass Widget {}\nexport const MAX = 1;\n";
        let symbols = extract_symbols(content, "ts", "x.ts");
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"helper"), "缺 function: {names:?}");
        assert!(names.contains(&"Widget"), "缺 class: {names:?}");
        assert!(names.contains(&"MAX"), "缺 const: {names:?}");
    }
}
