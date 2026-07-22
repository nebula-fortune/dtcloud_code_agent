/// Lightweight JSON repair for malformed LLM tool-call arguments.
///
/// LLMs (especially smaller / less reliable models) frequently emit JSON
/// with issues such as trailing commas, single quotes, unquoted keys,
/// Python-style `None`/`True`/`False` literals, and markdown code fences.
///
/// This module provides a best-effort repair pipeline that tries each
/// strategy in order, returning the original string unchanged when all
/// fail — the caller can then surface the parse error to the model as
/// before.
///
/// ## Strategy
///
/// 1. **Fast path** — already valid JSON, return as-is.
/// 2. **Fence strip** — remove surrounding markdown code fences.
/// 3. **Generic repair** — trailing commas, boolean/null literals, single
///    quotes → double quotes (safely, skipping already-escaped content).
/// 4. **Tool-specific extractor** — `edit_file` often contains unescaped
///    source code in `old_string`/`new_string`; try a targeted heuristic.
/// 5. **Fallback** — return the original string; the caller will surface
///    the parse error to the model, which usually self-corrects on retry.
use serde_json::Value;

/// Repair potentially malformed tool-call JSON into valid JSON.
///
/// Returns the repaired string, or the original unchanged if all
/// strategies fail. The caller should still try
/// `serde_json::from_str(result)` — if it still fails, surface the error
/// to the model.
pub fn repair_tool_args(tool_name: &str, args: &str) -> String {
    // Fast path: already valid JSON.
    if serde_json::from_str::<Value>(args).is_ok() {
        return args.to_string();
    }

    // Skip empty / whitespace-only input.
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return args.to_string();
    }

    // Step 1: strip markdown code fences.
    let step1 = strip_fences(trimmed);

    // Step 2: generic repairs.
    let step2 = generic_repair(&step1);

    if serde_json::from_str::<Value>(&step2).is_ok() {
        return step2;
    }

    // Step 3: tool-specific extractors.
    if tool_name == "edit_file" {
        if let Some(repaired) = repair_edit_file_args(&step2) {
            if serde_json::from_str::<Value>(&repaired).is_ok() {
                return repaired;
            }
        }
    }

    // Step 4: key-value extraction as last resort.
    if let Some(repaired) = extract_key_value(&step2) {
        if serde_json::from_str::<Value>(&repaired).is_ok() {
            return repaired;
        }
    }

    // All strategies failed — return original unchanged.
    args.to_string()
}

// ── Fence stripping ──────────────────────────────────────────────────────

