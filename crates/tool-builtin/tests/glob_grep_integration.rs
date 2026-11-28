//! 搜索工具（glob / grep）端到端集成测试。
//!
//! 在临时目录中搭建嵌套文件结构，通过 `all_builtins(None)` 取出 glob 与
//! grep 工具，验证模式匹配、正则命中（行号/内容）以及无匹配时的优雅返回。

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
async fn glob_matches_extension_recursively_under_base() {
    let dir = tempfile::tempdir().unwrap();
    // 嵌套结构:
    //   a.rs, b.rs, c.txt
    //   sub/d.rs, sub/e.txt
    //   sub/deep/f.rs
    tokio::fs::create_dir_all(dir.path().join("sub/deep"))
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("a.rs"), "").await.unwrap();
    tokio::fs::write(dir.path().join("b.rs"), "").await.unwrap();
    tokio::fs::write(dir.path().join("c.txt"), "")
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("sub/d.rs"), "")
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("sub/e.txt"), "")
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("sub/deep/f.rs"), "")
        .await
        .unwrap();

    let pattern = "**/*.rs";
    let out = tool("glob")
        .execute(json!({
            "pattern": pattern,
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .expect("glob 应成功");

    // 应命中 4 个 .rs 文件，不命中 .txt。
    for expect in ["a.rs", "b.rs", "d.rs", "f.rs"] {
        assert!(out.contains(expect), "缺少 {expect}: {out}");
    }
    assert!(!out.contains("c.txt"), "不应命中 c.txt: {out}");
    assert!(!out.contains("e.txt"), "不应命中 e.txt: {out}");
}

#[tokio::test]
async fn glob_no_match_returns_no_files_found_gracefully() {
    let dir = tempfile::tempdir().unwrap();
    tokio::fs::write(dir.path().join("a.txt"), "")
        .await
        .unwrap();

    let out = tool("glob")
        .execute(json!({
            "pattern": "**/*.nonexistent-ext",
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .expect("glob 不匹配时不应报错");
    assert_eq!(out, "No files found");
}

#[tokio::test]
async fn grep_regex_hits_return_line_numbers_and_context() {
    let dir = tempfile::tempdir().unwrap();
    // 一个多行文件，含可被正则匹配的行。
    tokio::fs::write(
        dir.path().join("code.rs"),
        "alpha\nlet x = ERROR_CODE;\ngamma\n",
    )
    .await
    .unwrap();
    tokio::fs::write(dir.path().join("other.txt"), "nothing here\n")
        .await
        .unwrap();

    let out = tool("grep")
        .execute(json!({
            "pattern": "ERROR_[A-Z]+",
            "path": dir.path().to_str().unwrap(),
            "context": 1,
        }))
        .await
        .expect("grep 应成功");

    // 命中行应带 ">" 标记，且包含上下文。
    assert!(out.contains(">"), "应包含命中标记 '>': {out}");
    assert!(out.contains("ERROR_CODE"), "应包含命中内容: {out}");
    assert!(out.contains("code.rs"), "应包含文件名: {out}");
    assert!(out.contains("alpha"), "应包含上下文行: {out}");
    assert!(out.contains("gamma"), "应包含上下文行: {out}");
}

#[tokio::test]
async fn grep_literal_pattern_matches_exact_text() {
    let dir = tempfile::tempdir().unwrap();
    tokio::fs::write(
        dir.path().join("notes.md"),
        "TODO: fix this\nTODO: review that\n",
    )
    .await
    .unwrap();

    let out = tool("grep")
        .execute(json!({
            "pattern": "TODO",
            "path": dir.path().to_str().unwrap(),
            "context": 0,
        }))
        .await
        .expect("grep 应成功");
    // 两行 TODO 都应命中。
    let occurrences = out.matches("TODO").count();
    assert!(occurrences >= 2, "应命中至少两次 TODO: {out}");
}

#[tokio::test]
async fn grep_no_match_returns_no_matches_gracefully() {
    let dir = tempfile::tempdir().unwrap();
    tokio::fs::write(dir.path().join("a.txt"), "hello world\n")
        .await
        .unwrap();

    let out = tool("grep")
        .execute(json!({
            "pattern": "zzz-definitely-not-present",
            "path": dir.path().to_str().unwrap(),
        }))
        .await
        .expect("grep 无匹配不应报错");
    assert_eq!(out, "No matches found");
}

#[tokio::test]
async fn grep_invalid_regex_degrades_to_literal_search() {
    // batch10 S2 起 grep 走模式降级链：括号不平衡的 pattern 被转义成字面量
    // 继续搜索，不再报 "invalid regex"——与 grep_tool.rs 的 lib 单测同一契约。
    // 本用例此前沿用 S2 之前的报错断言，而 quick 门禁只跑 --lib，一直没暴露。
    let dir = tempfile::tempdir().unwrap();
    tokio::fs::write(dir.path().join("a.txt"), "x")
        .await
        .unwrap();
    // 嵌套 async fn 而非返回 future 的闭包：闭包返回借用入参的 future 过不了
    // 生命周期推断；expect 放在函数内，两个调用点拿到的都是 Ok(String)。
    async fn grep_unclosed(path: &std::path::Path) -> String {
        tool("grep")
            .execute(json!({
                "pattern": "(unclosed",
                "path": path.to_str().unwrap(),
            }))
            .await
            .expect("非法正则不再报错，降级为字面量搜索")
    }

    assert_eq!(grep_unclosed(dir.path()).await, "No matches found");

    // 字面量确实存在时命中——降级后仍按字面量匹配，而非静默丢弃。
    tokio::fs::write(dir.path().join("b.txt"), "call (unclosed\n")
        .await
        .unwrap();
    let out = grep_unclosed(dir.path()).await;
    assert!(out.contains("(unclosed"), "{out}");
}

#[tokio::test]
async fn grep_recurses_into_nested_directories() {
    let dir = tempfile::tempdir().unwrap();
    tokio::fs::create_dir_all(dir.path().join("sub/deep"))
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("top.rs"), "needle top\n")
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("sub/mid.rs"), "needle mid\n")
        .await
        .unwrap();
    tokio::fs::write(dir.path().join("sub/deep/bot.rs"), "needle bot\n")
        .await
        .unwrap();

    let out = tool("grep")
        .execute(json!({
            "pattern": "needle",
            "path": dir.path().to_str().unwrap(),
            "context": 0,
        }))
        .await
        .unwrap();
    assert!(out.contains("needle top"), "应命中顶层: {out}");
    assert!(out.contains("needle mid"), "应命中中层: {out}");
    assert!(out.contains("needle bot"), "应命中深层: {out}");
}
