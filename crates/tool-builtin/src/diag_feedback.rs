//! 写后诊断反馈环（LSP-in-write，omp 吸收）：编辑类工具成功后拉取该文件的
//! LSP 诊断并追加到输出尾部，模型在同一轮里看到编译错误/警告并自修复。
//!
//! G2 池化：client 来自进程级 [`LspClientPool`]（健康复用 + 空闲驱逐）——
//! 首次编辑付冷启动（8s 超时，超时静默降级），此后池保活，
//! rust-analyzer 的多秒索引只付一次，第二次编辑起反馈环真正生效。
//!
//! 设计约束（不变）：
//! - **静默降级**：server 不在 PATH / 启动超时 / 诊断超时 → 原样返回。
//! - **短超时**：池未命中时启动 8s；诊断拉取 3s（池命中后通常 <100ms）。
//! - **输出有界**：最多 8 条，每条消息截 200 字符，错误在前。

use std::sync::OnceLock;
use std::time::Duration;

/// 进程级池：所有编辑工具共享。空闲条目由后台 sweeper 驱逐。
fn pool() -> &'static dtcloud_code_lsp::LspClientPool {
    static POOL: OnceLock<dtcloud_code_lsp::LspClientPool> = OnceLock::new();
    POOL.get_or_init(dtcloud_code_lsp::LspClientPool::new)
}

/// 优雅关闭 LSP 池（进程退出前调用）：不关则池持有的 server 子进程
/// 会存活到父进程硬退（Windows 上即泄漏——开发中实测漏过 3 个 rust-analyzer）。
pub async fn shutdown_lsp_pool() {
    pool().shutdown_all().await;
}

/// 编辑成功输出 → 追加诊断块。永不失败：任何 LSP 错误都静默降级。
pub async fn attach_diagnostics(path: &str, tool_output: String) -> String {
    // 逃生门：显式禁用（测试环境/无 LSP 机器强制关闭，不尝试启动）。
    if std::env::var_os("DTCODE_DISABLE_LSP_DIAG").is_some() {
        return tool_output;
    }
    // 扩展名白名单提前退出：没有 LSP 语言的文件不做无谓尝试。
    let ext = std::path::Path::new(path)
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
    // 池化获取：未命中时内含 spawn（受 8s 超时约束）；命中时 <10ms。
    let client = match tokio::time::timeout(
        Duration::from_secs(8),
        pool().get_or_start_for_file(path),
    )
    .await
    {
        Ok(Ok(c)) => c,
        _ => return None, // server 不在 PATH / 冷启动慢 → 静默（下次编辑再试）
    };

    let (diags, _supported) =
        match tokio::time::timeout(Duration::from_secs(3), client.diagnostics(path)).await {
            Ok(Ok(d)) => d,
            _ => return None, // 诊断超时：不 shutdown——池要保活给下一次编辑
        };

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
        // 逃生门路径：禁用开关下原样返回（快、确定）。
        // 真实降级路径（server 不在 PATH / 启动超时）由 e2e 测试覆盖——
        // find_on_path 修复后本机装有 rust-analyzer，这里若走真实路径
        // 会启动 LSP 等索引，把单测拖到分钟级。
        std::env::set_var("DTCODE_DISABLE_LSP_DIAG", "1");
        let out = attach_diagnostics(
            "tests/definitely-not-a-real-path/x.rs",
            "Replaced 1 occurrence(s)".into(),
        )
        .await;
        assert_eq!(out, "Replaced 1 occurrence(s)");
        std::env::remove_var("DTCODE_DISABLE_LSP_DIAG");
    }
}
