//! OS 沙箱（Windows restricted token + Low IL）bash 工具端到端测试。
//!
//! v1 已知限制：Git Bash 的 msys 运行时需在 \BaseNamedObjects 创建全局
//! 命名对象，Low IL 下启动即 fatal —— bash 工具以明确报错守卫（指引关闭
//! [sandbox].os），文件保护语义由 core::os_sandbox_win::behavior_tests 用
//! cmd 路径覆盖。msys 命名对象放行支持落地后，本文件用例应改回真实
//! bash 执行断言。

#![cfg(windows)]

use dtcloud_code_core::os_sandbox::{OsSandboxMode, OsSandboxPolicy};
use std::sync::Arc;

fn read_only_policy() -> OsSandboxPolicy {
    OsSandboxPolicy {
        mode: OsSandboxMode::ReadOnly,
        workspace_root: std::env::current_dir().unwrap_or_default(),
        extra_writable: vec![],
    }
}

/// msys 命名对象放行在本机是否生效。仅装 Git for Windows(无 MSYS2)的
/// 机器上 `\BaseNamedObjects` 没有 msys-* 对象可放行,受限 bash 起不来
/// (bash 工具以明确报错守卫)——这是 074a830 放行特性的环境前置缺失,
/// 不是回归;文件保护语义仍由 core::os_sandbox_win::behavior_tests 的
/// cmd 路径覆盖。此类机器上跳过真实 bash 断言。
fn msys_relaxation_available() -> bool {
    dtcloud_code_core::os_sandbox_msys::ensure_msys_relaxed()
}

#[tokio::test]
async fn windows_sandboxed_bash_runs_after_msys_relaxation() {
    if !msys_relaxation_available() {
        eprintln!(
            "skipping: no msys-* named objects to relax on this machine (Git-for-Windows-only?)"
        );
        return;
    }
    // msys 命名对象放行后，受限 bash 应真正可用：能执行、能收集输出
    let tools = dtcloud_code_tool_builtin::all_builtins_with_sandbox(
        None,
        true,
        Some(Arc::new(read_only_policy())),
        false,
    );
    let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
    let out = bash
        .execute(serde_json::json!({ "command": "echo msys-relaxed-alive" }))
        .await
        .expect("sandboxed bash must work after msys relaxation");
    assert!(out.contains("msys-relaxed-alive"), "out: {out}");
}

#[tokio::test]
async fn sandboxed_bash_still_executes_and_collects_output() {
    if !msys_relaxation_available() {
        eprintln!(
            "skipping: no msys-* named objects to relax on this machine (Git-for-Windows-only?)"
        );
        return;
    }
    let tools = dtcloud_code_tool_builtin::all_builtins_with_sandbox(
        None,
        true,
        Some(Arc::new(read_only_policy())),
        false,
    );
    let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
    let out = bash
        .execute(serde_json::json!({ "command": "echo sandbox-alive" }))
        .await
        .unwrap();
    assert!(out.contains("sandbox-alive"), "out: {out}");
}

#[tokio::test]
async fn read_only_bash_cannot_append_to_existing_medium_file() {
    if !msys_relaxation_available() {
        eprintln!(
            "skipping: no msys-* named objects to relax on this machine (Git-for-Windows-only?)"
        );
        return;
    }
    let fresh = tempfile::tempdir().unwrap();
    let medium = fresh.path().join("existing.txt");
    std::fs::write(&medium, "keep\n").unwrap();
    let tools = dtcloud_code_tool_builtin::all_builtins_with_sandbox(
        None,
        true,
        Some(Arc::new(read_only_policy())),
        false,
    );
    let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
    let out = bash
        .execute(serde_json::json!({
            "command": format!("echo bad >> '{}'", medium.display())
        }))
        .await
        .unwrap();
    assert!(out.contains("[exit code:"), "append must be denied: {out}");
    assert_eq!(std::fs::read_to_string(&medium).unwrap(), "keep\n");
}

#[tokio::test]
async fn workspace_write_sandboxed_bash_modifies_labeled_workspace_only() {
    if !msys_relaxation_available() {
        eprintln!(
            "skipping: no msys-* named objects to relax on this machine (Git-for-Windows-only?)"
        );
        return;
    }
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ws.path().join("src")).unwrap();
    std::fs::write(ws.path().join("src/a.txt"), "old\n").unwrap();
    std::fs::create_dir_all(ws.path().join(".git")).unwrap();
    std::fs::write(ws.path().join(".git/config"), "gitcfg\n").unwrap();

    let policy = OsSandboxPolicy {
        mode: OsSandboxMode::WorkspaceWrite,
        workspace_root: ws.path().to_path_buf(),
        extra_writable: vec![],
    };
    let tools = dtcloud_code_tool_builtin::all_builtins_with_sandbox(
        None,
        true,
        Some(Arc::new(policy)),
        false,
    );
    let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();

    // 标注根内：改既有 + 新建都行（真 bash）
    let out = bash
        .execute(serde_json::json!({
            "command": format!(
                "echo new >> '{}/src/a.txt' && echo made > '{}/src/b.txt'",
                ws.path().display(),
                ws.path().display()
            )
        }))
        .await
        .unwrap();
    assert!(
        !out.contains("[exit code:"),
        "labeled writes must succeed: {out}"
    );
    assert!(ws.path().join("src/b.txt").exists());

    // .git（保护基名，未打标）：追加既有文件必须被拒
    let out = bash
        .execute(serde_json::json!({
            "command": format!("echo bad >> '{}/.git/config'", ws.path().display())
        }))
        .await
        .unwrap();
    assert!(
        out.contains("[exit code:"),
        ".git write must be denied: {out}"
    );
    assert_eq!(
        std::fs::read_to_string(ws.path().join(".git/config")).unwrap(),
        "gitcfg\n"
    );
}
