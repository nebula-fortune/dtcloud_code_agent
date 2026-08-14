#[cfg(unix)]
#[test]
fn task_run_subprocess_exits_after_sigint() {
    use std::fs;
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    let home = tempfile::TempDir::new().unwrap();
    let config_dir = home.path().join(".dtcloud-code");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(
        config_dir.join("config.toml"),
        r#"default_model = "test"

[[providers]]
name = "test"
kind = "openai"
base_url = "http://127.0.0.1:1"
model = "test"
api_key = "test"
api_key_env = ""
"#,
    )
    .unwrap();

    let task_id = "ctrl-c-regression-test";
    let tasks_dir = home.path().join(".dtcode-task-queue").join("tasks");
    fs::create_dir_all(&tasks_dir).unwrap();
    fs::write(
        tasks_dir.join(format!("{task_id}.json")),
        r#"{"payload":{"task":"wait for cancellation"},"parent_id":"root"}"#,
    )
    .unwrap();

    // 必须用编译期 env!()：Cargo 1.94 之前 CARGO_BIN_EXE_* 只在编译集成测试时
    // 注入，运行期 std::env::var() 读不到（本仓 rust-toolchain 钉在 1.88）。
    let exe = env!("CARGO_BIN_EXE_dtcode");
    let mut child = Command::new(exe)
        .args(["task-run", "--task-id", task_id])
        .env("HOME", home.path())
        .current_dir(home.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child_stderr = child.stderr.take().unwrap();
    let stderr_reader = thread::spawn(move || {
        let mut stderr = String::new();
        child_stderr.read_to_string(&mut stderr).unwrap();
        stderr
    });

    // registry.db 在 Ctrl-C handler 安装后创建。等待这个就绪信号，避免在
    // 较慢的 CI 主机上过早发送 SIGINT，导致信号在 handler 生效前丢失。
    let registry_path = home.path().join(".dtcode-task-queue/registry.db");
    let ready_deadline = Instant::now() + Duration::from_secs(5);
    while !registry_path.exists() {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("task-run exited before becoming ready: {status}");
        }
        if Instant::now() >= ready_deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("task-run did not become ready");
        }
        thread::sleep(Duration::from_millis(20));
    }

    let signal = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(signal.success());

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let stderr = stderr_reader.join().unwrap();
            panic!("task-run did not exit after Ctrl-C; stderr: {stderr}");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let stderr = stderr_reader.join().unwrap();
    assert!(
        stderr.contains("任务取消信号已接收"),
        "task-run 未确认取消信号: {stderr}"
    );
    assert!(
        !stderr.contains("panicked at"),
        "task-run panicked: {stderr}"
    );
    assert!(
        !config_dir.join(".last-self-update-check").exists(),
        "task-run 不应触发后台自更新检查"
    );
}
