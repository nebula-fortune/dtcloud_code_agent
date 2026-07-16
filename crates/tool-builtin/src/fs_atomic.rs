//! 原子文件写入：写入类工具的统一原子写 helper。
//!
//! `tokio::fs::write` / `std::fs::write` 会原地截断目标文件——崩溃或断电
//! 中途会留下半写文件，两个并发写者也会丢更新。本模块改为：在目标文件
//! *同目录* 下创建临时文件，写入内容并 fsync，再 `rename` 覆盖目标。
//! 同一文件系统上 `rename` 是原子的，因此读者要么看到完整的旧内容，要么
//! 看到完整的新内容——绝不会读到半写状态。
//!
//! 临时文件用 `tempfile::NamedTempFile`（core 已依赖 `tempfile="3"`），
//! 它在 `Drop` 时自动清理临时文件，且 `.persist()` 走的是原子 rename。

use std::io::{self, Write};
use std::path::Path;

use tempfile::NamedTempFile;

/// 原子写入 `content` 到 `path`（异步版本，供 tokio::fs 路径使用）。
///
/// 阻塞的「临时文件 + rename」工作放到 `spawn_blocking` 线程执行（与
/// `tokio::fs::write` 的实现方式一致），不会阻塞 async 运行时。
///
/// 语义与 `tokio::fs::write` 一致：父目录必须已存在（本函数不会
/// `create_dir_all`）；需要创建目录的调用方应在调用前自行创建。
pub(crate) async fn atomic_write(path: &Path, content: &[u8]) -> io::Result<()> {
    let path = path.to_path_buf();
    let content = content.to_vec();
    tokio::task::spawn_blocking(move || atomic_write_sync(&path, &content))
        .await
        .map_err(io::Error::other)?
}

/// 原子写入 `content` 到 `path`（同步版本，供 apply_patch/todowrite 使用）。
///
/// 在 `path` 的父目录下创建 `NamedTempFile`，写入 `content`，尽力 fsync，
/// 然后 rename 覆盖 `path`。任一步骤失败时临时文件会被 `Drop` 清理，目标
/// 文件原封不动。
pub(crate) fn atomic_write_sync(path: &Path, content: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(content)?;
    // 尽力而为的持久化：在原子 rename 之前把数据同步到磁盘，以免 rename
    // 之后立即崩溃时暴露出零页。某些文件系统（tmpfs、部分网络 FS）会拒绝
    // fsync——这里当作非致命错误忽略；rename 仍是原子的，写入会成功。
    let _ = tmp.as_file().sync_all();
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_path(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-atomic-{}-{}-{}",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        p
    }

    #[test]
    fn sync_creates_and_writes() {
        let path = unique_tmp_path("create.txt");
        atomic_write_sync(&path, b"hello atomic").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"hello atomic");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sync_overwrites_existing_atomically() {
        let path = unique_tmp_path("overwrite.txt");
        std::fs::write(&path, b"old content").unwrap();
        atomic_write_sync(&path, b"new content").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new content");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sync_missing_parent_errors_like_fs_write() {
        let path = std::path::PathBuf::from("/tmp/definitely/no/such/dir/atom.txt");
        let err = atomic_write_sync(&path, b"x").unwrap_err();
        assert!(err.kind() == io::ErrorKind::NotFound || err.raw_os_error() == Some(2));
    }

    #[tokio::test]
    async fn async_roundtrip() {
        let path = unique_tmp_path("async.txt");
        atomic_write(&path, b"async bytes").await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"async bytes");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn async_overwrites_existing() {
        let path = unique_tmp_path("async-ow.txt");
        std::fs::write(&path, b"first").unwrap();
        atomic_write(&path, b"second").await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        let _ = std::fs::remove_file(&path);
    }
}
