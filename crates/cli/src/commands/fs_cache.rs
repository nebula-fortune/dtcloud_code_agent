//! FS 扫描缓存（omp fs-scan-cache 吸收）：递归文件清单按「目录 mtime 指纹」缓存。
//!
//! 治什么：`/api/files/search`（聊天输入框 @ 引用选择器）每次请求全量递归
//! 扫描最多 20 000 个文件；打字高峰等于每键一次全仓 read_dir。
//!
//! 怎么缓存：
//! - **目录指纹**：构建清单时记录每个目录的 mtime；校验时只 stat 目录集合
//!   （20k 文件 ≈ 1~3k 目录，stat 比递归 read_dir+enumerate 便宜一个量级）。
//! - **失效语义**：文件增删/改名会改父目录 mtime → 命中变化 → 重建该清单；
//!   文件内容编辑不影响路径清单，无需失效。
//! - **TTL 兜底**：部分文件系统 mtime 粒度粗（FAT 2s；网络盘更甚），清单
//!   构建超过 60s 后无条件重建一次， staleness 有界。
//! - **容量上界**：最多缓存 8 个根（多会话/多面板根目录），LRU 简化为
//!   「满了全清」——重建成本低，不值得复杂度。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const MAX_CACHED_ROOTS: usize = 8;
const TTL: Duration = Duration::from_secs(60);

struct CachedScan {
    /// 目录 mtime 指纹（含根目录自身）。
    dir_mtimes: Vec<(PathBuf, SystemTime)>,
    /// 相对根的可移植路径（'/' 分隔），与扫描产物一致。
    /// 用 `Arc` 共享：@ 引用选择器每次按键都会取一次，20k 路径深拷贝很贵。
    files: Arc<Vec<String>>,
    built_at: Instant,
}

static CACHE: Mutex<Option<HashMap<PathBuf, CachedScan>>> = Mutex::new(None);

/// 带缓存的递归文件清单：校验通过返回共享快照，否则重建并回填。
/// 行为与无缓存的全量扫描一致（同样的跳过规则与 20k 上限）。
pub fn cached_project_file_paths(cwd: &Path) -> Arc<Vec<String>> {
    let root = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());

    if let Some(hit) = validate_and_get(&root) {
        return hit;
    }

    // 未命中/失效：全量扫描（与 fuzzy_project_file_paths 原逻辑一致的跳过规则）。
    let (files, dir_mtimes) = scan_collect(&root);

    let files = Arc::new(files);
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() >= MAX_CACHED_ROOTS {
        map.clear(); // 简化 LRU：满了全清，重建成本低。
    }
    map.insert(
        root,
        CachedScan {
            dir_mtimes,
            files: Arc::clone(&files),
            built_at: Instant::now(),
        },
    );
    files
}

/// 校验目录指纹 + TTL；通过返回缓存的共享清单。
fn validate_and_get(root: &Path) -> Option<Arc<Vec<String>>> {
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.as_mut()?;
    let cached = map.get(root)?;
    if cached.built_at.elapsed() > TTL {
        map.remove(root);
        return None;
    }
    // 目录 mtime 指纹校验：任一目录 mtime 变化或目录消失 → 失效。
    for (dir, mtime) in &cached.dir_mtimes {
        let current = std::fs::metadata(dir).and_then(|m| m.modified()).ok()?;
        if current != *mtime {
            map.remove(root);
            return None;
        }
    }
    Some(Arc::clone(&cached.files))
}

/// 全量扫描：收集文件清单 + 目录指纹。跳过规则与原实现一致。
fn scan_collect(root: &Path) -> (Vec<String>, Vec<(PathBuf, SystemTime)>) {
    const MAX_SCANNED_FILES: usize = 20_000;
    let mut files = Vec::new();
    let mut dir_mtimes = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mtime = std::fs::metadata(&dir).and_then(|m| m.modified()).ok();
        if let Some(t) = mtime {
            dir_mtimes.push((dir.clone(), t));
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "target" | "node_modules" | "dist" | "build" | "__pycache__" | ".venv" | "venv"
                )
            {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if files.len() >= MAX_SCANNED_FILES {
                break;
            }
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            files.push(rel);
        }
        if files.len() >= MAX_SCANNED_FILES {
            break;
        }
    }
    (files, dir_mtimes)
}

/// 测试/内部使用：清空缓存。
#[cfg(test)]
pub fn reset_for_test() {
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    *guard = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows 目录 mtime 粒度 ~15ms：写后 sleep 确保下一次写必然推进 mtime，
    /// 否则缓存校验可能读到同值（并发测试偶发竞态）。
    fn settle_mtime() {
        std::thread::sleep(std::time::Duration::from_millis(30));
    }

    #[test]
    fn cache_invalidates_on_file_add_and_remove() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().to_path_buf();
        std::fs::write(root.join("a.txt"), "x").unwrap();

        reset_for_test();
        let first = cached_project_file_paths(&root);
        assert_eq!(first.as_slice(), ["a.txt"]);

        // 无变化：命中缓存（同结果）。
        let second = cached_project_file_paths(&root);
        assert_eq!(*second, *first);

        // 新增文件：父目录 mtime 变化 → 失效重建。
        settle_mtime();
        std::fs::write(root.join("b.txt"), "y").unwrap();
        let third = cached_project_file_paths(&root);
        assert!(third.contains(&"b.txt".to_string()), "{third:?}");

        // 删除：同样失效。
        settle_mtime();
        std::fs::remove_file(root.join("b.txt")).unwrap();
        let fourth = cached_project_file_paths(&root);
        assert!(!fourth.contains(&"b.txt".to_string()), "{fourth:?}");
    }

    #[test]
    fn nested_directories_tracked() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().to_path_buf();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();

        reset_for_test();
        let first = cached_project_file_paths(&root);
        assert!(first.contains(&"src/main.rs".to_string()));

        // 子目录内新增：src/ 的 mtime 变化 → 失效。
        settle_mtime();
        std::fs::write(root.join("src/lib.rs"), "").unwrap();
        let second = cached_project_file_paths(&root);
        assert!(second.contains(&"src/lib.rs".to_string()), "{second:?}");
    }

    #[test]
    fn skip_rules_match_upstream() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().to_path_buf();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("target/debug/x.rs"), "").unwrap();
        std::fs::write(root.join(".git/config"), "").unwrap();
        std::fs::write(root.join("ok.rs"), "").unwrap();

        reset_for_test();
        let out = cached_project_file_paths(&root);
        assert_eq!(out.as_slice(), ["ok.rs"]);
    }
}
