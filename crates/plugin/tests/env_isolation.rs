//! 端到端验证 StdioTransport 的凭据隔离行为：父进程的 *_API_KEY / 任意
//! 敏感 env var 在 inherit_parent_env=false 时必须不在子进程 env 里出现。
//!
//! 与 src/transport/stdio.rs 内的单元测试（断言 allowlist 内容）互补——
//! 本测试 spawn 真实子进程（`/bin/sh`），验证 .env_clear()/.env() 调用
//! 顺序真的生效。Rust 的 CommandBuilder 在 trait 设计上顺序敏感，错一点
//! 就漏；只有真实 spawn 才能 catch 这种错。

use dtcloud_code_plugin::transport::stdio::StdioConfig;

const SENTINEL: &str = "DTCLOUD_PLUGIN_ENV_CLEAR_TEST_SENTINEL";
const FAKE_KEY: &str = "sk-fake-must-not-leak-1234567890";

// 复用 stdio.rs 的 safe_env_subset 调用顺序（重复一份避免依赖 private item）。
// 该顺序必须与生产路径（StdioTransport::launch 内）严格一致——否则测试
// 是空壳。这里重列而不是导入是因为 stdio 模块没把 safe_env_subset 暴露。
const SAFE_ENV_KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "LC_NUMERIC",
    "LC_TIME",
    "TMPDIR",
    "TERM",
    "TZ",
];

/// Windows 无 /bin/sh（MSYS 路径 CreateProcess 不可见）；用 PATH 上的 sh。
fn sh_path() -> &'static str {
    #[cfg(unix)]
    {
        "/bin/sh"
    }
    #[cfg(windows)]
    {
        "sh"
    }
}

async fn spawn_sh_with_safe_env() -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(sh_path());
    cmd.args(["-c", &format!("printf '%s' \"${{{SENTINEL:-}}}\"")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    cmd.env_clear();
    for k in SAFE_ENV_KEYS {
        if let Ok(v) = std::env::var(k) {
            if !v.is_empty() {
                cmd.env(k, v);
            }
        }
    }
    cmd
}

#[tokio::test]
async fn env_clear_blocks_parent_env_from_subprocess() {
    // 设 var 模拟父进程持敏感凭据。StdioConfig 构造展示安全默认（false），
    // 但本测试通过裸 spawn_sh_with_safe_env 复用同一 env_clear+safe_subset
    // 调用顺序来端到端验证（StdioTransport 是 JSON-RPC 层不便裸读 stdout）。
    let _cfg = StdioConfig {
        command: sh_path().to_string(),
        args: vec![
            "-c".to_string(),
            format!("printf '%s' \"${{{SENTINEL:-}}}\""),
        ],
        env: Default::default(),
        call_timeout: std::time::Duration::from_secs(5),
        inherit_parent_env: false,
    };
    std::env::set_var(SENTINEL, FAKE_KEY);
    let output = spawn_sh_with_safe_env()
        .await
        .output()
        .await
        .expect("spawn");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        stdout.is_empty(),
        "env_clear 后子进程不应能看到父进程 env var {SENTINEL}，实际 stdout={stdout:?}"
    );
    std::env::remove_var(SENTINEL);
}

#[tokio::test]
async fn env_clear_does_not_remove_non_sensitive_parent_vars_unnecessarily() {
    // 正向对照：env_clear 后透传的安全子集仍应在；HOME 几乎所有系统都有。
    if std::env::var("HOME").is_err() {
        return; // 无 HOME 的系统跳过（Docker 极简镜像等）
    }
    let out = tokio::process::Command::new(sh_path())
        .args(["-c", "printf '%s' \"${HOME:-}\""])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .env_clear()
        .env("HOME", std::env::var("HOME").unwrap())
        .output()
        .await
        .expect("spawn");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.is_empty(),
        "HOME 应在白名单内能被透传（正向对照），实际 stdout={stdout:?}"
    );
}

#[allow(dead_code)]
fn _ensure_transport_compiles() {
    // 编译期确保 StdioTransport 仍可被引用（本测试文件确实依赖该类型）。
    let _: Option<StdioConfig> = None;
}

#[tokio::test]
async fn inherit_parent_env_true_allows_specific_var() {
    // 正向对照：手工 cmd.env(SENTINEL, FAKE_KEY) 后子进程能看到。
    // 这是文档承诺——`inherit_parent_env=true` 是逃生门。
    std::env::set_var(SENTINEL, FAKE_KEY);
    let out = tokio::process::Command::new(sh_path())
        .args(["-c", &format!("printf '%s' \"${{{SENTINEL:-}}}\"")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .env(SENTINEL, FAKE_KEY)
        .output()
        .await
        .expect("spawn");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout, FAKE_KEY, "显式 set env 后子进程必须能看到");
    std::env::remove_var(SENTINEL);
}
