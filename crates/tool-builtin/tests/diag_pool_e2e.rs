// 端到端真机验证 v3：which 修复 + 池化收益 + shutdown_all 全池收尾
use dtcloud_code_lsp::LspClientPool;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn pool() -> &'static LspClientPool {
    static POOL: OnceLock<LspClientPool> = OnceLock::new();
    POOL.get_or_init(LspClientPool::new)
}

/// rust-analyzer 是否真的可用：仅查 PATH 不够——rustup 的 shim 总在 PATH，
/// 但工具链未装 rust-analyzer 组件时启动即退出（"Unknown binary"）。
async fn rust_analyzer_usable() -> bool {
    let mut cmd = tokio::process::Command::new("rust-analyzer");
    cmd.arg("--version").kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
        Ok(Ok(out)) => out.status.success(),
        _ => false,
    }
}

#[tokio::test]
async fn pooled_lsp_starts_on_windows_and_reuses() {
    // 跳过条件：无可用 rust-analyzer（CI/未安装 LSP 组件的环境跳过而非挂掉）。
    if !rust_analyzer_usable().await {
        eprintln!("skip: rust-analyzer not usable (missing binary or rustup component)");
        return;
    }
    let dir = std::env::temp_dir().join(format!("dt-diag-e2e-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"dte2e\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("lib.rs"), "pub fn ok() -> usize { 1 }\n").unwrap();
    let file = src.join("lib.rs").to_str().unwrap().to_string();

    // 断言 1：find_on_path 修复——启动不再 program not found。
    let t0 = Instant::now();
    let _c1 = pool().get_or_start_for_file(&file).await.expect(
        "server must start (find_on_path fix); 'program not found' means the which bug is back",
    );
    let cold = t0.elapsed();
    eprintln!("cold start: {cold:?}");
    assert!(
        cold < Duration::from_secs(8),
        "cold start bounded: {cold:?}"
    );

    // 断言 2：池命中显著快（不 spawn）。
    let t1 = Instant::now();
    let c2 = pool().get_or_start_for_file(&file).await.expect("warm get");
    let warm = t1.elapsed();
    eprintln!("warm get: {warm:?}");
    assert!(warm < Duration::from_millis(500), "pool hit fast: {warm:?}");

    // 信息性（不断言）：冷索引诊断可能超时——设计内降级路径。
    match tokio::time::timeout(Duration::from_secs(6), c2.diagnostics(&file)).await {
        Ok(Ok((diags, _))) => eprintln!("diags (informational): {}", diags.len()),
        _ => eprintln!("diags: timed out on cold index — expected on fresh project"),
    }

    // 全池收尾（防子进程泄漏——测试二进制退出前必须显式关池）。
    pool().shutdown_all().await;
    let _ = std::fs::remove_dir_all(&dir);
}
