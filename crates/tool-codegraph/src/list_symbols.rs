//! `list_symbols`: list functions, classes, structs, methods in a source file.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Deserialize;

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
    static RUST: Lazy<Vec<(&'static str, Regex)>> = Lazy::new(|| {
        vec![
            (
                "fn",
                Regex::new(r"^\s*(pub\s+)?(async\s+)?fn\s+(\w+)").unwrap(),
            ),
            (
                "struct",
                Regex::new(r"^\s*(pub\s+)?struct\s+(\w+)").unwrap(),
            ),
            ("enum", Regex::new(r"^\s*(pub\s+)?enum\s+(\w+)").unwrap()),
            ("trait", Regex::new(r"^\s*(pub\s+)?trait\s+(\w+)").unwrap()),
            (
                "impl",
                Regex::new(r"^\s*impl\s+(<[^>]+>\s+)?(\w+)").unwrap(),
            ),
            ("mod", Regex::new(r"^\s*(pub\s+)?mod\s+(\w+)").unwrap()),
            ("type", Regex::new(r"^\s*(pub\s+)?type\s+(\w+)").unwrap()),
            ("const", Regex::new(r"^\s*(pub\s+)?const\s+(\w+)").unwrap()),
            (
                "static",
                Regex::new(r"^\s*(pub\s+)?static\s+(\w+)").unwrap(),
            ),
        ]
    });
    static PYTHON: Lazy<Vec<(&'static str, Regex)>> = Lazy::new(|| {
        vec![
            ("def", Regex::new(r"^\s*(async\s+)?def\s+(\w+)").unwrap()),
            ("class", Regex::new(r"^\s*class\s+(\w+)").unwrap()),
        ]
    });
    static JS: Lazy<Vec<(&'static str, Regex)>> = Lazy::new(|| {
        vec![
            (
                "function",
                Regex::new(r"^\s*(export\s+)?(async\s+)?function\s+(\w+)").unwrap(),
            ),
            (
                "class",
                Regex::new(r"^\s*(export\s+)?class\s+(\w+)").unwrap(),
            ),
            (
                "const",
                Regex::new(r"^\s*(export\s+)?const\s+(\w+)").unwrap(),
            ),
            (
                "interface",
                Regex::new(r"^\s*(export\s+)?interface\s+(\w+)").unwrap(),
            ),
            ("type", Regex::new(r"^\s*(export\s+)?type\s+(\w+)").unwrap()),
        ]
    });
    static GO: Lazy<Vec<(&'static str, Regex)>> = Lazy::new(|| {
        vec![
            ("func", Regex::new(r"^\s*func\s+(\()?\s*(\w+)").unwrap()),
            ("type", Regex::new(r"^\s*type\s+(\w+)").unwrap()),
            ("var", Regex::new(r"^\s*var\s+(\w+)").unwrap()),
            ("const", Regex::new(r"^\s*const\s+(\w+)").unwrap()),
        ]
    });
    static JVM: Lazy<Vec<(&'static str, Regex)>> = Lazy::new(|| {
        vec![
            (
                "fn",
                Regex::new(r"^\s*(public|private|protected|static|\s)*\s+\w+\s+(\w+)\s*\(")
                    .unwrap(),
            ),
            (
                "class",
                Regex::new(r"^\s*(public|private|\s)*class\s+(\w+)").unwrap(),
            ),
            (
                "interface",
                Regex::new(r"^\s*(public|private|\s)*interface\s+(\w+)").unwrap(),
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
        "List functions, classes, structs, methods and other symbols defined in a source file. Supports Rust, Python, TS/JS, Go, Java, C/C++."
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
