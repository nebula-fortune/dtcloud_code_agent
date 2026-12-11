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

use dtcloud_code_core::error::CoreError;
use tempfile::NamedTempFile;

/// symlink 拒写错误的标记前缀：io::Error 无法携带类型化信息，用
/// 稳定前缀让 [`symlink_refusal`] 在调用方可靠识别并升格为沙箱拒绝。
const SYMLINK_REFUSAL: &str = "dtcloud-symlink-refusal";

/// 目标是否为 symlink/重解析点。Unix 看 lstat 文件类型；Windows 看
/// FILE_ATTRIBUTE_REPARSE_POINT（覆盖符号链接、junction、OneDrive 占位
/// 等一切重解析点，比仅判 is_symlink 更严）。
#[cfg(unix)]
fn is_reparse_point(md: &std::fs::Metadata) -> bool {
    md.file_type().is_symlink()
}

#[cfg(windows)]
fn is_reparse_point(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// 将 atomic_write 的 io 错误映射为工具错误：symlink/reparse 拒写升格为
/// 沙箱拒绝（S1 SandboxDenied 文案），否则返回 None、由调用方走自己
/// 既有的失败映射（不改变各工具既有错误文案）。
pub(crate) fn symlink_refusal(path: &str, e: &io::Error) -> Option<CoreError> {
    if e.to_string().contains(SYMLINK_REFUSAL) {
        return Some(tool_errors_for_refusal(path));
    }
    None
}

fn tool_errors_for_refusal(path: &str) -> CoreError {
    dtcloud_code_core::tool_errors::sandbox_denied(
        path,
        "destination is a symlink or reparse point; refusing to write through or replace it",
    )
}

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
    // 写前复核（TOCTOU 收口，RFC batch8 S5）：沙箱检查与真实写入之间目标
    // 可能被并发换成 symlink——原子写走 rename，对 symlink 是**整链接替换**
    // 而非穿透写（用户链接被静默摧毁），in-place 写则写到链接目标（逃逸
    // 沙箱）。两种语义都拒绝。lstat（不穿透最终组件）判断；目标不存在 →
    // 正常新建。
    if let Ok(md) = std::fs::symlink_metadata(path) {
        if is_reparse_point(&md) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "{SYMLINK_REFUSAL}: {} is a symlink or reparse point; refusing to write through or replace it",
                    path.display()
                ),
            ));
        }
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));

    // 覆盖既有文件时必须保留其原权限——否则一次编辑就会把可执行脚本的
    // exec 位静默清掉（tempfile 默认 0600，persist 会原样带到目标）。
    #[cfg(unix)]
    let existing_mode = std::fs::metadata(path).ok().map(|md| {
        use std::os::unix::fs::PermissionsExt;
        md.permissions().mode()
    });

    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(content)?;
    // 尽力而为的持久化：在原子 rename 之前把数据同步到磁盘，以免 rename
    // 之后立即崩溃时暴露出零页。某些文件系统（tmpfs、部分网络 FS）会拒绝
    // fsync——这里当作非致命错误忽略；rename 仍是原子的，写入会成功。
    let _ = tmp.as_file().sync_all();

    // 权限修正必须在 persist（rename）之前做，这样读者看到的文件从一开始
    // 就是正确权限，不存在「先 0600 后改宽」的窗口。
    #[cfg(unix)]
    apply_final_mode(tmp.path(), existing_mode)?;

    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// 在 rename 之前把临时文件的权限改成目标文件应有的权限。
///
/// - **目标已存在** → 原样继承其 mode（用 `set_permissions` 精确设置，
///   不受 umask 影响）。这是回归点：此前 `NamedTempFile` 的 0600 会被
///   persist 带到目标上，覆盖一个 0755 脚本会让它变成 0600——可执行位
///   被静默清掉。
/// - **目标不存在** → `0o666 & !umask`，与 `std::fs::write` /
///   `File::create` 的行为完全一致（同样尊重用户的 umask，umask 为 077
///   时仍是 0600，不越权放宽）。
#[cfg(unix)]
fn apply_final_mode(tmp: &Path, existing_mode: Option<u32>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = existing_mode.unwrap_or_else(|| 0o666 & !current_umask());
    std::fs::set_permissions(tmp, std::fs::Permissions::from_mode(mode))
}

