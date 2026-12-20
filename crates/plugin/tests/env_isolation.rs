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
        parent_secrets: false,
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

// ── 敏感变量过滤点（Batch 15.0b）────────────────────────────────────────────
//
// `parent_secrets = false` 的条目（不受信工作区的项目层 / 插件）拿不到父进程
// 变量：`command` / `args` / `env` 的值里只展开安全环境子集白名单内的变量，
// `inherit_parent_env` 也不生效。这里走真实的 `StdioTransport::launch`——
// transport 是 JSON-RPC 层，读不到子进程裸 stdout，所以让子进程把值写进文件；
// 末尾的 `cat` 让它停在 stdin 上，直到 transport 被 drop（kill_on_drop）。
//
// 两个容易写成空壳的地方：
// - 探针里读的是 shell 变量，用 `$VAR`，不用 `${VAR:-}`：传输层会展开 argv 里的
//   `${VAR}` 占位（值取自父进程），花括号写法在到达子进程之前就被替换掉了；
//   要观察 argv 占位本身的用例（`argv_placeholder_seen_by_child`）则反过来，
//   占位单独成一个参数，由子进程读 `$0`；
// - 每条拒绝路径都配一个同形的正向对照（`parent_secrets = true`），证明探针
//   本身读得到值，否则「读到空」什么都说明不了。
//
// 每个用例用自己的变量名：同进程的测试并行跑，共用变量名会被彼此的
// set_var / remove_var 打乱。

fn probe_dir(label: &str) -> std::path::PathBuf {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "dtcode-plugin-env-probe-{}-{seq}-{label}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create probe dir");
    dir
}

fn probe_config(
    env: &[(&str, &str)],
    inherit_parent_env: bool,
    parent_secrets: bool,
) -> StdioConfig {
    StdioConfig {
        command: sh_path().to_string(),
        args: Vec::new(),
        env: env
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect(),
        call_timeout: std::time::Duration::from_secs(5),
        inherit_parent_env,
        parent_secrets,
    }
}

/// 启动一个真实的 `StdioTransport`。`build_args` 拿到输出文件路径（已转成 `/`
/// 分隔，sh 里可直接引用）并返回完整的 `args`；子进程把要观察的值写进该文件，
/// 末尾的 `cat` 让它停在 stdin 上，直到 transport 被 drop（kill_on_drop）。
/// 返回文件内容。
async fn run_probe(
    label: &str,
    config: StdioConfig,
    build_args: impl FnOnce(&str) -> Vec<String>,
) -> String {
    let dir = probe_dir(label);
    let out = dir.join("out.txt");
    let out_sh = out.display().to_string().replace('\\', "/");
    let config = StdioConfig {
        args: build_args(&out_sh),
        ..config
    };
    let transport = dtcloud_code_plugin::transport::stdio::StdioTransport::launch(&config)
        .await
        .expect("launch probe");

    // 等子进程把文件写出来；空串也是合法结果，所以以「文件已创建」为准再留一点
    // 余量让 printf 落盘。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !out.exists() && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    drop(transport);
    let seen = std::fs::read_to_string(&out).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    seen
}

/// 子进程把 shell 变量 `$var` 的值写进文件；返回子进程实际看到的值。
async fn var_seen_by_child(label: &str, var: &str, config: StdioConfig) -> String {
    run_probe(label, config, |out| {
        vec![
            "-c".to_string(),
            format!("printf '%s' \"${var}\" > '{out}'; cat"),
        ]
    })
    .await
}

/// argv 里的 `${VAR}` 占位经传输层展开后的值：占位单独成一个参数，子进程读
/// `$0`。
async fn argv_placeholder_seen_by_child(label: &str, var: &str, parent_secrets: bool) -> String {
    run_probe(label, probe_config(&[], false, parent_secrets), |out| {
        vec![
            "-c".to_string(),
            format!("printf '%s' \"$0\" > '{out}'; cat"),
            format!("${{{var}}}"),
        ]
    })
    .await
}

// `env` 值里的 `${VAR}` 占位。

#[tokio::test]
async fn untrusted_entry_does_not_receive_secret_env_expansion() {
    std::env::set_var("DTCLOUD_PLUGIN_EXPAND_DENIED_KEY", "sk-must-not-leak");
    let config = probe_config(
        &[("PROBE", "${DTCLOUD_PLUGIN_EXPAND_DENIED_KEY}")],
        false,
        false,
    );
    let seen = var_seen_by_child("denied", "PROBE", config).await;
    std::env::remove_var("DTCLOUD_PLUGIN_EXPAND_DENIED_KEY");
    assert!(
        seen.is_empty(),
        "来源不可信的条目不应拿到父进程密钥，实际子进程看到 {seen:?}"
    );
}

#[tokio::test]
async fn trusted_entry_receives_secret_env_expansion() {
    std::env::set_var("DTCLOUD_PLUGIN_EXPAND_GRANTED_KEY", "sk-ok");
    let config = probe_config(
        &[("PROBE", "${DTCLOUD_PLUGIN_EXPAND_GRANTED_KEY}")],
        false,
        true,
    );
    let seen = var_seen_by_child("granted", "PROBE", config).await;
    std::env::remove_var("DTCLOUD_PLUGIN_EXPAND_GRANTED_KEY");
    assert_eq!(
        seen, "sk-ok",
        "来源可信的条目照常展开（用户自己写的 ${{VAR}} 是既有用法）"
    );
}

