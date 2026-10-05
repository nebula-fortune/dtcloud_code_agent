//! 文件系统工具端到端集成测试。
//!
//! 通过公共入口 `all_builtins(None, true)` 获取工具集，按 name 查找各工具，
//! 在真实磁盘的临时目录上验证 write_file / read_file / edit_file /
//! move_file / ls 之间的协作行为。这是模块私有 struct 之外唯一可用的
//! 黑盒调用路径，能覆盖注册 → dispatch → execute 的完整链路。

use dtcloud_code_core::tool::Tool;
use dtcloud_code_tool_builtin::all_builtins;
use serde_json::json;
use std::sync::Arc;

/// 从 `all_builtins` 返回的工具集中按名字取出一个工具。
fn tool(name: &str) -> Arc<dyn Tool> {
    // 禁用写后 LSP 反馈环：本套件的 .rs fixture 会触发池化 rust-analyzer
    // 对整个仓库冷启动索引（同步盘上分钟级），其 reader 阻塞任务会卡死
    // tokio runtime 的 Drop，cargo 等不到进程退出（全量门禁挂死的根因，
    // 2026-10-05 实测复现）。这里只测 fs 协作；LSP 环路在 crates/lsp 有
    // 自己的 mock 套件。DTCODE_DISABLE_LSP_DIAG 是 diag_feedback 的显式
    // 测试逃生门（见该模块文档）。
    std::env::set_var("DTCODE_DISABLE_LSP_DIAG", "1");
    all_builtins(None, true)
        .into_iter()
        .find(|t| t.name() == name)
        .unwrap_or_else(|| panic!("工具 '{name}' 未在 all_builtins 中找到"))
}

#[tokio::test]
async fn write_creates_file_and_missing_parent_dirs_then_read_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    // 父目录 deep/nested/ 尚不存在，write_file 应自动创建。
    let path = dir.path().join("deep/nested/file.txt");

    let out = tool("write_file")
        .execute(json!({
            "path": path.to_str().unwrap(),
            "content": "hello integration",
        }))
        .await
        .expect("write_file 应成功");
    assert!(out.contains("Wrote 17 bytes"), "返回信息不符: {out}");

    // read_file 读回内容应一致（read_file 会加行号前缀）。
    let read_out = tool("read_file")
        .execute(json!({ "path": path.to_str().unwrap() }))
        .await
        .expect("read_file 应成功");
    assert!(
        read_out.contains("hello integration"),
        "读回内容缺失: {read_out}"
    );
}

#[tokio::test]
async fn write_overwrites_existing_file_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("overwrite.txt");

    tool("write_file")
        .execute(json!({
            "path": path.to_str().unwrap(),
            "content": "first version",
        }))
        .await
        .unwrap();
    tool("write_file")
        .execute(json!({
            "path": path.to_str().unwrap(),
            "content": "second version",
        }))
        .await
        .unwrap();

    let read_out = tool("read_file")
        .execute(json!({ "path": path.to_str().unwrap() }))
        .await
        .unwrap();
    assert!(read_out.contains("second version"));
    assert!(!read_out.contains("first version"));
}

#[tokio::test]
async fn edit_file_replaces_exact_unique_fragment_in_written_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("editable.txt");

    // 先用 write_file 建立初始内容（模拟真实 agent 工作流）。
    tool("write_file")
        .execute(json!({
            "path": path.to_str().unwrap(),
            "content": "fn main() {\n    println!(\"old\");\n}\n",
        }))
        .await
        .unwrap();

    let out = tool("edit_file")
        .execute(json!({
            "path": path.to_str().unwrap(),
            "old_string": "println!(\"old\")",
            "new_string": "println!(\"new\")",
        }))
        .await
        .expect("edit_file 应成功");
    assert!(out.contains("Replaced 1 occurrence"), "返回信息不符: {out}");

    // 用 read_file 确认磁盘上确实改了。
    let read_out = tool("read_file")
        .execute(json!({ "path": path.to_str().unwrap() }))
        .await
        .unwrap();
    assert!(read_out.contains("println!(\"new\")"));
    assert!(!read_out.contains("println!(\"old\")"));
}

#[tokio::test]
async fn edit_file_ambiguous_without_replace_all_errors_and_leaves_file_intact() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ambig.txt");
    tool("write_file")
        .execute(json!({
            "path": path.to_str().unwrap(),
            "content": "foo foo foo\n",
        }))
        .await
        .unwrap();

    let err = tool("edit_file")
        .execute(json!({
            "path": path.to_str().unwrap(),
            "old_string": "foo",
            "new_string": "bar",
        }))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("found 3 times"),
        "应报多处匹配错误: {err}"
    );

    // 文件不应被改动。
    let read_out = tool("read_file")
        .execute(json!({ "path": path.to_str().unwrap() }))
        .await
        .unwrap();
    assert!(read_out.contains("foo foo foo"));
}