/// 当前进程的 umask。
///
/// POSIX 没有 umask getter，只能「设 0 再恢复」；这个窗口内若有别的线程
/// 创建文件，它会暂时拿到无 umask 的权限。缓存成进程级常量让窗口只出现
/// 一次，避免并发写入时反复进出一致性更差的窗口。
#[cfg(unix)]
fn current_umask() -> u32 {
    use std::sync::OnceLock;
    static UMASK: OnceLock<u32> = OnceLock::new();
    *UMASK.get_or_init(|| {
        // SAFETY: `libc::umask` 是进程级全局状态的读取惯用法；这里立即
        // 恢复原值，唯一副作用是极短窗口内新建文件的权限位。
        unsafe {
            let previous = libc::umask(0);
            libc::umask(previous);
            previous as u32
        }
    })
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

    /// TOCTOU symlink-swap 复现（RFC batch8 S5）：unix 上建 symlink；
    /// Windows 无特权建不了 symlink，reparse 判定由同分支代码承担
    /// （FILE_ATTRIBUTE_REPARSE_POINT），不重复建测试。
    #[cfg(unix)]
    #[test]
    fn sync_refuses_symlink_and_leaves_pointee_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside.txt");
        std::fs::write(&outside, b"precious").unwrap();

        // 直接对 symlink 写：拒绝；穿透目标不动，链接本体未被替换。
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let err = atomic_write_sync(&link, b"evil").unwrap_err();
        assert!(err.to_string().contains("symlink"), "{err}");
        assert_eq!(std::fs::read(&outside).unwrap(), b"precious");
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());

        // symlink-swap：同一路径先前是普通文件（写入成功），被换成
        // symlink 后再写必须被拒——拦截沙箱检查与写入之间的窗口。
        let real = dir.path().join("real.txt");
        atomic_write_sync(&real, b"first").unwrap();
        std::fs::remove_file(&real).unwrap();
        std::os::unix::fs::symlink(&outside, &real).unwrap();
        assert!(atomic_write_sync(&real, b"evil").is_err());
        assert_eq!(std::fs::read(&outside).unwrap(), b"precious");
    }

    #[test]
    fn symlink_refusal_maps_to_sandbox_denied_text() {
        let e = std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{SYMLINK_REFUSAL}: x is a symlink"),
        );
        let err = symlink_refusal("p.txt", &e).expect("must map");
        assert!(
            err.to_string().starts_with(
                "[sandbox_denied] Sandbox denied p.txt: destination is a symlink or reparse point"
            ),
            "{err}"
        );
        // 普通 io 错误不映射，交回调用方既有分支。
        let plain = std::io::Error::other("disk full");
        assert!(symlink_refusal("p.txt", &plain).is_none());
    }

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// 回归：新建文件的权限必须与 `std::fs::write` 一致（同样遵循 umask）。
    ///
    /// 此前 `NamedTempFile` 的 0600 被 `persist` 原样带到目标文件——工具创建
    /// 的项目文件对同机其他用户不可读。用「同目录下 `fs::write` 的结果」做
    /// 基准比较，测试因此不依赖具体 umask 值。
    #[cfg(unix)]
    #[test]
    fn new_file_mode_honors_umask_like_fs_write() {
        let dir = tempfile::tempdir().unwrap();
        let reference = dir.path().join("reference.txt");
        std::fs::write(&reference, b"x").unwrap();

        let ours = dir.path().join("ours.txt");
        atomic_write_sync(&ours, b"x").unwrap();

        assert_eq!(
            mode_of(&ours),
            mode_of(&reference),
            "新建文件权限必须与 fs::write 一致（遵循 umask），而非 tempfile 的 0600"
        );
    }

    /// 回归：覆盖既有文件不得改变其权限。
    ///
    /// 此前覆盖一个 0755 脚本会把它静默变成 0600——可执行位被清掉，脚本再也
    /// 跑不起来。这是比「不可读」更严重的破坏。
    #[cfg(unix)]
    #[test]
    fn existing_file_mode_is_preserved() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("run.sh");
        std::fs::write(&script, b"#!/bin/sh\necho old\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        atomic_write_sync(&script, b"#!/bin/sh\necho new\n").unwrap();

        assert_eq!(
            mode_of(&script),
            0o755,
            "覆盖写入必须保留原权限（exec 位不得被清掉）"
        );
        assert_eq!(std::fs::read(&script).unwrap(), b"#!/bin/sh\necho new\n");
    }

    /// 覆盖只读文件也保留 0444：权限不是本次写入该动的东西。
    #[cfg(unix)]
    #[test]
    fn existing_read_only_mode_is_preserved() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("cfg.txt");
        std::fs::write(&cfg, b"old").unwrap();
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o444)).unwrap();

        atomic_write_sync(&cfg, b"new").unwrap();

        assert_eq!(mode_of(&cfg), 0o444);
        assert_eq!(std::fs::read(&cfg).unwrap(), b"new");
    }
}
