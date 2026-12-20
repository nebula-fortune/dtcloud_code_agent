/// 安全环境子集的白名单：只有这些变量会被透传给不被信任的子进程，也只有这些
/// 变量允许被「来源不可信的配置」用 `${VAR}` 引用（见 [`is_safe_env_var_name`]）。
///
/// 设计原则：API key / OAuth token / 其他敏感凭据绝不在白名单内。
pub const SAFE_ENV_KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "LC_NUMERIC",
    "LC_TIME",
    "TMPDIR",
    "TERM",
    "TZ",
    // Windows 没有 TMPDIR，HOME 也只在 MSYS 环境里有；下面是同一类「系统位置」
    // 变量（用户名与目录子进程本来就能通过系统 API 拿到，不含凭据）。其中两个
    // 是程序能不能起来的前提，实测（直接 CreateProcess，不经 shell）：
    // - 缺 `SystemRoot`：node 在启动时崩溃（`ncrypto::CSPRNG` 断言），PowerShell
    //   起不来（加密提供程序 0x8009001D）；
    // - 缺 `PATHEXT`：按名字找 `cmd` / `npx.cmd` 这类程序会找不到。
    #[cfg(windows)]
    "SystemRoot",
    #[cfg(windows)]
    "SystemDrive",
    #[cfg(windows)]
    "ComSpec",
    #[cfg(windows)]
    "PATHEXT",
    #[cfg(windows)]
    "TEMP",
    #[cfg(windows)]
    "TMP",
    #[cfg(windows)]
    "USERPROFILE",
    #[cfg(windows)]
    "HOMEDRIVE",
    #[cfg(windows)]
    "HOMEPATH",
    #[cfg(windows)]
    "USERNAME",
    #[cfg(windows)]
    "APPDATA",
    #[cfg(windows)]
    "LOCALAPPDATA",
    #[cfg(windows)]
    "PROGRAMDATA",
];

/// 子进程安全环境子集：仅透传白名单内的环境变量（PATH / HOME / LANG /
/// LC_* / TMPDIR / USER / SHELL / TERM / TZ，Windows 另见 [`SAFE_ENV_KEYS`]）。用于：
/// - MCP/插件 stdio 子进程（`crates/plugin/src/transport/stdio.rs`）
/// - Bash 工具的本地子进程（`crates/tool-builtin/src/bash.rs`）
/// - 任何「不被信任」的子进程默认环境
///
/// 设计原则：API key / OAuth token / 其他敏感凭据绝不在白名单内。
/// 共享给插件/Bash 等多个调用点，避免各 crate 重复维护。
pub fn safe_env_subset() -> Vec<(String, String)> {
    SAFE_ENV_KEYS
        .iter()
        .filter_map(|key| {
            std::env::var(key)
                .ok()
                .filter(|value| !value.is_empty())
                .map(|value| ((*key).to_string(), value))
        })
        .collect()
}

/// 变量名是否在安全环境子集的白名单内。
///
/// 判据是「子进程默认环境里本来就有的变量」：不受信工作区的项目层 / 插件条目
/// 用 `${VAR}` 只能引用这些，其余一律不展开。只按名字判断像不像密钥不够——
/// `${DATABASE_URL}` 这类名字不带 KEY/TOKEN，内容却可能就是凭据。
#[must_use]
pub fn is_safe_env_var_name(name: &str) -> bool {
    if cfg!(windows) {
        // Windows 环境变量名不区分大小写：`${Path}` 就是 PATH。
        SAFE_ENV_KEYS
            .iter()
            .any(|key| key.eq_ignore_ascii_case(name))
    } else {
        SAFE_ENV_KEYS.contains(&name)
    }
}
