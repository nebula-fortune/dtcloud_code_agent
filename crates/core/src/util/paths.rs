use std::path::{Path, PathBuf};

/// Resolve the user's home directory across platforms.
///
/// 查找顺序：`$HOME` 优先（Unix 通用，Windows 下 Git Bash/MSYS/WSL 也会设）；
/// `$HOME` 缺失或为空时，Windows 回退到 `%USERPROFILE%`（原生 cmd/PowerShell
/// 环境下 `$HOME` 通常不存在，`USERPROFILE` 才是用户主目录的标准位置）。
///
/// 注意：刻意**不**回退到进程 cwd。把用户数据写进 agent 启动时的任意目录
/// （几乎总是用户正在开发的项目）比报错更糟。`USERPROFILE` 不是 cwd，是
/// Windows 上与 `$HOME` 语义等价的用户主目录，回退到它是正确行为。
///
/// 返回 `None`（并打一条 `tracing::warn!`）当两个变量都没有，由调用方决定
/// 是跳过（如 quota log）还是硬失败（如 session_store 没 sessions.db 跑不起来）。
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    let resolved = home_dir_from(
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("USERPROFILE").as_deref(),
    );
    if resolved.is_none() {
        tracing::warn!("neither $HOME nor %USERPROFILE% set; home dir disabled");
    }
    resolved
}

/// Pure core of [`home_dir`]: the same lookup order over explicit
/// `$HOME` / `%USERPROFILE%` values. Split out so tests can cover the
/// fallback matrix without mutating process-global env vars — an env
/// mutation races with every other parallel test that resolves a path
/// through here (session_store, distill, quota log, ...).
pub(super) fn home_dir_from(
    home: Option<&std::ffi::OsStr>,
    userprofile: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    if let Some(h) = home {
        if !h.is_empty() {
            return Some(PathBuf::from(h));
        }
    }
    // Windows 原生环境（cmd/PowerShell）下 $HOME 一般不存在，回退 USERPROFILE。
    if let Some(u) = userprofile {
        if !u.is_empty() {
            return Some(PathBuf::from(u));
        }
    }
    None
}

/// Resolve `<home>/.dtcloud-code` for callers that need a writable data
/// directory (sessions.db, memory.db, usage.jsonl, scaffold state, ...).
///
/// 基于 [`home_dir()`]；当 home 无法解析时返回 `None`（见其文档）。
/// 调用方决定是跳过操作（如 quota log: no-op 即可）还是硬失败（如
/// session_store 没 sessions.db 跑不起来，直接 panic 并给清晰报错）。
#[must_use]
pub fn dtcloud_data_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".dtcloud-code"))
}

/// Like [`dtcloud_data_dir()`], but when the home directory cannot be
/// resolved falls back to a **per-user** directory under the system temp dir
/// (`$TMPDIR/dtcloud-code-<user>`) instead of returning `None`.
///
/// 用于"必须有个可写目录才能跑"的调用方（managed output、goals.db、
/// worktrees）。刻意**不**回退到进程 cwd（会把用户数据写进 agent 启动时的
/// 任意项目目录），也**不**用可预测的共享路径 `/tmp/dtcloud-code`——多用户
/// 主机上其他用户可预先创建/符号链接抢占该路径。追加用户名子目录做隔离。
#[must_use]
pub fn dtcloud_data_dir_or_temp() -> PathBuf {
    if let Some(d) = dtcloud_data_dir() {
        return d;
    }
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "unknown".to_string());
    std::env::temp_dir().join(format!("dtcloud-code-{user}"))
}

/// Strip a Windows verbatim path prefix from a display string.
///
/// Windows 上 `std::fs::canonicalize` 基于 `GetFinalPathNameByHandleW`，会返回
/// `\\?\` 前缀的 verbatim 路径；若随后把它 `set_current_dir`，进程 CWD 也带上
/// 前缀，`current_dir()` 读出来同样带。直接把这种路径拼进 UI（状态栏 / 文件
/// 树 / toast）会显示成 `\\?\D:\...` 的怪路径。此函数只在展示层去掉前缀，
/// 不做任何路径语义归一：`\\?\C:\a` → `C:\a`，`\\?\UNC\svr\share` → `\\svr\share`。
///
/// 返回 `None` 表示没有 verbatim 前缀（Unix 路径、普通 Windows 路径均如此），
/// 调用方应原样展示。
pub(super) fn strip_verbatim_prefix(s: &str) -> Option<String> {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{rest}"));
    }
    s.strip_prefix(r"\\?\").map(str::to_owned)
}

/// Normalize a path for display: strip the Windows `\\?\` verbatim prefix
/// (see [`strip_verbatim_prefix`]). On non-Windows platforms this is the
/// identity over `path.display()`.
///
/// 所有要展示给用户的路径（状态栏工作目录、资源管理器根、切换目录的返回
/// 信息等）都应经此函数，避免 canonicalize 后的 verbatim 路径泄漏到 UI。
#[must_use]
pub fn normalize_display_path(path: &Path) -> String {
    let s = path.display().to_string();
    strip_verbatim_prefix(&s).unwrap_or(s)
}
