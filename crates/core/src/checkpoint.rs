//! 任务级恢复点（checkpoint）：在 git 仓库上打轻量 tag + 记录元数据，
//! 支持跨多步回滚（区别于 `/undo` 的单步回滚）。
//!
//! 设计（对齐既有 git-centric 状态机，见 git_workflow.rs）：
//! - 依赖 git_workflow 的"每次写工具自动提交"——checkpoint 不落工作区，
//!   只打 tag（`dtcloud/cp-<unix_ms>`），回滚 = `git reset --hard <tag>`。
//! - 元数据追加到 `~/.dtcloud-code/checkpoints.jsonl`（append 语义，天然
//!   可诊断；条目含仓库 cwd 与 tag，restore 时校验归属）。
//! - 非 git 仓库 / git 不可用时所有操作返回清晰错误，绝不 panic。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

/// 一条 checkpoint 元数据。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointEntry {
    /// 时间戳 id（== tag 后缀，如 `dtcloud/cp-1756110000123` → `1756110000123`）。
    pub id: String,
    /// 创建时间（RFC 3339）。
    pub ts: String,
    /// 所属仓库路径（绝对路径）。
    pub cwd: String,
    /// 创建时 HEAD commit（诊断用）。
    pub head: String,
    /// 用户摘要（命令时为参数；未来支持 turn 结束自动打点）。
    pub summary: String,
}

impl CheckpointEntry {
    fn tag(&self) -> String {
        format!("dtcloud/cp-{}", self.id)
    }
}

