//! T1 引擎↔git apply 对拍矩阵（RFC batch9 阶段二）。
//!
//! 用真实 `git apply`（非 `--check`）在临时目录应用与引擎相同的 patch，
//! 断言三方一致：引擎结果字节 == git apply 结果字节 == 期望字节。
//! 已知语义差异单独锁定并注明理由（见各 divergence 用例）：
//! - 引擎 trim 档（fuzzy=true 容忍首尾空白）git 不容——设计增值，非分歧错误；
//! - 引擎对 CRLF 文件重写为 LF（`str::lines` 归一），git 对 LF-context patch
//!   拒绝 CRLF 文件——引擎写回丢 CRLF 是已知限制，独立 fix 工单评估。
//!
//! 无 git 环境自动跳过（与 batch8 S2 dry_run 的降级语义一致）。

use dtcloud_code_core::tool::Tool;
use dtcloud_code_tool_builtin::all_builtins;
use serde_json::json;
use std::process::Command;
use std::sync::Arc;
use tempfile::tempdir;

fn apply_patch_tool() -> Arc<dyn Tool> {
    all_builtins(None, true)
        .into_iter()
        .find(|t| t.name() == "apply_patch")
        .expect("apply_patch 未在 all_builtins 中找到")
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

struct Case {
    name: &'static str,
    /// 文件名——必须与 patch 头部 `a/<file>` / `b/<file>` 一致。
    file: &'static str,
    before: &'static str,
    patch: &'static str,
    /// 引擎 fuzzy 参数。对拍用例传 false（严格档语义与 git 对齐）。
    fuzzy: bool,
    /// 期望 git apply 接受该 patch（exit 0）。
    git_accepts: bool,
    /// 期望落盘字节（引擎与 git 一致时；divergence 用例各自断言）。
    expected_after: &'static str,
}

fn parity_cases() -> Vec<Case> {
    vec![
        Case {
            name: "simple_replace",
            file: "code.txt",
            before: "one\ntwo\nthree\n",
            patch: "--- a/code.txt\n+++ b/code.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n",
            fuzzy: false,
            git_accepts: true,
            expected_after: "one\nTWO\nthree\n",
        },
        Case {
            name: "multi_hunk",
            file: "m.txt",
            before: "a\nb\nc\nd\ne\n",
            // 注：两个 hunk 均以 context 结尾或延伸到文件 EOF。git 2.54.0.windows.1
            // 对「不在文件 EOF 处、以 + 行结尾的 hunk」一律拒绝（GNU patch 2.7.6
            // 与本引擎均可应用）——已记录为 git 侧异常，见 divergence 注释。
            patch: "--- a/m.txt\n+++ b/m.txt\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n@@ -4,2 +4,2 @@\n d\n-e\n+E\n",
            fuzzy: false,
            git_accepts: true,
            expected_after: "a\nB\nc\nd\nE\n",
        },
        Case {
            name: "chinese_filename",
            file: "中文测试.txt",
            before: "标题一\n标题二\n",
            patch: "--- a/中文测试.txt\n+++ b/中文测试.txt\n@@ -1,2 +1,2 @@\n 标题一\n-标题二\n+标题二改\n",
            fuzzy: false,
            git_accepts: true,
            expected_after: "标题一\n标题二改\n",
        },
        Case {
            name: "no_trailing_newline",
            file: "nl.txt",
            before: "one\ntwo",
            patch: "--- a/nl.txt\n+++ b/nl.txt\n@@ -1,2 +1,2 @@\n one\n-two\n\\ No newline at end of file\n+TWO\n\\ No newline at end of file\n",
            fuzzy: false,
            git_accepts: true,
            expected_after: "one\nTWO",
        },
    ]
}

/// divergence 用例：引擎与 git 行为有意不同，各自断言并注明理由。
struct DivergenceCase {
    name: &'static str,
    file: &'static str,
    before: &'static str,
    patch: &'static str,
    /// 引擎期望（Ok(bytes) 或 Err）。
    engine_ok: bool,
    engine_after: &'static str,
    /// git 期望是否接受。
    git_accepts: bool,
    reason: &'static str,
}

fn divergence_cases() -> Vec<DivergenceCase> {
    vec![
        DivergenceCase {
            name: "trim_ladder_git_strict",
            file: "t.txt",
            // 首尾空白漂移：引擎 trim 档（fuzzy=true）成功，git 严格拒绝。
            before: "alpha  \nbeta\n",
            patch: "--- a/t.txt\n+++ b/t.txt\n@@ -1,2 +1,2 @@\n alpha\n-beta\n+beta2\n",
            engine_ok: true,
            engine_after: "alpha  \nbeta2\n",
            git_accepts: false,
            reason: "宁拒勿改之外的 trim 容忍是引擎层增值（fuzzy=true 档），git 无此档",
        },
        DivergenceCase {
            name: "crlf_file_engine_rewrites_to_lf",
            file: "c.txt",
            // CRLF 文件 + LF-context patch：引擎 lines() 归一后匹配成功，
            // 但写回丢失 CRLF（已知限制，str::lines 语义）；git 严格拒绝。
            // 独立 fix 工单评估 CRLF 保留，不在本 RFC 范围。
            before: "alpha\r\nbeta\r\n",
            patch: "--- a/c.txt\n+++ b/c.txt\n@@ -1,2 +1,2 @@\n alpha\n-beta\n+beta2\n",
            engine_ok: true,
            engine_after: "alpha\nbeta2\n",
            git_accepts: false,
            reason: "引擎按行归一化（str::lines 剥 \r），写回 LF——已知限制，待独立工单",
        },
    ]
}

/// 引擎侧应用：返回（成功?, 落盘字节）。
async fn engine_apply(
    dir: &tempfile::TempDir,
    file_name: &str,
    before: &str,
    patch: &str,
    fuzzy: bool,
) -> (bool, Vec<u8>) {
    let file = dir.path().join(file_name);
    std::fs::write(&file, before).expect("stage before bytes");
    let out = apply_patch_tool()
        .execute(json!({
            "path": file.to_string_lossy(),
            "patch": patch,
            "fuzzy": fuzzy,
        }))
        .await;
    match out {
        Ok(_) => (true, std::fs::read(&file).expect("read engine result")),
        Err(_) => (false, std::fs::read(&file).expect("read unchanged")),
    }
}

/// git 侧应用：返回（接受?, 落盘字节或 None）。
fn git_apply(
    dir: &tempfile::TempDir,
    file_name: &str,
    before: &str,
    patch: &str,
) -> (bool, Option<Vec<u8>>) {
    let work = dir.path().join(format!("git-{file_name}"));
    std::fs::create_dir_all(&work).expect("create git work dir");
    let file = work.join(file_name);
    std::fs::write(&file, before).expect("stage before bytes");
    let patch_file = work.join("parity.patch");
    std::fs::write(&patch_file, patch).expect("write patch");

    let out = Command::new("git")
        // 对拍要求行尾确定性：禁用环境级 autocrlf（否则 autocrlf=true 的
        // 机器上 git apply 会把结果改写成 CRLF，且接受 LF-patch 打 CRLF 文件）。
        .args([
            "-c",
            "core.autocrlf=false",
            "apply",
            "--whitespace=nowarn",
            "parity.patch",
        ])
        .current_dir(&work)
        .output()
        .expect("git apply spawn");
    if out.status.success() {
        (true, Some(std::fs::read(&file).expect("read git result")))
    } else {
        (false, None)
    }
}

#[tokio::test]
async fn engine_matches_real_git_apply_on_parity_cases() {
    if !git_available() {
        eprintln!("git unavailable — T1 对拍矩阵跳过（与 batch8 S2 dry_run 降级语义一致）");
        return;
    }
    let dir = tempdir().expect("temp root");
    for case in parity_cases() {
        let (engine_ok, engine_bytes) =
            engine_apply(&dir, case.file, case.before, case.patch, case.fuzzy).await;
        assert!(engine_ok, "{}: engine must accept", case.name);

        let (git_ok, git_bytes) = git_apply(&dir, case.file, case.before, case.patch);
        assert_eq!(
            git_ok, case.git_accepts,
            "{}: git acceptance expectation",
            case.name
        );

        assert_eq!(
            String::from_utf8_lossy(&engine_bytes),
            case.expected_after,
            "{}: engine bytes",
            case.name
        );
        assert_eq!(
            String::from_utf8_lossy(&git_bytes.expect("git accepted")),
            case.expected_after,
            "{}: git bytes",
            case.name
        );
    }
}

#[tokio::test]
async fn documented_divergences_are_locked() {
    if !git_available() {
        eprintln!("git unavailable — T1 对拍矩阵跳过");
        return;
    }
    let dir = tempdir().expect("temp root");
    for case in divergence_cases() {
        let (engine_ok, engine_bytes) =
            engine_apply(&dir, case.file, case.before, case.patch, true).await;
        assert_eq!(
            engine_ok, case.engine_ok,
            "{}: engine acceptance ({})",
            case.name, case.reason
        );
        if case.engine_ok {
            assert_eq!(
                String::from_utf8_lossy(&engine_bytes),
                case.engine_after,
                "{}: engine bytes ({})",
                case.name,
                case.reason
            );
        }
        let (git_ok, _) = git_apply(&dir, case.file, case.before, case.patch);
        assert_eq!(
            git_ok, case.git_accepts,
            "{}: git acceptance ({})",
            case.name, case.reason
        );
    }
}

#[tokio::test]
async fn git_apply_rejects_bad_context_like_engine() {
    if !git_available() {
        eprintln!("git unavailable — T1 对拍矩阵跳过");
        return;
    }
    // 双方都拒绝：上下文行真的变了（宁拒勿改 / git patch does not apply）。
    let before = "alpha\nbeta\ngamma\n";
    let patch = "--- a/x.txt\n+++ b/x.txt\n@@ -1,2 +1,2 @@\n alpha\n-WRONG\n+fixed\n";
    let dir = tempdir().expect("temp root");

    let (engine_ok, _) = engine_apply(&dir, "x.txt", before, patch, true).await;
    assert!(!engine_ok, "engine must reject divergent context");

    let (git_ok, _) = git_apply(&dir, "x.txt", before, patch);
    assert!(!git_ok, "git must reject divergent context");
}
