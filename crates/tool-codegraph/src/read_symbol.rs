//! `read_symbol`: read the complete source of a single symbol by name.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct ReadSymbol;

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
        let start_line = lines.iter().position(|l| {
            // Match the symbol name as a word boundary.
            let pattern = format!("{}(", args.symbol_name);
            let pattern2 = format!("{} ", args.symbol_name);
            let pattern3 = format!("{}<", args.symbol_name);
            let pattern4 = format!("{}:", args.symbol_name);
            let pattern5 = format!("{} {{", args.symbol_name);
            l.contains(&pattern)
                || l.contains(&pattern2)
                || l.contains(&pattern3)
                || l.contains(&pattern4)
                || l.contains(&pattern5)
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
