//! T3 read-tag registry 端到端（RFC batch9 阶段二）。
//!
//! read_file 登记与 edit_file 归属提示的完整链路：读 A → 拿 A 的 tag
//! 去改 B → 失配错误携带「这个 tag 属于 A」的 Ownership hint；同文件
//! 新 tag → 正常通过。进程级 registry 对并行测试安全（tag 依赖 path，
//! 不同路径不互扰）。

use dtcloud_code_core::tool::Tool;
use dtcloud_code_tool_builtin::all_builtins;
use serde_json::json;
use std::sync::Arc;
use tempfile::tempdir;

fn tool(name: &str) -> Arc<dyn Tool> {
    all_builtins(None, true)
        .into_iter()
        .find(|t| t.name() == name)
        .unwrap_or_else(|| panic!("工具 '{name}' 未在 all_builtins 中找到"))
}

/// 从 read_file 输出尾行解析 4-hex tag（尾行格式 `[content-tag:XXXX path:...]`）。
fn parse_tag(out: &str) -> String {
    let last = out.lines().last().expect("read_file 输出非空");
    last.split("content-tag:")
        .nth(1)
        .unwrap_or_else(|| panic!("尾行无 content-tag: {last}"))
        .split_whitespace()
        .next()
        .expect("content-tag 带 path 后缀")
        .to_string()
}

#[tokio::test]
async fn stale_edit_with_other_files_tag_gets_ownership_hint() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    tokio::fs::write(&a, "alpha\nbeta\n").await.unwrap();
    tokio::fs::write(&b, "one\ntwo\n").await.unwrap();

    // 读 A：A 的 tag 进入登记表。
    let out = tool("read_file")
        .execute(json!({ "path": a.to_string_lossy() }))
        .await
        .unwrap();
    let tag_a = parse_tag(&out);

    // 拿 A 的 tag 去改 B：失配 + 归属指认。
    let err = tool("edit_file")
        .execute(json!({
            "path": b.to_string_lossy(),
            "old_string": "one",
            "new_string": "ONE",
            "expect_tag": tag_a,
        }))
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("Ownership hint"), "{msg}");
    assert!(msg.contains("belongs to"), "{msg}");
    assert!(msg.contains("a.txt"), "{msg}");
    assert!(msg.contains("Re-read"), "{msg}");
    // B 未被改动。
    assert_eq!(tokio::fs::read_to_string(&b).await.unwrap(), "one\ntwo\n");
}

#[tokio::test]
async fn fresh_same_file_tag_still_edits_cleanly() {
    let dir = tempdir().unwrap();
    let c = dir.path().join("c.txt");
    tokio::fs::write(&c, "one\ntwo\n").await.unwrap();

    let out = tool("read_file")
        .execute(json!({ "path": c.to_string_lossy() }))
        .await
        .unwrap();
    let tag = parse_tag(&out);

    let ok = tool("edit_file")
        .execute(json!({
            "path": c.to_string_lossy(),
            "old_string": "one",
            "new_string": "ONE",
            "expect_tag": tag,
        }))
        .await
        .unwrap();
    assert!(ok.contains("Replaced"), "{ok}");
}
