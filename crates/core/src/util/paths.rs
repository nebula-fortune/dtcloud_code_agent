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

/// 检索类工具拒绝「解析到文件系统根」的搜索范围。
///
/// 模型偶尔给出 `/`、`/usr/..`、`../../..` 之类把范围放大到整个磁盘的参数。
/// `workspace-write` 下沙箱会拦，但 `danger-full-access`（`--yolo`）下没有这层
/// 保护——一次全盘 `grep` 能把会话卡住几分钟，还灌进海量无关命中。
///
/// 判定发生在**解析之后**：`/usr/..` 与足够深的 `../../..` 都会折叠到根。
/// 路径不存在时退化为词法规约，保证这类参数仍被识别。
///
/// 返回 `Some(拒绝原因)` 表示应拒绝；`None` 表示放行（空参数交给调用方按
/// 默认值处理）。
#[must_use]
pub fn filesystem_root_scope_rejection(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = Path::new(trimmed);
    // 先尽量 canonicalize（吃掉符号链接与 `..`）；失败时用词法规约兜底，
    // 这样 `/usr/..` 即使不可访问也能识别为根。
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| lexical_absolute(path));
    if !is_filesystem_root(&resolved) {
        return None;
    }
    Some(format!(
        "refusing to search the filesystem root ({}): it would scan the whole disk, \
         flood the result with unrelated matches, and stall the session.\n\
         拒绝在整个文件系统根 ({}) 上搜索。请把 path 缩小到具体目录（例如项目子目录），\
         或先用 ls / glob 定位目标文件再对该路径检索。",
        resolved.display(),
        resolved.display()
    ))
}

/// 路径是否就是文件系统根：Unix 的 `/`，Windows 的 `C:\`。
fn is_filesystem_root(path: &Path) -> bool {
    let mut components = path.components();
    match components.next() {
        Some(std::path::Component::RootDir) => components.next().is_none(),
        Some(std::path::Component::Prefix(_)) => {
            matches!(components.next(), Some(std::path::Component::RootDir))
                && components.next().is_none()
        }
        _ => false,
    }
}

/// 词法规约：按 cwd 展开相对路径并消掉 `.` / `..`，不做任何 fs 访问。
fn lexical_absolute(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from(std::path::MAIN_SEPARATOR.to_string()))
            .join(path)
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 把工具参数里的路径解析到**本会话的工作根**下。
///
/// 工具层的相对路径一直按进程 cwd 解析（`File::open("src/x.rs")`）。单工作区下没
/// 问题，但并行 + worktree 隔离要求「每个 turn 有自己的工作根」，而进程 cwd 是
/// 全局的——两个会话各自 `set_current_dir` 会互相踩，正是并行要避免的事。所以根
/// 必须显式传入，在这里拼接。
///
/// 语义：
/// - 绝对路径原样返回（能否落到根外由沙箱裁决，这里是纯路径运算）
/// - `root` 为 `None` 时也原样返回，保持「没有工作根」时的既有行为
/// - 不做 `..` 规约：越界由沙箱的 root 包含检查拦（`access_for` 返回 `None`）
#[must_use]
pub fn resolve_in_root(root: Option<&Path>, path: &str) -> PathBuf {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        return candidate.to_path_buf();
    }
    match root {
        Some(root) => root.join(candidate),
        None => candidate.to_path_buf(),
    }
}

#[cfg(test)]
mod resolve_tests {
    use super::*;

    #[test]
    fn relative_path_joins_the_root() {
        let root = Path::new("/tmp/worktree-a");
        assert_eq!(
            resolve_in_root(Some(root), "src/main.rs"),
            PathBuf::from("/tmp/worktree-a/src/main.rs")
        );
    }

    #[test]
    fn absolute_path_is_left_alone() {
        // 绝对路径不受根影响：是否允许由沙箱判，不做隐式改写。
        assert_eq!(
            resolve_in_root(Some(Path::new("/tmp/worktree-a")), "/etc/hosts"),
            PathBuf::from("/etc/hosts")
        );
    }

    #[test]
    fn no_root_keeps_legacy_behavior() {
        // 没有工作根时行为必须与改动前一致（相对路径原样交给调用方）。
        assert_eq!(
            resolve_in_root(None, "src/main.rs"),
            PathBuf::from("src/main.rs")
        );
    }

    #[test]
    fn dotdot_is_not_normalized_here() {
        // 规约留给沙箱：这里若偷偷把 `..` 消掉，会把「越界尝试」变成「根内路径」，
        // 反而掩盖了沙箱该拦的请求。
        assert_eq!(
            resolve_in_root(Some(Path::new("/tmp/worktree-a")), "../outside.txt"),
            PathBuf::from("/tmp/worktree-a/../outside.txt")
        );
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn filesystem_root_itself_is_rejected() {
        assert!(filesystem_root_scope_rejection("/").is_some());
    }

    #[test]
    fn root_reached_through_dotdot_is_rejected() {
        assert!(filesystem_root_scope_rejection("/usr/..").is_some());
        assert!(filesystem_root_scope_rejection("/etc/../..").is_some());
    }

    #[test]
    fn deep_relative_escape_is_rejected() {
        // 从当前目录往上走到根：层数按 cwd 深度推算，避免依赖具体检出位置。
        let depth = std::env::current_dir()
            .map(|cwd| cwd.components().count())
            .unwrap_or(4);
        let escape = "../".repeat(depth + 1);
        assert!(
            filesystem_root_scope_rejection(&escape).is_some(),
            "足够深的 ../ 应被识别为根: {escape}"
        );
    }

    #[test]
    fn ordinary_scopes_pass() {
        assert!(filesystem_root_scope_rejection(".").is_none());
        assert!(filesystem_root_scope_rejection("src").is_none());
        assert!(filesystem_root_scope_rejection("crates/core").is_none());
        assert!(filesystem_root_scope_rejection("/tmp").is_none());
        assert!(filesystem_root_scope_rejection("").is_none());
    }

    #[test]
    fn is_filesystem_root_matches_only_the_root() {
        assert!(is_filesystem_root(Path::new("/")));
        assert!(!is_filesystem_root(Path::new("/tmp")));
        assert!(!is_filesystem_root(Path::new(".")));
    }
}
