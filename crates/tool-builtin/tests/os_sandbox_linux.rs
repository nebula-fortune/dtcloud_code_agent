//! OS 沙箱（Linux landlock + seccomp）集成测试。
//!
//! 仅 Linux 执行（CI ubuntu-latest 自动跑；Windows/macOS 跳过——
//! 二期补 Windows restricted token）。经公共入口 `all_builtins_with_sandbox`
//! 装配 bash 工具并真实 spawn 子进程，验证 landlock 的文件写授权矩阵与
//! seccomp 的系统调用封禁。
//!
//! 三点测试工程约束（本文件曾在 Linux 下从未编译运行，首轮修好后记录）：
//! 1. **全文件串行**：策略把整个 `std::env::temp_dir()` 授予写权限，而
//!    `tempfile::tempdir()` 也在临时目录下建目录。若重定向用例与其他用例
//!    并行，后者的 tempdir 会落在前者的授予树里、随其 Drop 被删——spawn
//!    目录消失即失败。所有用例共享一把 Mutex 串行（总量 ~50ms，不值得更细）。
//! 2. **TMPDIR 重定向**：工作区与"授予的临时根"必须分离，"工作区外拒绝/
//!    保护基名"用例的前提才成立（见 `redirect_locked`）。
//! 3. **断言不匹配 locale 文案**：中文 locale 下 bash 报"权限不够"而非
//!    "Permission denied"，拒绝类断言只看 `[exit code:` 与目标文件未产生。

#![cfg(target_os = "linux")]

use dtcloud_code_core::os_sandbox::{OsSandboxMode, OsSandboxPolicy};
use std::path::Path;

async fn run(policy: &OsSandboxPolicy, command: &str) -> String {
    let tools = dtcloud_code_tool_builtin::all_builtins_with_sandbox(
        None,
        true,
        Some(std::sync::Arc::new(policy.clone())),
        false,
    );
    let bash = tools
        .iter()
        .find(|t| t.name() == "Bash")
        .expect("bash tool registered");
    bash.execute(serde_json::json!({ "command": command }))
        .await
        .expect("tool execute ok")
}

fn workspace_write_policy(workspace: &Path, extra: Vec<&Path>) -> OsSandboxPolicy {
    OsSandboxPolicy {
        mode: OsSandboxMode::WorkspaceWrite,
        workspace_root: workspace.to_path_buf(),
        extra_writable: extra.iter().map(|p| p.to_path_buf()).collect(),
    }
}

/// 见模块文档第 1 条：全文件串行锁。tokio Mutex——async 用例的 guard
/// 必然跨 `.await` 持有（clippy await_holding_lock 拒绝 std 版）。
static TMPDIR_GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn lock_all() -> tokio::sync::MutexGuard<'static, ()> {
    TMPDIR_GUARD.lock().await
}

/// RAII：把 TMPDIR 指到 `tmp_root`，Drop 时恢复原值（panic 安全）。
/// 调用方须已持 `TMPDIR_GUARD`（不自取锁，Mutex 不可重入）。
struct TmpDirRedirect {
    prev: Option<std::ffi::OsString>,
}

impl TmpDirRedirect {
    fn redirect_locked(tmp_root: &Path) -> Self {
        std::fs::create_dir_all(tmp_root).expect("create granted-tmp dir");
        let prev = std::env::var_os("TMPDIR");
        std::env::set_var("TMPDIR", tmp_root);
        Self { prev }
    }
}

impl Drop for TmpDirRedirect {
    fn drop(&mut self) {
        match self.prev.take() {
            Some(v) => std::env::set_var("TMPDIR", v),
            None => std::env::remove_var("TMPDIR"),
        }
    }
}

