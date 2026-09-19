//! OS 沙箱（Linux landlock + seccomp）集成测试。
//!
//! 仅 Linux 执行（CI ubuntu-latest 自动跑；Windows/macOS 跳过——
//! 二期补 Windows restricted token）。经公共入口 `all_builtins_with_sandbox`
//! 装配 bash 工具并真实 spawn 子进程，验证 landlock 的文件写授权矩阵与
//! seccomp 的系统调用封禁。

#![cfg(target_os = "linux")]

use dtcloud_code_core::os_sandbox::{OsSandboxMode, OsSandboxPolicy};
use dtcloud_code_core::tool::Tool;
use std::sync::Arc;

async fn run(policy: &OsSandboxPolicy, command: &str) -> String {
    let tools = dtcloud_code_tool_builtin::all_builtins_with_sandbox(
        None,
        true,
        Some(Arc::new(policy.clone())),
        false,
    );
    let bash = tools
        .iter()
        .find(|t| t.name() == "bash")
        .expect("bash tool registered");
    bash.execute(serde_json::json!({ "command": command }))
        .await
        .expect("tool execute ok")
}

fn workspace_write_policy(
    workspace: &std::path::Path,
    extra: Vec<&std::path::Path>,
) -> OsSandboxPolicy {
    OsSandboxPolicy {
        mode: OsSandboxMode::WorkspaceWrite,
        workspace_root: workspace.to_path_buf(),
        extra_writable: extra.iter().map(|p| p.to_path_buf()).collect(),
    }
}

#[tokio::test]
async fn workspace_write_allows_workspace_and_tmp_but_not_outside() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();

    let policy = workspace_write_policy(workspace.path(), vec![]);

    // 工作区内可写
    let out = run(
        &policy,
        &format!("echo ws > {}", workspace.path().join("ok.txt").display()),
    )
    .await;
    assert!(
        !out.contains("[exit code:"),
        "workspace write must succeed: {out}"
    );
    assert!(workspace.path().join("ok.txt").exists());

    // /tmp 可写（构建/脚本工具依赖）
    let out = run(&policy, "echo tmp-ok > /tmp/dt-os-sandbox-test").await;
    assert!(
        !out.contains("[exit code:"),
        "/tmp write must succeed: {out}"
    );

    // 工作区外的用户可写目录不可写（无沙箱时本可成功——OS 强制的关键断言）
    let out = run(
        &policy,
        &format!("echo bad > {}", outside.path().join("deny.txt").display()),
    )
    .await;
    assert!(
        out.contains("[exit code:") && out.to_lowercase().contains("denied"),
        "write outside workspace must be denied by landlock: {out}"
    );
    assert!(!outside.path().join("deny.txt").exists());
}

#[tokio::test]
async fn protected_basenames_stay_read_only_inside_workspace() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join(".git")).unwrap();
    std::fs::write(workspace.path().join(".git/config"), "").unwrap();
    std::fs::create_dir_all(workspace.path().join("src")).unwrap();

    let policy = workspace_write_policy(workspace.path(), vec![]);

    let out = run(
        &policy,
        &format!(
            "echo bad > {}",
            workspace.path().join(".git/attack").display()
        ),
    )
    .await;
    assert!(
        out.contains("[exit code:"),
        "write into .git must be denied (protected basename): {out}"
    );

    // 工作区普通子目录仍可写（保护基名存在时的枚举授权路径生效）
    let out = run(
        &policy,
        &format!("echo ok > {}", workspace.path().join("src/a.txt").display()),
    )
    .await;
    assert!(
        !out.contains("[exit code:"),
        "src write must succeed: {out}"
    );
}

#[tokio::test]
async fn extra_writable_roots_are_honored() {
    let workspace = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();

    let policy = workspace_write_policy(workspace.path(), vec![shared.path()]);

    let out = run(
        &policy,
        &format!("echo ok > {}", shared.path().join("shared.txt").display()),
    )
    .await;
    assert!(
        !out.contains("[exit code:"),
        "extra writable root must be writable: {out}"
    );
}

#[tokio::test]
async fn read_everywhere_is_allowed() {
    let workspace = tempfile::tempdir().unwrap();
    let policy = workspace_write_policy(workspace.path(), vec![]);

    let out = run(&policy, "cat /etc/passwd > /dev/null && echo read-ok").await;
    assert!(
        out.contains("read-ok"),
        "reading system files must stay allowed: {out}"
    );
}

#[tokio::test]
async fn read_only_mode_blocks_all_writes() {
    let workspace = tempfile::tempdir().unwrap();
    let policy = OsSandboxPolicy {
        mode: OsSandboxMode::ReadOnly,
        workspace_root: workspace.path().to_path_buf(),
        extra_writable: vec![],
    };

    let out = run(
        &policy,
        &format!("echo bad > {}", workspace.path().join("ro.txt").display()),
    )
    .await;
    assert!(
        out.contains("[exit code:"),
        "read_only must deny workspace writes: {out}"
    );
    let out = run(&policy, "echo bad > /tmp/dt-os-sandbox-ro").await;
    assert!(
        out.contains("[exit code:"),
        "read_only must deny /tmp writes: {out}"
    );
}

#[tokio::test]
async fn seccomp_blocks_namespace_and_mount_syscalls() {
    let workspace = tempfile::tempdir().unwrap();
    let policy = workspace_write_policy(workspace.path(), vec![]);

    // unshare 被封（EPERM）——防止子进程逃进新 namespace 规避隔离
    let out = run(&policy, "unshare --user true").await;
    assert!(
        out.contains("[exit code:")
            && (out.contains("not permitted") || out.to_lowercase().contains("denied")),
        "unshare must be blocked by seccomp: {out}"
    );

    // mount 被封（`|| true` 只吞退出码，stderr 文案仍可见）
    let out = run(&policy, "mount -t tmpfs tmpfs /mnt || true").await;
    assert!(
        out.contains("not permitted") || out.to_lowercase().contains("denied"),
        "mount must be blocked by seccomp: {out}"
    );
}
