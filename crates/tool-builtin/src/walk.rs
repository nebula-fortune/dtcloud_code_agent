//! 基于 `ignore` crate 的工作区文件收集（RFC batch10 S2）。
//!
//! 替换 grep_tool / search_replace 各自手写的 `tokio::fs::read_dir` 递归：
//! `ignore` 统一了隐藏目录跳过、.gitignore 语义（git 仓库内生效，
//! `require_git` 默认 true，临时目录不受影响）、深度剪枝与确定性排序
//! （结果 path-ordered，omp xfs 同款纪律）。全部为同步阻塞操作——调用方
//! 必须放在 `spawn_blocking` 内。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// 收集结果：文件列表（已排序）+ 截断原因（取第一次触发）。
pub(crate) struct WalkOutcome {
    pub files: Vec<PathBuf>,
    pub truncated: Option<String>,
}

/// 收集 `root` 下待搜索/待处理的文件。
///
/// - `root` 是文件：直接返回该文件（与递归同语义，不额外计数截断）；
/// - 跳过隐藏目录与 `skip_dir_names` 中的目录名（隐藏由 `ignore` 默认
///   处理，含 `.git`）；
/// - `max_depth`：目录深度剪枝，命中时给出截断原因；
/// - `max_files`：文件数上限，命中时给出截断原因；
/// - 取消令牌在每个条目间检查。
pub(crate) fn collect_files(
    root: &Path,
    max_depth: Option<usize>,
    max_files: Option<usize>,
    skip_dir_names: &[&str],
    cancel: &CancellationToken,
) -> WalkOutcome {
    if root.is_file() {
        return WalkOutcome {
            files: vec![root.to_path_buf()],
            truncated: None,
        };
    }

    let depth_hit = Arc::new(AtomicBool::new(false));
    let skips: Vec<String> = skip_dir_names.iter().map(|s| s.to_string()).collect();
    let depth_flag = Arc::clone(&depth_hit);

    let mut builder = ignore::WalkBuilder::new(root);
    // hidden(true) 是默认值，显式写出以固定语义（跳过隐藏文件/目录与 .git）。
    // 注意：深度剪枝不用 builder.max_depth —— 它会在枚举层直接停走，
    // filter_entry 看不到超深目录，无法上报截断原因；改由 filter_entry
    // 自己剪枝并置位标记。
    builder.hidden(true);
    builder.filter_entry(move |entry| {
        let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
        if is_dir {
            if let Some(d) = max_depth {
                // WalkBuilder 的 depth 从 0 计（根为 0）；超过上限的目录整枝剪掉。
                if entry.depth() > d {
                    depth_flag.store(true, Ordering::Relaxed);
                    return false;
                }
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if skips.contains(&name) {
                return false;
            }
        }
        true
    });

    let mut files = Vec::new();
    let mut truncated: Option<String> = None;
    for entry in builder.build() {
        if cancel.is_cancelled() {
            if truncated.is_none() {
                truncated = Some("search cancelled".to_string());
            }
            break;
        }
        let Ok(entry) = entry else {
            // 读失败（权限等）：与旧 walk 的 `Err(_) => continue` 同语义。
            continue;
        };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        if let Some(cap) = max_files {
            if files.len() >= cap {
                if truncated.is_none() {
                    truncated = Some(format!("scanned {cap} files"));
                }
                break;
            }
        }
        files.push(entry.into_path());
    }
    if truncated.is_none() && depth_hit.load(Ordering::Relaxed) {
        if let Some(d) = max_depth {
            truncated = Some(format!("max depth {d} reached"));
        }
    }
    files.sort();
    WalkOutcome { files, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(label: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-walk-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn collects_files_skips_hidden_and_named_dirs() {
        let dir = tmp_dir("basic");
        std::fs::write(dir.join("a.rs"), "x").unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::write(dir.join("target/deep.rs"), "x").unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join(".hidden/h.rs"), "x").unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/b.rs"), "x").unwrap();

        let out = collect_files(&dir, None, None, &["target"], &CancellationToken::new());
        let expect = vec![dir.join("a.rs"), dir.join("sub/b.rs")];
        assert_eq!(out.files, expect, "确定性排序 + 跳过 target/.hidden");
        assert!(out.truncated.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn depth_cap_prunes_and_reports() {
        let dir = tmp_dir("depth");
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        std::fs::create_dir_all(dir.join("d1/d2")).unwrap();
        std::fs::write(dir.join("d1/d2/deep.txt"), "x").unwrap();

        let out = collect_files(&dir, Some(1), None, &[], &CancellationToken::new());
        assert_eq!(out.files.len(), 1, "深度 2 的文件被剪枝");
        assert_eq!(out.truncated.as_deref(), Some("max depth 1 reached"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_cap_reports_truncation() {
        let dir = tmp_dir("cap");
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        std::fs::write(dir.join("b.txt"), "x").unwrap();

        let out = collect_files(&dir, None, Some(1), &[], &CancellationToken::new());
        assert_eq!(out.files.len(), 1);
        assert_eq!(out.truncated.as_deref(), Some("scanned 1 files"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_root_passes_through() {
        let dir = tmp_dir("fileroot");
        let f = dir.join("single.txt");
        std::fs::write(&f, "x").unwrap();
        let out = collect_files(&f, None, None, &[], &CancellationToken::new());
        assert_eq!(out.files, vec![f]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelled_token_stops_walk() {
        let dir = tmp_dir("cancel");
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        let token = CancellationToken::new();
        token.cancel();
        let out = collect_files(&dir, None, None, &[], &token);
        assert!(out.files.is_empty());
        assert_eq!(out.truncated.as_deref(), Some("search cancelled"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
