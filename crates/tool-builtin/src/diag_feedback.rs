//! 写后诊断反馈环（LSP-in-write，omp 吸收）：编辑类工具成功后拉取该文件的
//! LSP 诊断并追加到输出尾部，模型在同一轮里看到编译错误/警告并自修复。
//!
//! 设计约束：
//! - **静默降级**：LSP server 不在 PATH / 启动超时 / 诊断超时 → 原样返回输出。
//!   诊断是增强，绝不能阻塞或破坏编辑主路径。
//! - **短超时**：冷启动的 rust-analyzer 首次索引可能十几秒；这里只等 3 秒——
//!   等不到就放弃（下一轮编辑时 server 已被 pool 保热，通常就能拿到）。
//! - **输出有界**：最多 8 条诊断，每条消息截 200 字符，错误在前。

use std::path::Path;
use std::time::Duration;

/// 编辑成功输出 → 追加诊断块。永不失败：任何 LSP 错误都静默降级。
pub async fn attach_diagnostics(path: &str, tool_output: String) -> String {
    // 扩展名白名单提前退出：没有 LSP 语言的文件不做无谓尝试。
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if !matches!(
        ext,
        "rs" | "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "py" | "pyi" | "go"
    ) {
        return tool_output;
    }

    let block = match fetch_diagnostics_block(path).await {
        Some(b) => b,
        None => return tool_output,
    };
    format!("{tool_output}\n{block}")
}

/// 拉诊断并格式化；None = 不可用/超时（静默）。
async fn fetch_diagnostics_block(path: &str) -> Option<String> {
    // 独立 client 而非 pool：pool 是进程级单例，但编辑工具的调用频率下
    // 每次起一个 + 3 秒超时 + 显式 shutdown 更可控（pool 保活留给 lsp_query）。
    let client = match tokio::time::timeout(
        Duration::from_secs(8),
        dtcloud_code_lsp::LspClient::start_for_file(path),
    )
    .await
    {
        Ok(Ok(c)) => c,
        _ => return None, // server 不在 PATH / 启动慢 → 静默
    };

    let (diags, _supported) =
        match tokio::time::timeout(Duration::from_secs(3), client.diagnostics(path)).await {
            Ok(Ok(d)) => d,
            _ => {
                let _ = client.shutdown().await;
                return None;
            }
        };
    let _ = client.shutdown().await;

    if diags.is_empty() {
        // 干净文件给一个轻量确认（模型知道 LSP 已校验过，比沉默好）。
        return Some("\n[lsp] no diagnostics — file is clean.".to_string());
    }

    // 错误在前，severity 1=Error 2=Warning；位置转 1-based 行号。
    let mut sorted = diags.clone();
    sorted.sort_by_key(|d| d.get("severity").and_then(|v| v.as_u64()).unwrap_or(3));
    let mut lines = String::from("\n[lsp] diagnostics after edit:");
    for d in sorted.iter().take(8) {
        let sev = match d.get("severity").and_then(|v| v.as_u64()) {
            Some(1) => "error",
            Some(2) => "warning",
            _ => "info",
        };
        let (line, col) = d
            .get("range")
            .and_then(|r| r.get("start"))
            .map(|s| {
                (
                    s.get("line").and_then(|v| v.as_u64()).unwrap_or(0) + 1,
                    s.get("character").and_then(|v| v.as_u64()).unwrap_or(0) + 1,
                )
            })
            .unwrap_or((0, 0));
        let msg: String = d
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .chars()
            .take(200)
            .collect();
        lines.push_str(&format!("\n  [{sev}] {path}:{line}:{col} {msg}"));
    }
    if sorted.len() > 8 {
        lines.push_str(&format!("\n  … and {} more", sorted.len() - 8));
    }
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn non_lsp_extension_returns_output_unchanged() {
        // md/txt 等无 LSP 语言：直接原样返回（不尝试起 server）。
        let out = attach_diagnostics("README.md", "Replaced 1 occurrence(s)".into()).await;
        assert_eq!(out, "Replaced 1 occurrence(s)");
    }

    #[tokio::test]
    async fn missing_lsp_server_degrades_silently() {
        // .rs 扩展但机器上没有 rust-analyzer（CI 环境）：静默返回原文，
        // 不能 panic、不能带错误标记。
        let out = attach_diagnostics(
            "tests/definitely-not-a-real-path/x.rs",
            "Replaced 1 occurrence(s)".into(),
        )
        .await;
        assert_eq!(out, "Replaced 1 occurrence(s)");
    }
}