/// Remove surrounding markdown code fences (```` ```json ```` / ```` ``` ````).
fn strip_fences(s: &str) -> String {
    let s = s.trim();
    // Triple-backtick fences (optionally with "json" language tag).
    if let Some(inner) = s
        .strip_prefix("```json")
        .or_else(|| s.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
    {
        return inner.trim().to_string();
    }
    s.to_string()
}

// ── Generic repair ───────────────────────────────────────────────────────

/// Apply generic JSON repairs:
///   - Trailing commas before `]` / `}`
///   - Python-style `None` → `null`, `True` → `true`, `False` → `false`
///   - Single-quoted strings → double-quoted (carefully)
///   - Unquoted bare keys (alpha-only words before `:`)
fn generic_repair(s: &str) -> String {
    let s = remove_trailing_commas(s);
    let s = fix_python_literals(&s);
    let s = fix_unquoted_keys(&s);
    fix_single_quotes(&s)
}

/// Remove trailing commas before `]` and `}`.
fn remove_trailing_commas(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        match chars[i] {
            ',' => {
                // Look ahead for closing bracket/brace (skipping whitespace).
                let mut j = i + 1;
                while j < n && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < n && (chars[j] == ']' || chars[j] == '}') {
                    // Skip the comma entirely.
                    i += 1;
                    continue;
                }
                out.push(',');
                i += 1;
            }
            '"' | '\'' => {
                // String literal: copy until closing quote (with escape awareness).
                let quote = chars[i];
                out.push(chars[i]);
                i += 1;
                while i < n {
                    out.push(chars[i]);
                    if chars[i] == '\\' && i + 1 < n {
                        i += 1;
                        out.push(chars[i]);
                    } else if chars[i] == quote {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Replace Python-style `None` / `True` / `False` with JSON equivalents.
///
/// Only replaces them when they appear as standalone identifiers **outside**
/// string literals; word boundaries (non-identifier neighbours) are required so
/// that values like `"NotNone"`, `"True story"` or a key `Trueness` are left
/// untouched. Mirrors the string-literal-skipping scan used by
/// `remove_trailing_commas`.
fn fix_python_literals(s: &str) -> String {
    fn is_ident(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_'
    }

    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;

    const LITERALS: [(&[char], &str); 3] = [
        (&['N', 'o', 'n', 'e'], "null"),
        (&['T', 'r', 'u', 'e'], "true"),
        (&['F', 'a', 'l', 's', 'e'], "false"),
    ];

    while i < n {
        let c = chars[i];
        // 字符串字面量：原样复制（含转义），内部不做任何替换。
        if c == '"' || c == '\'' {
            let quote = c;
            out.push(c);
            i += 1;
            while i < n {
                out.push(chars[i]);
                if chars[i] == '\\' && i + 1 < n {
                    i += 1;
                    out.push(chars[i]);
                    i += 1;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }

        // 字符串外：尝试匹配作为完整标识符的 None / True / False。
        let prev_is_ident = i > 0 && is_ident(chars[i - 1]);
        if !prev_is_ident && (c.is_ascii_alphabetic() || c == '_') {
            if let Some((lit, repl)) = LITERALS.iter().find(|(lit, _)| chars[i..].starts_with(lit))
            {
                let end = i + lit.len();
                let next_is_ident = end < n && is_ident(chars[end]);
                if !next_is_ident {
                    out.push_str(repl);
                    i = end;
                    continue;
                }
            }
        }

        out.push(c);
        i += 1;
    }
    out
}

/// Try to quote bare unquoted keys (alpha-only words before `:`).
///
/// This only targets keys that are clearly identifiable: a word made of
/// letters / underscores / digits (not starting with a digit) preceded by
/// `{` or `,` (with optional whitespace), followed by `:`.
fn fix_unquoted_keys(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 32);
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut i = 0;

    while i < n {
        // Look for a position that looks like the start of a key:
        // `{` or `,` followed by optional whitespace and an unquoted word.
        if (chars[i] == '{' || chars[i] == ',') && !is_at_string(&chars, i) {
            out.push(chars[i]);
            i += 1;
            // Skip whitespace.
            let _ws_start = i;
            while i < n && chars[i].is_whitespace() {
                out.push(chars[i]);
                i += 1;
            }
            // Check if next char starts an unquoted word.
            if i < n && is_unquoted_key_start(chars[i]) {
                // Look ahead for `:` that would confirm this is a key.
                let word_start = i;
                while i < n && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                // Skip whitespace before `:`.
                let after_word = i;
                let mut j = i;
                while j < n && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < n && chars[j] == ':' {
                    // This is an unquoted key — quote it.
                    // Replay the word with quotes.
                    // First, strip the raw word chars we already pushed (if any).
                    // Actually we haven't pushed them yet — `i` stopped at end of word
                    // but we only pushed whitespace so far.
                    let word: String = chars[word_start..after_word].iter().collect();
                    out.push('"');
                    out.push_str(&word);
                    out.push('"');
                    // Skip the key chars in the original (they were already consumed by i).
                } else {
                    // Not a key — push the word chars we skipped.
                    for &c in &chars[word_start..after_word] {
                        out.push(c);
                    }
                }
            }
            continue;
        }

        // String literal: copy verbatim.
        if chars[i] == '"' || chars[i] == '\'' {
            let quote = chars[i];
            out.push(chars[i]);
            i += 1;
            while i < n {
                out.push(chars[i]);
                if chars[i] == '\\' && i + 1 < n {
                    i += 1;
                    out.push(chars[i]);
                } else if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }

        out.push(chars[i]);
        i += 1;
    }

    out
}

fn is_at_string(chars: &[char], i: usize) -> bool {
    i < chars.len() && (chars[i] == '"' || chars[i] == '\'')
}

fn is_unquoted_key_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

/// Convert single quotes to double quotes, but only when they clearly
/// delimit a JSON string value (not inside already-escaped content).
///
/// This is intentionally conservative to avoid mangling apostrophes
/// inside already-valid double-quoted strings.
fn fix_single_quotes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut i = 0;

    while i < n {
        match chars[i] {
            // Already inside a double-quoted string — copy verbatim.
            '"' => {
                out.push('"');
                i += 1;
                while i < n {
                    out.push(chars[i]);
                    if chars[i] == '\\' && i + 1 < n {
                        i += 1;
                        out.push(chars[i]);
                    } else if chars[i] == '"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            // Single quote — check if it's a JSON string delimiter.
            '\'' => {
                // Look backwards: should be `{`, `[`, `,`, `:` or whitespace after those.
                let mut is_delimiter = i == 0;
                if !is_delimiter {
                    let mut j = i.saturating_sub(1);
                    while j > 0 && chars[j].is_whitespace() {
                        j -= 1;
                    }
                    is_delimiter = matches!(chars[j], '{' | '[' | ',' | ':');
                }
                if is_delimiter {
                    // This single quote likely opens a JSON string value.
                    // Emit double quote and scan forward for the closing single quote.
                    out.push('"');
                    i += 1;
                    let mut escaped = false;
                    while i < n {
                        if chars[i] == '\\' && !escaped {
                            escaped = true;
                            // Peek ahead: if the next char is `'`, this is
                            // an escaped apostrophe inside a single-quoted
                            // string.  In JSON double-quoted strings `'`
                            // does NOT need escaping, so just emit `'`
                            // (drop the backslash).
                            if i + 1 < n && chars[i + 1] == '\'' {
                                out.push('\'');
                                i += 2;
                                escaped = false;
                                continue;
                            }
                            // Any other escape: pass through verbatim
                            // (e.g. `\n`, `\t`, `\\`).
                            out.push(chars[i]);
                            i += 1;
                            continue;
                        }
                        if chars[i] == '\'' && !escaped {
                            // Closing single quote — emit double quote.
                            out.push('"');
                            i += 1;
                            break;
                        }
                        escaped = false;
                        // Escape any double-quote inside what was a single-quoted string.
                        if chars[i] == '"' {
                            out.push('\\');
                        }
                        out.push(chars[i]);
                        i += 1;
                    }
                } else {
                    // Not a delimiter — likely an apostrophe, copy as-is.
                    out.push(chars[i]);
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }

    out
}

// ── Tool-specific extractors ────────────────────────────────────────────

/// Specialized repair for `edit_file` arguments.
///
/// `edit_file` commonly receives source code as the `old_string` /
/// `new_string` values.  If the model doesn't properly escape embedded
/// quotes / newlines, the JSON is invalid.  This tries a targeted
/// heuristic: extract `file_path`, `old_string`, `new_string` via simple
/// prefix search and re-encode them properly.
fn repair_edit_file_args(s: &str) -> Option<String> {
    let file_path = extract_field_value(s, "file_path")?;
    let old_string = extract_field_value(s, "old_string")?;
    let new_string = extract_field_value(s, "new_string")?;

    let obj = serde_json::json!({
        "file_path": file_path,
        "old_string": old_string,
        "new_string": new_string,
    });

    serde_json::to_string(&obj).ok()
}

/// Crudely extract a field's value from broken JSON by prefix search.
///
/// Looks for `"fieldName":` then grabs everything until the next
/// top-level comma / closing brace.  This is intentionally naive — it
/// only fires when the generic repair already failed, so a rough
/// extraction is better than nothing.
fn extract_field_value(s: &str, field: &str) -> Option<String> {
    let pattern = &format!(r#""{field}":"#);
    let idx = s.find(pattern)?;
    let after_colon = idx + pattern.len();
    let rest = &s[after_colon..];
    let rest = rest.trim();

    if rest.is_empty() {
        return None;
    }

    // Determine the type of value and extract accordingly.
    if rest.starts_with('"') || rest.starts_with('\'') {
        let quote = rest.chars().next()?;
        let mut end = 1;
        let mut escaped = false;
        let bytes = rest.as_bytes();
        while end < bytes.len() {
            if bytes[end] == b'\\' && !escaped {
                escaped = true;
                end += 1;
                continue;
            }
            if bytes[end] == quote as u8 && !escaped {
                // Found closing quote.
                let value = &rest[1..end];
                return Some(value.to_string());
            }
            escaped = false;
            end += 1;
        }
        // No closing quote found — take the rest.
        return Some(rest[1..].to_string());
    }

    // Number or boolean or null — take until `,` or `}` or `]`.
    let end = rest.find(['}', ',', ']']).unwrap_or(rest.len());
    let value = rest[..end].trim();
    if value.is_empty() || value == "null" {
        return None;
    }
    Some(value.to_string())
}

// ── Key-value extraction (last resort) ───────────────────────────────────

/// Extract key-value pairs from completely broken JSON.
///
/// This is the nuclear option: it scans for `key: value` patterns
/// without relying on valid JSON structure.  Only returns a result if
/// at least one pair was successfully recovered.
fn extract_key_value(s: &str) -> Option<String> {
    let mut map = serde_json::Map::new();
    let mut pos = 0;
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();

    while pos < n {
        // Skip to the next potential key.
        while pos < n
            && !is_unquoted_key_start(chars[pos])
            && chars[pos] != '"'
            && chars[pos] != '\''
        {
            pos += 1;
        }
        if pos >= n {
            break;
        }

        // Extract key.
        let key = if chars[pos] == '"' || chars[pos] == '\'' {
            let quote = chars[pos];
            pos += 1;
            let start = pos;
            while pos < n && chars[pos] != quote {
                pos += 1;
            }
            let k: String = chars[start..pos].iter().collect();
            if pos < n {
                pos += 1; // skip closing quote
            }
            k
        } else {
            let start = pos;
            while pos < n && (chars[pos].is_alphanumeric() || chars[pos] == '_') {
                pos += 1;
            }
            chars[start..pos].iter().collect()
        };

        // Verify this is actually a key-value pair by looking for `:`.
        let mut j = pos;
        while j < n && chars[j].is_whitespace() {
            j += 1;
        }
        if j >= n || chars[j] != ':' {
            // Not a key-value pair — skip this word and continue.
            pos = j;
            continue;
        }

        // Skip whitespace and `:`.
        while pos < n && (chars[pos].is_whitespace() || chars[pos] == ':') {
            pos += 1;
        }

        // Extract value.
        if pos >= n {
            break;
        }

        let value = if chars[pos] == '"' || chars[pos] == '\'' {
            let quote = chars[pos];
            pos += 1;
            let start = pos;
            let mut escaped = false;
            while pos < n {
                if chars[pos] == '\\' && !escaped {
                    escaped = true;
                    pos += 1;
                    continue;
                }
                if chars[pos] == quote && !escaped {
                    break;
                }
                escaped = false;
                pos += 1;
            }
            let v: String = chars[start..pos].iter().collect();
            if pos < n {
                pos += 1;
            }
            serde_json::Value::String(v)
        } else {
            let start = pos;
            while pos < n && !matches!(chars[pos], ',' | '}' | ']' | '\n' | '\r') {
                pos += 1;
            }
            let raw: String = chars[start..pos].iter().collect();
            let raw = raw.trim();
            if raw.is_empty() {
                continue;
            }
            // Try to interpret as number, boolean, null.
            if let Ok(n) = raw.parse::<i64>() {
                serde_json::Value::Number(n.into())
            } else if let Ok(f) = raw.parse::<f64>() {
                serde_json::Value::Number(serde_json::Number::from_f64(f).unwrap_or(0.into()))
            } else if raw.eq_ignore_ascii_case("true") {
                serde_json::Value::Bool(true)
            } else if raw.eq_ignore_ascii_case("false") {
                serde_json::Value::Bool(false)
            } else if raw.eq_ignore_ascii_case("null") {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(raw.to_string())
            }
        };

        map.insert(key, value);

        // Skip separator.
        while pos < n && chars[pos] != ',' && chars[pos] != '}' && chars[pos] != ']' {
            pos += 1;
        }
        if pos < n && chars[pos] == ',' {
            pos += 1;
        }
    }

    if map.is_empty() {
        return None;
    }

    serde_json::to_string(&serde_json::Value::Object(map)).ok()
}

// ── Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── repair_tool_args entry point ──

    #[test]
    fn fast_path_valid_json_unchanged() {
        let args = r#"{"path": "foo.rs", "line": 42}"#;
        assert_eq!(repair_tool_args("read_file", args), args);
    }

    #[test]
    fn empty_string_returned_unchanged() {
        assert_eq!(repair_tool_args("bash", ""), "");
    }

    #[test]
    fn whitespace_only_unchanged() {
        assert_eq!(repair_tool_args("bash", "   "), "   ");
    }

    // ── fence stripping ──

    #[test]
    fn strips_triple_backtick_fence() {
        let input = "```json\n{\"key\": \"value\"}\n```";
        let result = repair_tool_args("bash", input);
        assert_eq!(result, r#"{"key": "value"}"#);
    }

    #[test]
    fn strips_fence_without_lang_tag() {
        let input = "```\n{\"key\": 1}\n```";
        let result = repair_tool_args("bash", input);
        assert_eq!(result, r#"{"key": 1}"#);
    }

    // ── trailing commas ──

    #[test]
    fn removes_trailing_comma_in_object() {
        let args = r#"{"a": 1, "b": 2,}"#;
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["a"], 1);
        assert_eq!(v["b"], 2);
    }

    #[test]
    fn removes_trailing_comma_in_array() {
        let args = r#"["a", "b",]"#;
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v[0], "a");
        assert_eq!(v[1], "b");
    }

    #[test]
    fn preserves_legitimate_commas() {
        let args = r#"{"a": [1, 2], "b": 3}"#;
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["a"][0], 1);
        assert_eq!(v["a"][1], 2);
        assert_eq!(v["b"], 3);
    }

    // ── Python literals ──

    #[test]
    fn fixes_none_to_null() {
        let args = r#"{"a": None}"#;
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["a"], Value::Null);
    }

    #[test]
    fn fixes_true_false() {
        let args = r#"{"a": True, "b": False}"#;
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["a"], true);
        assert_eq!(v["b"], false);
    }

    #[test]
    fn preserves_string_content_looking_like_literals() {
        // 字符串字面量内的 None/True/False 不得被替换。
        let args = r#"{"name": "None", "v": "NotNone", "s": "True story"}"#;
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["name"], "None");
        assert_eq!(v["v"], "NotNone");
        assert_eq!(v["s"], "True story");
    }

    #[test]
    fn preserves_single_quoted_string_literals() {
        // 单引号字符串内的 True 也不替换，但外层的 False 要替换。
        let args = r#"{'note': 'True is not False', 'flag': False}"#;
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["note"], "True is not False");
        assert_eq!(v["flag"], false);
    }

    #[test]
    fn does_not_replace_partial_identifiers() {
        // Trueness / Noneness 这类更长标识符不得被破坏。
        let args = r#"{"k": Trueness}"#;
        let result = repair_tool_args("bash", args);
        // Trueness 不是合法 JSON 值，但关键是它不应被改成 "trueness" 之类；
        // 这里只断言未被错误替换为 true + 残留。
        assert!(
            !result.contains("true"),
            "Trueness should not become true: {result}"
        );
    }

    // ── unquoted keys ──

    #[test]
    fn quotes_unquoted_keys() {
        let args = "{path: \"foo.rs\"}";
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["path"], "foo.rs");
    }

    #[test]
    fn handles_mixed_quoted_and_unquoted_keys() {
        let args = r#"{"a": 1, b: 2}"#;
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["a"], 1);
        assert_eq!(v["b"], 2);
    }

    // ── single quotes → double ──

    #[test]
    fn converts_single_quoted_strings() {
        let args = "{'path': 'foo.rs'}";
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["path"], "foo.rs");
    }

    #[test]
    fn handles_apostrophe_inside_single_quoted() {
        let args = "{'name': 'it\\'s working'}";
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["name"], "it's working");
    }

    // ── edit_file specialized repair ──

    #[test]
    fn edit_file_with_source_code_in_strings() {
        let args = r#"{file_path: "src/main.rs", old_string: 'fn old() { println!("hi"); }', new_string: 'fn new() { println!("bye"); }'}"#;
        let result = repair_tool_args("edit_file", args);
        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["file_path"], "src/main.rs");
        assert!(parsed["old_string"].as_str().unwrap().contains("fn old()"));
        assert!(parsed["new_string"].as_str().unwrap().contains("fn new()"));
    }

    #[test]
    fn edit_file_with_embedded_double_quotes() {
        let args = r#"{"file_path": "test.py", "old_string": "print(\"hello\")", "new_string": "print(\"bye\")"}"#;
        // This is already valid JSON — fast path should handle it.
        let result = repair_tool_args("edit_file", args);
        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["file_path"], "test.py");
    }

    // ── key-value fallback ──

    #[test]
    fn key_value_fallback_recovers_simple_object() {
        // Completely broken — no valid JSON structure.
        let args = "path: foo.rs, line: 42";
        let result = repair_tool_args("bash", args);
        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["path"], "foo.rs");
        assert_eq!(parsed["line"], 42);
    }

    #[test]
    fn key_value_fallback_returns_original_when_empty() {
        let args = "garbage that has no key-value structure";
        // Should return original since nothing useful was recovered.
        let result = repair_tool_args("bash", args);
        assert_eq!(result, args);
    }

    // ── integration: known broken patterns ──

    #[test]
    fn trailing_comma_and_unquoted_key_combined() {
        let args = "{path: \"foo.rs\", line: 42,}";
        let result = repair_tool_args("bash", args);
        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["path"], "foo.rs");
        assert_eq!(parsed["line"], 42);
    }

    #[test]
    fn null_value_is_preserved() {
        let args = r#"{"key": null}"#;
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["key"], Value::Null);
    }

    #[test]
    fn array_with_trailing_comma_and_single_quotes() {
        let args = "['a', 'b', 'c',]";
        let result = repair_tool_args("bash", args);
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v[0], "a");
        assert_eq!(v[1], "b");
        assert_eq!(v[2], "c");
    }

    #[test]
    fn non_edit_file_tool_does_not_trigger_specialized() {
        let args = "{file_path: \"x\", old_string: 'y', new_string: 'z'}";
        let result = repair_tool_args("bash", args);
        // bash should repair via generic path, not the edit_file extractor.
        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["file_path"], "x");
    }

    // ── edge cases ──

    #[test]
    fn deeply_nested_trailing_commas() {
        let args = r#"{"outer": {"inner": [1, 2,]},}"#;
        let result = repair_tool_args("bash", args);
        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["outer"]["inner"][0], 1);
        assert_eq!(parsed["outer"]["inner"][1], 2);
    }

    #[test]
    fn already_perfect_json_passes_through_unmodified() {
        let args = r#"{"path":"src/main.rs","content":"fn main() {}"}"#;
        let result = repair_tool_args("write_file", args);
        // Must be byte-identical.
        assert_eq!(result, args);
    }

    #[test]
    fn handles_mixed_quote_types() {
        let args = r#"{"single": 'value', 'double': "value"}"#;
        let result = repair_tool_args("bash", args);
        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["single"], "value");
        assert_eq!(parsed["double"], "value");
    }
}
