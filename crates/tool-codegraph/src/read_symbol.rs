//! `read_symbol`: read the complete source of a single symbol by name.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct ReadSymbol;

/// 定义关键字集合，覆盖多语言（Rust/Python/JS/Go/C/Java/...）。
const DEF_KEYWORDS: &[&str] = &[
    "fn", "def", "func", "function", "class", "struct", "impl", "interface",
    "enum", "trait", "void", "const", "let", "var", "type", "sub", "procedure",
];

/// 判断字符是否为单词边界字符（非字母/数字/下划线）。
fn is_word_boundary_char(c: char) -> bool {
    !c.is_alphanumeric() && c != '_'
}

/// 在 `line` 中查找符号 `name` 的所有"干净"出现位置：
/// - 前后均为单词边界字符；
/// - 前一个字符不能是 `.`（排除 `obj.foo` 方法调用）。
fn symbol_positions<'a>(line: &'a str, name: &str) -> Vec<usize> {
    let mut positions = Vec::new();
    if name.is_empty() {
        return positions;
    }
    let mut start = 0;
    while let Some(rel) = line[start..].find(name) {
        let pos = start + rel;
        let after = pos + name.len();
        let before_ok = pos == 0 || is_word_boundary_char(line.as_bytes()[pos - 1] as char);
        let not_dot = pos == 0 || line.as_bytes()[pos - 1] as char != '.';
        let after_ok = after >= line.len() || is_word_boundary_char(line.as_bytes()[after] as char);
        if before_ok && not_dot && after_ok {
            positions.push(pos);
        }
        start = pos + name.len();
    }
    positions
}

/// 判断 `name` 位置之前是否存在定义关键字（按非单词字符切分 token）。
fn has_def_keyword_before(line: &str, name_pos: usize) -> bool {
    let before = &line[..name_pos];
    for token in before.split(|c: char| !c.is_alphanumeric() && c != '_') {
        if DEF_KEYWORDS.contains(&token) {
            return true;
        }
    }
    false
}

/// 判断该行是否为 `name` 的定义行（关键字在前，符号名为干净单词边界）。
fn is_definition_line(line: &str, name: &str) -> bool {
    symbol_positions(line, name)
        .iter()
        .any(|&pos| has_def_keyword_before(line, pos))
}

#[derive(Deserialize)]
struct Args {
    file_path: String,
    symbol_name: String,
}

#[async_trait]
impl Tool for ReadSymbol {
    fn name(&self) -> &'static str {
        "read_symbol"
    }
    fn description(&self) -> &'static str {
        "Read the complete source of a single symbol (function/class/struct/method) by name. Returns the exact lines with line numbers."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "file_path": { "type": "string", "description": "Path to the source file" },
                "symbol_name": { "type": "string", "description": "Name of the symbol to read" }
            },
            "required": ["file_path", "symbol_name"]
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

        let lines: Vec<&str> = content.lines().collect();

        // Find the line where the symbol is defined.
        // 优先匹配定义行：行中存在 `关键字 ... name`，且 name 为单词边界、
        // 且不紧跟在 `.` 之后（排除方法调用）。这样能跳过文件中更靠前的调用处。
        let start_line = lines
            .iter()
            .position(|l| is_definition_line(l, &args.symbol_name));

        // 实在找不到定义关键字行时，回退到原始子串匹配（保持兜底行为）。
        let start_line = start_line.or_else(|| {
            lines.iter().position(|l| {
                let p1 = format!("{}(", args.symbol_name);
                let p2 = format!("{} ", args.symbol_name);
                let p3 = format!("{}<", args.symbol_name);
                let p4 = format!("{}:", args.symbol_name);
                let p5 = format!("{} {{", args.symbol_name);
                l.contains(&p1)
                    || l.contains(&p2)
                    || l.contains(&p3)
                    || l.contains(&p4)
                    || l.contains(&p5)
            })
        });

        let start = match start_line {
            Some(i) => i,
            None => {
                return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "symbol '{}' not found in {}",
                    args.symbol_name, args.file_path
                )))
            }
        };

        // Determine the end of the symbol by tracking brace depth.
        let mut end = start;
        let mut brace_depth = 0u32;
        let mut found_open = false;

        for (i, line) in lines.iter().enumerate().skip(start) {
            for ch in line.chars() {
                match ch {
                    '{' => {
                        brace_depth += 1;
                        found_open = true;
                    }
                    '}' => {
                        brace_depth = brace_depth.saturating_sub(1);
                    }
                    _ => {}
                }
            }
            end = i;
            if found_open && brace_depth == 0 {
                break;
            }
        }

        // If no braces found, just return the single line.
        if !found_open {
            end = start;
        }

        let result: Vec<String> = (start..=end)
            .map(|i| format!("{:>6}\t{}", i + 1, lines[i]))
            .collect();

        Ok(result.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_path(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-rdsym-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        p
    }

    #[tokio::test]
    async fn read_symbol_braces_returns_block_with_line_numbers() {
        let p = unique_tmp_path("sample.rs");
        std::fs::write(
            &p,
            "fn alpha() {\n    let x = 1;\n    let y = 2;\n}\n\
             fn beta() {\n    println!(\"hi\");\n}\n",
        )
        .unwrap();
        let out = ReadSymbol
            .execute(serde_json::json!({
                "file_path": p.to_str().unwrap(),
                "symbol_name": "alpha",
            }))
            .await
            .unwrap();
        // Should include the entire alpha block.
        assert!(out.contains("fn alpha()"), "got: {out}");
        assert!(out.contains("let x = 1;"), "got: {out}");
        assert!(out.contains("let y = 2;"), "got: {out}");
        // Should NOT include beta's body.
        assert!(!out.contains("\"hi\""), "got: {out}");
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn read_symbol_no_braces_returns_single_line() {
        // One-line declaration without braces.
        let p = unique_tmp_path("line.py");
        std::fs::write(&p, "x = 1\ny = 2\n").unwrap();
        let out = ReadSymbol
            .execute(serde_json::json!({
                "file_path": p.to_str().unwrap(),
                "symbol_name": "x",
            }))
            .await
            .unwrap();
        // Just returns the matching line (no braces).
        assert!(out.contains("x = 1"), "got: {out}");
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn read_symbol_not_found_errors() {
        let p = unique_tmp_path("empty.rs");
        std::fs::write(&p, "fn alpha() {}\n").unwrap();
        let err = ReadSymbol
            .execute(serde_json::json!({
                "file_path": p.to_str().unwrap(),
                "symbol_name": "missing",
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not found"), "got: {err}");
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn read_symbol_missing_file_errors() {
        let err = ReadSymbol
            .execute(serde_json::json!({
                "file_path": "/tmp/dtcloud-rdsym-no-such-zzz.rs",
                "symbol_name": "alpha",
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("failed to read"));
    }
}
