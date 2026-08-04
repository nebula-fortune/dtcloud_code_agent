//! 转义辅助与文件写入：防止用户可控串注入到生成代码（Python / XML / TS / Dart）中。

use dtcloud_code_core::dtcloud;
use dtcloud_code_core::error::{CoreError, Result};

/// 生成双引号字符串字面量（JSON 编码）。
/// JSON 字符串同时也是合法的 Python / TypeScript / JavaScript 双引号字符串字面量，
/// 可彻底消除引号 / 反斜杠 / 换行造成的代码注入。
pub(super) fn py_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

/// 转义用户串，使其可安全出现在 Python 注释（`#`）或三引号文档字符串正文中：
/// 转义反斜杠、中和三引号、移除换行（防止注释越界或文档字符串提前结束）。
pub(super) fn py_text(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace("\"\"\"", "\\\"\\\"\\\"")
        .replace(['\n', '\r'], " ")
}

/// 转义用户串使其可安全出现在单行注释（TS `//` / Dart `///`）中：仅移除换行。
pub(super) fn comment_text(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

/// 生成单引号字符串字面量（Dart），转义反斜杠 / 单引号 / 控制字符。
pub(super) fn dart_str(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// XML 属性值 / 文本节点转义（`&` 必须最先转义）。
pub(super) fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

pub(super) fn to_pascal_case(s: &str) -> String {
    s.split('_')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

pub(super) async fn write_file(
    dir: &std::path::Path,
    name: &str,
    content: &str,
    created: &mut Vec<String>,
) -> Result<()> {
    let path = dir.join(name);
    tokio::fs::write(&path, content)
        .await
        .map_err(|e| CoreError::ToolError(format!("写入 {} 失败: {e}", path.display())))?;
    let rel = path
        .strip_prefix(dtcloud::dtcloud_addons_ai_dir())
        .unwrap_or(&path)
        .display()
        .to_string();
    created.push(rel);
    Ok(())
}
