//! `list_symbols`: list functions, classes, structs, methods in a source file.
//!
//! 有 tree-sitter grammar 的语言（Rust/Python/JS/TS/TSX/Go）走 AST 精确
//! 提取（`ast::definitions`，注释/字符串中的伪符号不会误报）；其余语言
//! （Java/C/C++ 等）回落 regex 行匹配。

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

pub struct ListSymbols;

#[derive(Deserialize)]
struct Args {
    file_path: String,
}

/// A detected symbol.
#[derive(Debug)]
struct Symbol {
    kind: String,
    name: String,
    line: usize,
}

/// Detect language from file extension.
fn detect_lang(path: &str) -> &'static str {
    if path.ends_with(".rs") {
        "rust"
    } else if path.ends_with(".py") {
        "python"
    } else if path.ends_with(".ts") || path.ends_with(".tsx") {
        "typescript"
    } else if path.ends_with(".js") || path.ends_with(".jsx") {
        "javascript"
    } else if path.ends_with(".go") {
        "go"
    } else if path.ends_with(".java") {
        "java"
    } else if path.ends_with(".c") || path.ends_with(".h") {
        "c"
    } else if path.ends_with(".cpp") || path.ends_with(".hpp") {
        "cpp"
    } else {
        "unknown"
    }
}

/// Cached symbol-detection patterns, keyed by language. Previously
/// `symbol_patterns` recompiled every regex on each call; on a large file this
/// is invoked once per `list_symbols` invocation, and the patterns are static.
fn symbol_patterns(lang: &str) -> Option<&'static [(&'static str, Regex)]> {
    // Each entry is constructed once and stored for the lifetime of the process.
    static RUST: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        vec![
            (
                "fn",
                Regex::new(r"^\s*(pub\s+)?(async\s+)?fn\s+(\w+)")
                    .expect("valid static regex literal"),
            ),
            (
                "struct",
                Regex::new(r"^\s*(pub\s+)?struct\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "enum",
                Regex::new(r"^\s*(pub\s+)?enum\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "trait",
                Regex::new(r"^\s*(pub\s+)?trait\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "impl",
                Regex::new(r"^\s*impl\s+(<[^>]+>\s+)?(\w+)").expect("valid static regex literal"),
            ),
            (
                "mod",
                Regex::new(r"^\s*(pub\s+)?mod\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "type",
                Regex::new(r"^\s*(pub\s+)?type\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "const",
                Regex::new(r"^\s*(pub\s+)?const\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "static",
                Regex::new(r"^\s*(pub\s+)?static\s+(\w+)").expect("valid static regex literal"),
            ),
        ]
    });
    static PYTHON: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        vec![
            (
                "def",
                Regex::new(r"^\s*(async\s+)?def\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "class",
                Regex::new(r"^\s*class\s+(\w+)").expect("valid static regex literal"),
            ),
        ]
    });
    static JS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        vec![
            (
                "function",
                Regex::new(r"^\s*(export\s+)?(async\s+)?function\s+(\w+)")
                    .expect("valid static regex literal"),
            ),
            (
                "class",
                Regex::new(r"^\s*(export\s+)?class\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "const",
                Regex::new(r"^\s*(export\s+)?const\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "interface",
                Regex::new(r"^\s*(export\s+)?interface\s+(\w+)")
                    .expect("valid static regex literal"),
            ),
            (
                "type",
                Regex::new(r"^\s*(export\s+)?type\s+(\w+)").expect("valid static regex literal"),
            ),
        ]
    });
    static GO: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        vec![
            (
                "func",
                Regex::new(r"^\s*func\s+(\()?\s*(\w+)").expect("valid static regex literal"),
            ),
            (
                "type",
                Regex::new(r"^\s*type\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "var",
                Regex::new(r"^\s*var\s+(\w+)").expect("valid static regex literal"),
            ),
            (
                "const",
                Regex::new(r"^\s*const\s+(\w+)").expect("valid static regex literal"),
            ),
        ]
    });
    static JVM: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        vec![
            (
                "fn",
                Regex::new(r"^\s*(public|private|protected|static|\s)*\s+\w+\s+(\w+)\s*\(")
                    .expect("valid static regex literal"),
            ),
            (
                "class",
                Regex::new(r"^\s*(public|private|\s)*class\s+(\w+)")
                    .expect("valid static regex literal"),
            ),
            (
                "interface",
                Regex::new(r"^\s*(public|private|\s)*interface\s+(\w+)")
                    .expect("valid static regex literal"),
            ),
        ]
    });

    match lang {
        "rust" => Some(&RUST),
        "python" => Some(&PYTHON),
        "typescript" | "javascript" => Some(&JS),
        "go" => Some(&GO),
        "java" | "cpp" | "c" => Some(&JVM),
        _ => None,
    }
}

