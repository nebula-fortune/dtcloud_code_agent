use std::path::PathBuf;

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
    if let Some(h) = std::env::var_os("HOME") {
        if !h.is_empty() {
            return Some(PathBuf::from(h));
        }
    }
    // Windows 原生环境（cmd/PowerShell）下 $HOME 一般不存在，回退 USERPROFILE。
    if let Some(u) = std::env::var_os("USERPROFILE") {
        if !u.is_empty() {
            return Some(PathBuf::from(u));
        }
    }
    tracing::warn!("neither $HOME nor %USERPROFILE% set; home dir disabled");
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