#[tokio::test]
async fn workspace_write_allows_workspace_and_tmp_but_not_outside() {
    let _guard = lock_all().await;
    let base = tempfile::tempdir().unwrap();
    let ws = base.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let outside = base.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let _redirect = TmpDirRedirect::redirect_locked(&base.path().join("granted-tmp"));

    let policy = workspace_write_policy(&ws, vec![]);

    // 工作区内可写
    let out = run(
        &policy,
        &format!("echo ws > {}", ws.join("ok.txt").display()),
    )
    .await;
    assert!(
        !out.contains("[exit code:"),
        "workspace write must succeed: {out}"
    );
    assert!(ws.join("ok.txt").exists());

    // 授予的临时目录可写（构建/脚本工具依赖）
    let tmp_probe = std::env::temp_dir().join("dt-os-sandbox-test");
    let out = run(&policy, &format!("echo tmp-ok > {}", tmp_probe.display())).await;
    assert!(
        !out.contains("[exit code:"),
        "granted tmp write must succeed: {out}"
    );
    let _ = std::fs::remove_file(&tmp_probe);

    // 工作区外的用户可写目录不可写（无沙箱时本可成功——OS 强制的关键断言；
    // 拒绝文案随 locale 变化，以退出码 + 文件未产生为准）
    let out = run(
        &policy,
        &format!("echo bad > {}", outside.join("deny.txt").display()),
    )
    .await;
    assert!(
        out.contains("[exit code:"),
        "write outside workspace must be denied by landlock: {out}"
    );
    assert!(!outside.join("deny.txt").exists());
}

#[tokio::test]
async fn protected_basenames_stay_read_only_inside_workspace() {
    let _guard = lock_all().await;
    let base = tempfile::tempdir().unwrap();
    let ws = base.path().join("ws");
    std::fs::create_dir_all(ws.join(".git")).unwrap();
    std::fs::write(ws.join(".git/config"), "").unwrap();
    std::fs::create_dir_all(ws.join("src")).unwrap();
    let _redirect = TmpDirRedirect::redirect_locked(&base.path().join("granted-tmp"));

    let policy = workspace_write_policy(&ws, vec![]);

    let out = run(
        &policy,
        &format!("echo bad > {}", ws.join(".git/attack").display()),
    )
    .await;
    assert!(
        out.contains("[exit code:"),
        "write into .git must be denied (protected basename): {out}"
    );

    // 工作区普通子目录仍可写（保护基名存在时的枚举授权路径生效）
    let out = run(
        &policy,
        &format!("echo ok > {}", ws.join("src/a.txt").display()),
    )
    .await;
    assert!(
        !out.contains("[exit code:"),
        "src write must succeed: {out}"
    );
}

#[tokio::test]
async fn extra_writable_roots_are_honored() {
    let _guard = lock_all().await;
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
    let _guard = lock_all().await;
    let workspace = tempfile::tempdir().unwrap();
    let policy = workspace_write_policy(workspace.path(), vec![]);

    // 注意不要重定向到 /dev/null——那是一次写操作，会被写限制策略拒绝
    let out = run(&policy, "grep -q root /etc/passwd && echo read-ok").await;
    assert!(
        out.contains("read-ok"),
        "reading system files must stay allowed: {out}"
    );
}

#[tokio::test]
async fn read_only_mode_blocks_all_writes() {
    let _guard = lock_all().await;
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
    let _guard = lock_all().await;
    let workspace = tempfile::tempdir().unwrap();
    let policy = workspace_write_policy(workspace.path(), vec![]);

    // unshare 被封（EPERM）——防止子进程逃进新 namespace 规避隔离。
    // 无 root 时 user namespace 本可成功，因此非零退出码即证明被封。
    let out = run(&policy, "unshare --user true").await;
    assert!(
        out.contains("[exit code:"),
        "unshare must be blocked by seccomp: {out}"
    );

    // mount 被封：非零退出码为准（stderr 文案随 locale 本地化，不可匹配）
    let out = run(&policy, "mount -t tmpfs tmpfs /mnt").await;
    assert!(
        out.contains("[exit code:"),
        "mount must be blocked by seccomp: {out}"
    );
}

/// 非沙箱对照：确认 TMPDIR 重定向协议（set → 恢复）在持锁采样下成立。
#[tokio::test]
async fn tmpdir_redirect_restores_env() {
    let _guard = lock_all().await;
    let base = tempfile::tempdir().unwrap();
    let tmp_root = base.path().join("granted-tmp");
    let before: Option<std::path::PathBuf> =
        std::env::var_os("TMPDIR").map(std::path::PathBuf::from);
    {
        let _redirect = TmpDirRedirect::redirect_locked(&tmp_root);
        assert!(std::env::temp_dir().ends_with("granted-tmp"));
    }
    let after: Option<std::path::PathBuf> =
        std::env::var_os("TMPDIR").map(std::path::PathBuf::from);
    assert_eq!(before, after, "TMPDIR must be restored after redirect");
}
