//! `search_replace` 工具端到端集成测试。
//!
//! 该工具已有内联单元测试覆盖基础场景；此处补集成层，通过
//! `all_builtins(None)` 取出工具，在真实磁盘文件上验证 regex 捕获组替换、
//! glob 过滤、dry_run 预览以及多文件批量替换的完整链路。

use dtcloud_code_core::tool::Tool;
use dtcloud_code_tool_builtin::all_builtins;
use serde_json::json;
use std::sync::Arc;

fn tool(name: &str) -> Arc<dyn Tool> {
    all_builtins(None, true)
        .into_iter()
        .find(|t| t.name() == name)
        .unwrap_or_else(|| panic!("工具 '{name}' 未在 all_builtins 中找到"))
}

#[tokio::test]
async fn regex_capture_group_replacement_on_real_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.txt");
    tokio::fs::write(&path, "name=Alice\nname=Bob\nname=Charlie\n")
        .await
        .unwrap();

    let out = tool("search_replace")
        .execute(json!({
            "search": r"name=(\w+)",
            "replace": "user=$1",
            "regex": true,
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .expect("search_replace 应成功");

    assert!(out.contains("Replaced 3 occurrences"), "应替换 3 处: {out}");
    assert_eq!(
        tokio::fs::read_to_string(&path).await.unwrap(),
        "user=Alice\nuser=Bob\nuser=Charlie\n"
    );
}

#[tokio::test]
async fn regex_with_multiple_capture_groups() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.txt");
    tokio::fs::write(&path, "2024-01-15\n2024-12-31\n")
        .await
        .unwrap();

    let out = tool("search_replace")
        .execute(json!({
            "search": r"(\d{4})-(\d{2})-(\d{2})",
            "replace": "$3/$2/$1",
            "regex": true,
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .expect("search_replace 应成功");

    assert!(out.contains("Replaced 2 occurrences"), "应替换 2 处: {out}");
    assert_eq!(
        tokio::fs::read_to_string(&path).await.unwrap(),
        "15/01/2024\n31/12/2024\n"
    );
}

#[tokio::test]
async fn glob_filter_limits_scope_to_matching_files_only() {
    let dir = tempfile::tempdir().unwrap();
    tokio::fs::write(dir.path().join("a.rs"), "foo bar\n")
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("b.rs"), "foo bar\n")
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("c.md"), "foo bar\n")
        .await
        .unwrap();

    let out = tool("search_replace")
        .execute(json!({
            "search": "foo",
            "replace": "QUX",
            "glob": "*.rs",
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .expect("search_replace 应成功");

    assert!(
        out.contains("Replaced 2 occurrences in 2 files"),
        "应只命中 .rs: {out}"
    );
    // .rs 文件被替换。
    assert_eq!(
        tokio::fs::read_to_string(dir.path().join("a.rs"))
            .await
            .unwrap(),
        "QUX bar\n"
    );
    assert_eq!(
        tokio::fs::read_to_string(dir.path().join("b.rs"))
            .await
            .unwrap(),
        "QUX bar\n"
    );
    // .md 文件被 glob 过滤，保持不变。
    assert_eq!(
        tokio::fs::read_to_string(dir.path().join("c.md"))
            .await
            .unwrap(),
        "foo bar\n"
    );
}

#[tokio::test]
async fn dry_run_previews_without_modifying_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("src.txt");
    tokio::fs::write(&path, "hello world\n").await.unwrap();

    let out = tool("search_replace")
        .execute(json!({
            "search": "hello",
            "replace": "goodbye",
            "dry_run": true,
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .expect("dry_run 不应报错");

    assert!(out.contains("[dry run]"), "应标记为 dry run: {out}");
    assert!(
        out.contains("Would replace 1 occurrence"),
        "应预览 1 处: {out}"
    );
    // 文件必须保持原样。
    assert_eq!(
        tokio::fs::read_to_string(&path).await.unwrap(),
        "hello world\n"
    );
}

#[tokio::test]
async fn no_match_returns_no_matches_gracefully() {
    let dir = tempfile::tempdir().unwrap();
    tokio::fs::write(dir.path().join("a.txt"), "alpha\n")
        .await
        .unwrap();

    let out = tool("search_replace")
        .execute(json!({
            "search": "zzz-not-present",
            "replace": "x",
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .expect("无匹配不应报错");
    assert_eq!(out, "No matches found");
}

#[tokio::test]
async fn replacement_spans_multiple_files_recursively() {
    let dir = tempfile::tempdir().unwrap();
    tokio::fs::create_dir_all(dir.path().join("sub"))
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("top.txt"), "REPLACE_ME here\n")
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("sub/deep.txt"), "REPLACE_ME again\n")
        .await
        .unwrap();

    let out = tool("search_replace")
        .execute(json!({
            "search": "REPLACE_ME",
            "replace": "DONE",
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .expect("search_replace 应成功");

    assert!(
        out.contains("Replaced 2 occurrences in 2 files"),
        "应跨目录命中 2 文件: {out}"
    );
    assert_eq!(
        tokio::fs::read_to_string(dir.path().join("top.txt"))
            .await
            .unwrap(),
        "DONE here\n"
    );
    assert_eq!(
        tokio::fs::read_to_string(dir.path().join("sub/deep.txt"))
            .await
            .unwrap(),
        "DONE again\n"
    );
}

#[tokio::test]
async fn invalid_regex_returns_tool_error() {
    let dir = tempfile::tempdir().unwrap();
    tokio::fs::write(dir.path().join("a.txt"), "x")
        .await
        .unwrap();

    let err = tool("search_replace")
        .execute(json!({
            "search": "(unclosed",
            "replace": "y",
            "regex": true,
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("invalid regex"),
        "应报非法正则: {err}"
    );
}
