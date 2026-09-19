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

#[tokio::test]
async fn windows_sandbox_bash_reports_msys_limitation_clearly() {
    let tools = dtcloud_code_tool_builtin::all_builtins_with_sandbox(
        None,
        true,
        Some(Arc::new(read_only_policy())),
        false,
    );
    let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
    let err = bash
        .execute(serde_json::json!({ "command": "echo hi" }))
        .await
        .expect_err("msys-incompatible environment must surface an error");
    let msg = err.to_string();
    assert!(
        msg.contains("msys") && msg.contains("[sandbox].os"),
        "error should explain the limitation and the escape hatch: {msg}"
    );
}

#[tokio::test]
#[ignore = "msys 命名对象放行支持落地后启用：断言受限 bash 可执行且收集输出"]
async fn sandboxed_bash_still_executes_and_collects_output() {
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
#[ignore = "同上：read_only 下 bash 追加既有 Medium 文件必须被拒"]
async fn read_only_bash_cannot_append_to_existing_medium_file() {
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