// 测试注入点（与 session_store 的 `effective_db_path` 同一套路径注入思路）。
#[cfg(test)]
thread_local! {
    static TEST_META_PATH: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn set_test_meta_path(path: Option<PathBuf>) {
    TEST_META_PATH.with(|p| *p.borrow_mut() = path);
}

/// 元数据文件路径：`~/.dtcloud-code/checkpoints.jsonl`（全局，条目含 cwd 归属）。
///
/// 测试经线程局部注入临时路径：既守住"测试不读写真实用户数据"的约定，
/// 也消除并行测试对同一全局 JSONL 的追加竞态。
fn meta_path() -> Option<PathBuf> {
    #[cfg(test)]
    {
        let injected = TEST_META_PATH.with(|p| p.borrow().clone());
        if let Some(path) = injected {
            return Some(path);
        }
    }
    crate::util::paths::dtcloud_data_dir().map(|d| d.join("checkpoints.jsonl"))
}

fn git_in(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(["-C"])
        .arg(cwd)
        .args(args)
        .output()
        .map_err(|e| format!("无法执行 git（{e}）"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "git {} 失败（exit {:?}）：{}",
            args.join(" "),
            out.status.code(),
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// 仓库根目录（必须是真实 git 仓库；非仓库返回错误）。
fn repo_root(cwd: &Path) -> Result<PathBuf, String> {
    let top = git_in(cwd, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(top.trim()))
}

/// 自动打点的摘要推导：取 prompt 首行、trim、截 60 字符（字符边界）加省略号。
/// turn 结束自动打点（TUI）与手动 `/checkpoint` 的摘要共用这一条口径。
#[must_use]
pub fn summary_from_prompt(prompt: &str) -> String {
    let first_line = prompt.lines().next().unwrap_or_default().trim();
    let mut text: String = first_line.chars().take(60).collect();
    if first_line.chars().count() > 60 {
        text.push('…');
    }
    text
}

/// 创建恢复点：打 tag + 追加元数据。返回条目。
pub fn create_checkpoint(cwd: &Path, summary: &str) -> Result<CheckpointEntry, String> {
    let root = repo_root(cwd)?;
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().to_string())
        .unwrap_or_else(|_| format!("{}", std::process::id()));
    let tag = format!("dtcloud/cp-{id}");
    git_in(&root, &["tag", &tag])?;
    let head = git_in(&root, &["rev-parse", "--short", "HEAD"])?;
    let entry = CheckpointEntry {
        id,
        ts: chrono::Utc::now().to_rfc3339(),
        cwd: root.to_string_lossy().into_owned(),
        head: head.trim().to_string(),
        summary: if summary.trim().is_empty() {
            "manual".to_string()
        } else {
            summary.trim().to_string()
        },
    };
    if let Some(path) = meta_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // append：失败只告警，不影响 tag 已创建的事实。整行（含换行）拼好
        // 后单次 write_all——O_APPEND 下小写入是原子操作，避免并发会话的
        // writeln 分多次 write 把两行 JSON 交错成损坏行。
        let mut line = serde_json::to_string(&entry).unwrap_or_default();
        line.push('\n');
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            use std::io::Write;
            let _ = file.write_all(line.as_bytes());
        }
    }
    Ok(entry)
}

/// 列出当前仓库的恢复点（按时间倒序）。
pub fn list_checkpoints(cwd: &Path) -> Vec<CheckpointEntry> {
    let root = repo_root(cwd).ok();
    let Some(path) = meta_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut entries: Vec<CheckpointEntry> = text
        .lines()
        .filter_map(|line| serde_json::from_str::<CheckpointEntry>(line).ok())
        .filter(|e| root.as_deref().is_some_and(|r| r == Path::new(&e.cwd)))
        .collect();
    entries.sort_by(|a, b| b.id.cmp(&a.id));
    entries
}

/// 回滚到指定恢复点：`git reset --hard <tag>`。
/// `id` 允许前缀匹配（至少 8 位），便于手工输入。
pub fn restore_checkpoint(cwd: &Path, id: &str) -> Result<CheckpointEntry, String> {
    let entries = list_checkpoints(cwd);
    let entry = entries
        .iter()
        .find(|e| e.id == id || (id.len() >= 8 && e.id.starts_with(id)))
        .ok_or_else(|| format!("checkpoint 不存在：{id}。可用：checkpoint list",))?;
    let root = repo_root(cwd)?;
    // 校验 tag 仍存在（元数据可能比 tag 长寿——外部清理过 tag）。
    git_in(&root, &["rev-parse", "--verify", &entry.tag()])
        .map_err(|e| format!("tag {} 已失效（{e}）", entry.tag()))?;
    git_in(&root, &["reset", "--hard", &entry.tag()])?;
    Ok(entry.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 建临时 git 仓库（含 user 配置与一个初始提交）。
    fn init_repo(dir: &Path) {
        for args in [
            &["init", "-q"][..],
            &["config", "user.email", "t@t.t"][..],
            &["config", "user.name", "T"][..],
        ] {
            assert!(Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .status()
                .unwrap()
                .success());
        }
        std::fs::write(dir.join("a.txt"), "v1\n").unwrap();
        assert!(Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["add", "."])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["commit", "-q", "-m", "init"])
            .status()
            .unwrap()
            .success());
    }

    /// 测试注入 guard：本线程的元数据路径指向 per-test 临时文件，Drop 时
    /// 恢复。既守住"测试不碰真实用户数据"，也消除并行测试对同一全局
    /// JSONL 的追加竞态（曾致 create_list_restore_roundtrip 与
    /// restore_rejects_unknown_and_foreign_ids 间歇性双双失败）。
    struct MetaPathGuard;

    impl MetaPathGuard {
        fn new(tmp: &tempfile::TempDir) -> Self {
            let path = tmp.path().join("checkpoints.jsonl");
            set_test_meta_path(Some(path));
            Self
        }
    }

    impl Drop for MetaPathGuard {
        fn drop(&mut self) {
            set_test_meta_path(None);
        }
    }

    #[test]
    fn create_list_restore_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let _meta = MetaPathGuard::new(&tmp);
        init_repo(tmp.path());

        let cp = create_checkpoint(tmp.path(), "任务起点").unwrap();
        assert!(cp.id.len() >= 8);
        assert_eq!(cp.summary, "任务起点");

        // 改动并提交（模拟 agent 继续干活）。
        std::fs::write(tmp.path().join("a.txt"), "v2\n").unwrap();
        assert!(Command::new("git")
            .arg("-C")
            .arg(tmp.path())
            .args(["add", "."])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .arg("-C")
            .arg(tmp.path())
            .args(["commit", "-q", "-m", "work"])
            .status()
            .unwrap()
            .success());

        let listed = list_checkpoints(tmp.path());
        assert_eq!(listed.len(), 1, "只有一个恢复点");
        assert_eq!(listed[0].id, cp.id);

        // 回滚后文件应回到 v1（Windows autocrlf 下 checkout 为 CRLF，归一化比较）。
        let restored = restore_checkpoint(tmp.path(), &cp.id).unwrap();
        assert_eq!(restored.id, cp.id);
        let content = std::fs::read_to_string(tmp.path().join("a.txt")).unwrap();
        assert_eq!(content.replace("\r\n", "\n"), "v1\n");
    }

    #[test]
    fn restore_rejects_unknown_and_foreign_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let _meta = MetaPathGuard::new(&tmp);
        init_repo(tmp.path());
        let cp = create_checkpoint(tmp.path(), "x").unwrap();

        assert!(restore_checkpoint(tmp.path(), "does-not-exist").is_err());
        // 前缀匹配成功（用前 8 位）。
        assert!(restore_checkpoint(tmp.path(), &cp.id[..8]).is_ok());
        // 别的目录里看不到（元数据归属过滤）。
        let other = tempfile::tempdir().unwrap();
        assert!(list_checkpoints(other.path()).is_empty());
    }

    #[test]
    fn non_repo_returns_clear_error() {
        let tmp = tempfile::tempdir().unwrap();
        let err = create_checkpoint(tmp.path(), "x").unwrap_err();
        assert!(err.contains("git"), "got: {err}");
    }
}

#[cfg(test)]
mod summary_from_prompt_tests {
    use super::summary_from_prompt;

    #[test]
    fn takes_the_first_line_and_trims() {
        assert_eq!(
            summary_from_prompt("修复登录 bug\n\n详细描述……"),
            "修复登录 bug"
        );
        assert_eq!(summary_from_prompt("  前后有空白  \n第二行"), "前后有空白");
    }

    #[test]
    fn truncates_at_sixty_chars_on_char_boundaries() {
        let long = "测".repeat(80);
        let summary = summary_from_prompt(&long);
        assert_eq!(summary.chars().count(), 61, "60 字 + 省略号");
        assert!(summary.ends_with('…'));
        let exact = "测".repeat(60);
        assert_eq!(summary_from_prompt(&exact), exact, "恰好 60 字不截断");
    }

    #[test]
    fn empty_prompt_yields_an_empty_summary() {
        assert_eq!(summary_from_prompt(""), "");
        assert_eq!(summary_from_prompt("\n\n  "), "");
    }
}
