//! `read_symbol`: read the complete source of a single symbol by name.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct ReadSymbol;

/// 定义关键字集合，覆盖多语言（Rust/Python/JS/Go/C/Java/...）。
const DEF_KEYWORDS: &[&str] = &[
    "fn",
    "def",
    "func",
    "function",
    "class",
    "struct",
    "impl",
    "interface",
    "enum",
    "trait",
    "void",
    "const",
    "let",
    "var",
    "type",
    "sub",
    "procedure",
];

/// 判断字符是否为单词边界字符（非字母/数字/下划线）。
fn is_word_boundary_char(c: char) -> bool {
    !c.is_alphanumeric() && c != '_'
}

/// 在 `line` 中查找符号 `name` 的所有"干净"出现位置：
/// - 前后均为单词边界字符；
/// - 前一个字符不能是 `.`（排除 `obj.foo` 方法调用）。
fn symbol_positions(line: &str, name: &str) -> Vec<usize> {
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

/// 判断文件是否为 Python（按扩展名 `.py`，大小写不敏感）。
fn is_python_file(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .map(|ext| ext.eq_ignore_ascii_case("py"))
        .unwrap_or(false)
}

/// 计算行的缩进：前导空格/制表符数量（同文件内风格一致即可正确比较）。
fn leading_indent(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

/// 判断是否为空行（仅空白）。
fn is_blank_line(line: &str) -> bool {
    line.trim().is_empty()
}

/// 判断是否为纯注释行（Python：忽略前导空白后以 `#` 开头）。
fn is_comment_line(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// Python 缩进块结束行判定：
/// - 记录 `start`（def/class 行）的缩进；
/// - 向后扫描，缩进 **大于** 该缩进的实义语句属于函数体，更新 `end`；
/// - 遇到第一个缩进 **<=** 该缩进的非空、非注释行即到边界（含同级装饰器）；
/// - 空行与纯注释行在比较时跳过（既不作边界，也不计入正文末行，
///   从而自动剔除函数体尾部的空行/注释）；
/// - 扫到文件末尾仍未遇边界，则结束 = 末尾。
fn python_block_end(lines: &[&str], start: usize) -> usize {
    let def_indent = leading_indent(lines[start]);
    let mut end = start;
    for (i, &line) in lines.iter().enumerate().skip(start + 1) {
        if is_blank_line(line) || is_comment_line(line) {
            continue;
        }
        if leading_indent(line) <= def_indent {
            break;
        }
        end = i;
    }
    end
}

/// 花括号块结束行判定（Rust/JS/Go/C/Java 等有花括号语言）：
/// 跟踪 `{`/`}` 深度，深度回到 0 时结束；若无任何花括号则只返回首行。
fn brace_block_end(lines: &[&str], start: usize) -> usize {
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
    if !found_open {
        end = start;
    }
    end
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

        let lines: Vec<&str> = content.lines().collect();

        // Find the line where the symbol is defined.
        // AST 优先：有 grammar 的语言用 tree-sitter 定义提取精确定位
        // （regex 关键字启发会漏 Rust `impl` 方法、误命中注释/字符串）。
        let start_line = crate::ast::lang_for_path(std::path::Path::new(&args.file_path))
            .and_then(|lang| {
                crate::ast::definitions(&args.file_path, &content, lang)
                    .into_iter()
                    .find(|d| d.name == args.symbol_name)
                    .map(|d| d.line - 1)
            })
            .or_else(|| {
                // 旧启发式回退：行中存在 `关键字 ... name`，且 name 为单词
                // 边界、且不紧跟在 `.` 之后（排除方法调用）。
                lines
                    .iter()
                    .position(|l| is_definition_line(l, &args.symbol_name))
            });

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

        // Determine the end of the symbol.
        // 对 Python（无花括号、靠缩进界定块）按缩进块判定结束行；
        // 其它语言沿用花括号深度。
        let end = if is_python_file(&args.file_path) {
            python_block_end(&lines, start)
        } else {
            brace_block_end(&lines, start)
        };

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

    // 与 unique_tmp_path 类似，但把扩展名放在文件名最末，保证
    // Path::extension() 能正确识别（如 `.py`），用于按语言分流的用例。
    fn unique_tmp_path_ext(label: &str, ext: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-rdsym-{}-{}-{}.{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            ext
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
    async fn read_symbol_python_def_returns_full_body() {
        // Python 靠缩进界定函数体：应返回 def 签名 + 全部缩进体，
        // 并在下一个同级 def（含前导空行/装饰器）处截断。
        let p = unique_tmp_path_ext("defbody", "py");
        std::fs::write(
            &p,
            "def alpha():\n    x = 1\n    y = 2\n    return x + y\n\n\n\ndef beta():\n    print(\"hi\")\n",
        )
        .unwrap();
        let out = ReadSymbol
            .execute(serde_json::json!({
                "file_path": p.to_str().unwrap(),
                "symbol_name": "alpha",
            }))
            .await
            .unwrap();
        assert!(out.contains("def alpha()"), "got: {out}");
        assert!(out.contains("x = 1"), "got: {out}");
        assert!(out.contains("y = 2"), "got: {out}");
        assert!(out.contains("return x + y"), "got: {out}");
        // 不应包含尾部空行后的 beta 内容。
        assert!(!out.contains("def beta()"), "got: {out}");
        assert!(!out.contains("print(\"hi\")"), "got: {out}");
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn read_symbol_python_method_with_decorator_boundary() {
        // 缩进方法体：同级装饰器行应作为结束边界。
        let p = unique_tmp_path_ext("method", "py");
        std::fs::write(
            &p,
            "class C:\n    def foo(self):\n        a = 1\n        b = 2\n\n    @staticmethod\n    def bar():\n        return 3\n",
        )
        .unwrap();
        let out = ReadSymbol
            .execute(serde_json::json!({
                "file_path": p.to_str().unwrap(),
                "symbol_name": "foo",
            }))
            .await
            .unwrap();
        assert!(out.contains("def foo(self)"), "got: {out}");
        assert!(out.contains("a = 1"), "got: {out}");
        assert!(out.contains("b = 2"), "got: {out}");
        assert!(!out.contains("@staticmethod"), "got: {out}");
        assert!(!out.contains("def bar()"), "got: {out}");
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