#[tokio::test]
async fn move_file_moves_then_source_gone_and_destination_present() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.txt");
    let dst = dir.path().join("sub/dir/dst.txt");

    tool("write_file")
        .execute(json!({
            "path": src.to_str().unwrap(),
            "content": "move-me-payload",
        }))
        .await
        .unwrap();

    let out = tool("move_file")
        .execute(json!({
            "source": src.to_str().unwrap(),
            "destination": dst.to_str().unwrap(),
        }))
        .await
        .expect("move_file 应成功");
    assert!(out.contains("Moved"), "返回信息不符: {out}");

    // 源路径应不存在。
    assert!(!tokio::fs::try_exists(&src).await.unwrap());
    // 目标路径存在且内容一致。
    assert_eq!(
        tokio::fs::read_to_string(&dst).await.unwrap(),
        "move-me-payload"
    );
}

#[tokio::test]
async fn ls_lists_directory_entries_with_slash_for_dirs() {
    let dir = tempfile::tempdir().unwrap();
    // 通过 write_file 建文件 + 用 mkdir 建子目录。
    tool("write_file")
        .execute(json!({
            "path": dir.path().join("a.txt").to_str().unwrap(),
            "content": "",
        }))
        .await
        .unwrap();
    tool("write_file")
        .execute(json!({
            "path": dir.path().join("b.rs").to_str().unwrap(),
            "content": "",
        }))
        .await
        .unwrap();
    tokio::fs::create_dir(dir.path().join("child"))
        .await
        .unwrap();

    let out = tool("ls")
        .execute(json!({ "path": dir.path().to_str().unwrap() }))
        .await
        .expect("ls 应成功");
    let lines: Vec<&str> = out.lines().collect();
    // 排序后应为: a.txt, b.rs, child/
    assert_eq!(lines.len(), 3, "条目数不符: {out}");
    assert!(lines.iter().any(|l| l.ends_with("a.txt")));
    assert!(lines.iter().any(|l| l.ends_with("b.rs")));
    assert!(
        lines.iter().any(|l| l.ends_with("child/")),
        "目录应以 '/' 结尾: {out}"
    );
}

#[tokio::test]
async fn read_file_missing_path_returns_error_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("does-not-exist.txt");

    let err = tool("read_file")
        .execute(json!({ "path": missing.to_str().unwrap() }))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("failed to read"),
        "应返回读取错误: {err}"
    );
}

#[tokio::test]
async fn read_file_offset_limit_returns_only_requested_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("multiline.txt");
    tool("write_file")
        .execute(json!({
            "path": path.to_str().unwrap(),
            "content": "l1\nl2\nl3\nl4\nl5\n",
        }))
        .await
        .unwrap();

    let out = tool("read_file")
        .execute(json!({
            "path": path.to_str().unwrap(),
            "offset": 2,
            "limit": 2,
        }))
        .await
        .unwrap();
    assert!(out.contains("l2"));
    assert!(out.contains("l3"));
    assert!(!out.contains("l1"));
    assert!(!out.contains("l5"));
}

#[tokio::test]
async fn full_pipeline_write_edit_move_read_ls_cooperates() {
    // 单个端到端流程：write → edit → move → read → ls，验证工具链协作。
    let dir = tempfile::tempdir().unwrap();
    let p1 = dir.path().join("draft.txt");
    let p2 = dir.path().join("final/renamed.txt");

    tool("write_file")
        .execute(json!({
            "path": p1.to_str().unwrap(),
            "content": "version=1\nstatus=draft\n",
        }))
        .await
        .unwrap();

    tool("edit_file")
        .execute(json!({
            "path": p1.to_str().unwrap(),
            "old_string": "status=draft",
            "new_string": "status=done",
        }))
        .await
        .unwrap();

    tool("move_file")
        .execute(json!({
            "source": p1.to_str().unwrap(),
            "destination": p2.to_str().unwrap(),
        }))
        .await
        .unwrap();

    let read_out = tool("read_file")
        .execute(json!({ "path": p2.to_str().unwrap() }))
        .await
        .unwrap();
    assert!(read_out.contains("status=done"));
    assert!(!read_out.contains("status=draft"));

    let ls_out = tool("ls")
        .execute(json!({ "path": dir.path().to_str().unwrap() }))
        .await
        .unwrap();
    assert!(ls_out.contains("final/"));
    // 源文件已被移走，draft.txt 不应再出现在顶层 ls。
    assert!(!ls_out.contains("draft.txt"));
}