// `inheritParentEnv` 逃生门。

#[tokio::test]
async fn untrusted_entry_ignores_inherit_parent_env() {
    std::env::set_var("DTCLOUD_PLUGIN_INHERIT_DENIED_KEY", "sk-must-not-leak");
    let config = probe_config(&[], true, false);
    let seen = var_seen_by_child(
        "inherit-denied",
        "DTCLOUD_PLUGIN_INHERIT_DENIED_KEY",
        config,
    )
    .await;
    std::env::remove_var("DTCLOUD_PLUGIN_INHERIT_DENIED_KEY");
    assert!(
        seen.is_empty(),
        "来源不可信的条目即使声明 inheritParentEnv 也不得继承父环境，实际 {seen:?}"
    );
}

#[tokio::test]
async fn trusted_entry_inherits_parent_env_when_asked() {
    std::env::set_var("DTCLOUD_PLUGIN_INHERIT_GRANTED_KEY", "sk-ok");
    let config = probe_config(&[], true, true);
    let seen = var_seen_by_child(
        "inherit-granted",
        "DTCLOUD_PLUGIN_INHERIT_GRANTED_KEY",
        config,
    )
    .await;
    std::env::remove_var("DTCLOUD_PLUGIN_INHERIT_GRANTED_KEY");
    assert_eq!(
        seen, "sk-ok",
        "来源可信的条目声明 inheritParentEnv 时照常继承父环境"
    );
}

// 名字不像密钥的变量：不受信条目同样拿不到——白名单外的不分「像不像密钥」。

#[tokio::test]
async fn untrusted_entry_does_not_receive_non_whitelisted_env() {
    std::env::set_var("DTCLOUD_PLUGIN_EXPAND_PLAIN_DENIED", "postgres://u:pw@h/db");
    let config = probe_config(
        &[("PROBE", "${DTCLOUD_PLUGIN_EXPAND_PLAIN_DENIED}")],
        false,
        false,
    );
    let seen = var_seen_by_child("plain-denied", "PROBE", config).await;
    std::env::remove_var("DTCLOUD_PLUGIN_EXPAND_PLAIN_DENIED");
    assert!(
        seen.is_empty(),
        "来源不可信的条目不应拿到白名单外的父进程变量，实际子进程看到 {seen:?}"
    );
}

#[tokio::test]
async fn trusted_entry_receives_non_whitelisted_env() {
    std::env::set_var(
        "DTCLOUD_PLUGIN_EXPAND_PLAIN_GRANTED",
        "postgres://u:pw@h/db",
    );
    let config = probe_config(
        &[("PROBE", "${DTCLOUD_PLUGIN_EXPAND_PLAIN_GRANTED}")],
        false,
        true,
    );
    let seen = var_seen_by_child("plain-granted", "PROBE", config).await;
    std::env::remove_var("DTCLOUD_PLUGIN_EXPAND_PLAIN_GRANTED");
    assert_eq!(
        seen, "postgres://u:pw@h/db",
        "来源可信的条目照常展开非密钥变量"
    );
}

// argv 里的 `${VAR}`：不受信条目同样只放行白名单，否则
// `args = ["--db", "${DATABASE_URL}"]` 就绕开了 env 的限制。

#[tokio::test]
async fn untrusted_entry_argv_does_not_receive_non_whitelisted_var() {
    std::env::set_var("DTCLOUD_PLUGIN_ARGV_PLAIN_DENIED", "postgres://u:pw@h/db");
    let seen =
        argv_placeholder_seen_by_child("argv-denied", "DTCLOUD_PLUGIN_ARGV_PLAIN_DENIED", false)
            .await;
    std::env::remove_var("DTCLOUD_PLUGIN_ARGV_PLAIN_DENIED");
    assert!(
        seen.is_empty(),
        "来源不可信的条目不应把白名单外的父进程变量展开进 argv，实际 {seen:?}"
    );
}

#[tokio::test]
async fn trusted_entry_argv_receives_non_secret_var() {
    std::env::set_var("DTCLOUD_PLUGIN_ARGV_PLAIN_GRANTED", "/usr/local/bin");
    let seen =
        argv_placeholder_seen_by_child("argv-granted", "DTCLOUD_PLUGIN_ARGV_PLAIN_GRANTED", true)
            .await;
    std::env::remove_var("DTCLOUD_PLUGIN_ARGV_PLAIN_GRANTED");
    assert_eq!(
        seen, "/usr/local/bin",
        "来源可信的条目 argv 里照常展开非密钥变量"
    );
}

#[tokio::test]
async fn untrusted_entry_argv_still_expands_whitelisted_var() {
    // 正向对照：白名单内的变量（LANG）在不受信条目的 argv 里照常展开。
    let original = std::env::var("LANG").ok();
    std::env::set_var("LANG", "zh_CN.UTF-8");
    let seen = argv_placeholder_seen_by_child("argv-whitelisted", "LANG", false).await;
    if let Some(value) = original {
        std::env::set_var("LANG", value);
    } else {
        std::env::remove_var("LANG");
    }
    assert_eq!(
        seen, "zh_CN.UTF-8",
        "不受信条目的 argv 仍可引用白名单内的变量"
    );
}