#[async_trait]
impl Tool for ListSymbols {
    fn name(&self) -> &'static str {
        "list_symbols"
    }
    fn description(&self) -> &'static str {
        "List functions, classes, structs, methods and other symbols defined in a source file. Rust/Python/TS/JS/Go use tree-sitter AST (exact); Java/C/C++ fall back to line regex."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "file_path": { "type": "string", "description": "Path to the source file" }
            },
            "required": ["file_path"]
        })
    }
    fn read_only(&self) -> bool {
        true
    }
    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let content = tokio::fs::read_to_string(&args.file_path)
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to read {}: {}",
                    args.file_path, e
                ))
            })?;

        // AST 主路径：有 grammar 的语言用 tree-sitter 定义提取（精确）。
        let path = std::path::Path::new(&args.file_path);
        if let Some(lang) = crate::ast::lang_for_path(path) {
            let symbols: Vec<Symbol> = crate::ast::definitions(&args.file_path, &content, lang)
                .into_iter()
                .map(|d| Symbol {
                    kind: d.kind,
                    name: d.name,
                    line: d.line,
                })
                .collect();
            if symbols.is_empty() {
                return Ok(format!("No symbols found in {}", args.file_path));
            }
            let max_kind_len = symbols.iter().map(|s| s.kind.len()).max().unwrap_or(0);
            let result: Vec<String> = symbols
                .iter()
                .map(|s| {
                    format!(
                        "{:>width$} {}():{}  {}",
                        s.kind,
                        s.name,
                        s.line,
                        "",
                        width = max_kind_len
                    )
                })
                .collect();
            return Ok(result.join(
                "
",
            ));
        }

        // regex 回落：无 grammar 的语言（Java/C/C++...）。
        let lang = detect_lang(&args.file_path);
        let patterns = match symbol_patterns(lang) {
            Some(p) => p,
            None => return Ok(format!("Unsupported language for: {}", args.file_path)),
        };

        let mut symbols = Vec::new();
        for (line_no, line) in content.lines().enumerate() {
            for (kind, re) in patterns {
                if let Some(caps) = re.captures(line) {
                    // Get the last named capture group (the symbol name).
                    let name = caps
                        .get(caps.len() - 1)
                        .map(|m| m.as_str().to_string())
                        .unwrap_or_default();
                    if !name.is_empty() && name != "(" && name != "<" {
                        symbols.push(Symbol {
                            kind: (*kind).to_string(),
                            name,
                            line: line_no + 1,
                        });
                    }
                }
            }
        }

        if symbols.is_empty() {
            return Ok(format!("No symbols found in {}", args.file_path));
        }

        let max_kind_len = symbols.iter().map(|s| s.kind.len()).max().unwrap_or(0);
        let result: Vec<String> = symbols
            .iter()
            .map(|s| {
                format!(
                    "{:>width$} {}():{}  {}",
                    s.kind,
                    s.name,
                    s.line,
                    "",
                    width = max_kind_len
                )
            })
            .collect();

        Ok(result.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_path(label: &str) -> std::path::PathBuf {
        // Use a stable prefix + suffix + explicit extension so the file's
        // extension (used by language detectors like .rs/.py) is preserved.
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-symlst-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        p
    }

    #[test]
    fn detect_lang_known_extensions() {
        assert_eq!(detect_lang("a.rs"), "rust");
        assert_eq!(detect_lang("a.py"), "python");
        assert_eq!(detect_lang("a.ts"), "typescript");
        assert_eq!(detect_lang("a.tsx"), "typescript");
        assert_eq!(detect_lang("a.js"), "javascript");
        assert_eq!(detect_lang("a.go"), "go");
        assert_eq!(detect_lang("a.java"), "java");
        assert_eq!(detect_lang("a.c"), "c");
        assert_eq!(detect_lang("a.h"), "c");
        assert_eq!(detect_lang("a.cpp"), "cpp");
        assert_eq!(detect_lang("a.hpp"), "cpp");
    }

    #[test]
    fn detect_lang_unknown_defaults_to_unknown() {
        assert_eq!(detect_lang("a.txt"), "unknown");
        assert_eq!(detect_lang("a"), "unknown");
        assert_eq!(detect_lang("a.rb"), "unknown");
    }

    #[test]
    fn symbol_patterns_known_languages() {
        assert!(symbol_patterns("rust").is_some());
        assert!(symbol_patterns("python").is_some());
        assert!(symbol_patterns("typescript").is_some());
        assert!(symbol_patterns("javascript").is_some());
        assert!(symbol_patterns("go").is_some());
        assert!(symbol_patterns("java").is_some());
        assert!(symbol_patterns("cpp").is_some());
        assert!(symbol_patterns("c").is_some());
    }

    #[test]
    fn symbol_patterns_unknown_returns_none() {
        assert!(symbol_patterns("unknown").is_none());
        assert!(symbol_patterns("ruby").is_none());
        assert!(symbol_patterns("").is_none());
    }

    #[tokio::test]
    async fn list_symbols_rust_finds_fn_struct_enum() {
        let p = unique_tmp_path("sample").with_extension("rs");
        std::fs::write(
            &p,
            "fn alpha() {}\n\
             pub fn beta(x: i32) -> i32 { x }\n\
             struct Foo { x: i32 }\n\
             enum Color { Red, Blue }\n\
             trait Greet { fn hi(&self); }\n",
        )
        .unwrap();
        let out = ListSymbols
            .execute(serde_json::json!({ "file_path": p.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("alpha"), "got: {out}");
        assert!(out.contains("beta"), "got: {out}");
        assert!(out.contains("Foo"), "got: {out}");
        assert!(out.contains("Color"), "got: {out}");
        assert!(out.contains("Greet"), "got: {out}");
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn list_symbols_python_finds_def_and_class() {
        let p = unique_tmp_path("sample").with_extension("py");
        std::fs::write(
            &p,
            "def alpha(x):\n    return x\n\n\
             class Widget:\n    pass\n",
        )
        .unwrap();
        let out = ListSymbols
            .execute(serde_json::json!({ "file_path": p.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("alpha"));
        assert!(out.contains("Widget"));
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn list_symbols_unsupported_extension_returns_message() {
        let p = unique_tmp_path("sample").with_extension("txt");
        std::fs::write(&p, "hello world").unwrap();
        let out = ListSymbols
            .execute(serde_json::json!({ "file_path": p.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("Unsupported language"), "got: {out}");
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn list_symbols_ast_ignores_comment_and_string_fakes() {
        let p = unique_tmp_path("fakes").with_extension("rs");
        std::fs::write(
            &p,
            "// fn fake_in_comment() {}
const S: &str = \"fn fake_in_string() {}\";
struct Real;
",
        )
        .unwrap();
        let out = ListSymbols
            .execute(serde_json::json!({ "file_path": p.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("Real"), "got: {out}");
        assert!(!out.contains("fake_in_comment"), "comment leaked: {out}");
        assert!(!out.contains("fake_in_string"), "string leaked: {out}");
        let _ = std::fs::remove_file(&p);
    }
    #[tokio::test]
    async fn list_symbols_missing_file_errors() {
        let err = ListSymbols
            .execute(serde_json::json!({ "file_path": "/tmp/dtcloud-no-such-zzz.rs" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("failed to read"));
    }
}
