//! 真实 rust-analyzer 集成冒烟（Batch 3 C3 验收）。
//!
//! `--ignored` 手动运行（需要本机 rust-analyzer + cargo）：
//! `cargo test -p dtcloud-code-tool-codegraph --test lsp_smoke -- --ignored --nocapture`
//!
//! 覆盖点：
//! - pull 诊断（textDocument/diagnostic）+ publishDiagnostics 推送缓存的
//!   合并路径——rust-analyzer 的 pull 只报 flycheck 结果，native 诊断靠推送；
//! - URI 形态归一化（RA 推 `file:///c:/...`，我们生成 `file://C:/...`）。

#[tokio::test]
#[ignore = "需要本机 rust-analyzer；冷启动跑 cargo check 需 ~10-20s"]
async fn diagnostic_real_rust_analyzer() {
    // 迷你 cargo 工程：rust-analyzer 需要文件挂载在 workspace 里才分析。
    let dir = std::env::temp_dir().join(format!("lsp-smoke-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname=\"smoke\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
    )
    .unwrap();
    let file = dir.join("src").join("main.rs");
    std::fs::write(
        &file,
        "fn main() { let x: i32 = \"str\"; undefined_fn(); }\n",
    )
    .unwrap();

    let server = dtcloud_code_lsp::detect::server_for_file(&file.to_string_lossy())
        .expect("rust-analyzer 应被探测到");
    let pool = dtcloud_code_lsp::pool::LspClientPool::new();
    let client = pool
        .get_or_start(&server, &file)
        .await
        .expect("启动 rust-analyzer");

    // 分析/检查冷启动需要时间：轮询重试（didSave 已在 diagnostics 内触发）。
    let mut items = Vec::new();
    for _ in 0..8 {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let (got, supported) = client
            .diagnostics(&file.to_string_lossy())
            .await
            .expect("diagnostic 查询");
        assert!(supported, "rust-analyzer 应支持 pull diagnostics");
        if !got.is_empty() {
            items = got;
            break;
        }
    }
    let dump = format!("{items:?}");
    assert!(
        dump.contains("E0308") || dump.contains("mismatched types"),
        "应有类型错误诊断: {dump}"
    );
    assert!(
        dump.contains("E0425") || dump.contains("cannot find"),
        "应有未定义函数诊断: {dump}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
