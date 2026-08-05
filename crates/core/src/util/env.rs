/// 子进程安全环境子集：仅透传白名单内的环境变量（PATH / HOME / LANG /
/// LC_* / TMPDIR / USER / SHELL / TERM / TZ）。用于：
/// - MCP/插件 stdio 子进程（`crates/plugin/src/transport/stdio.rs`）
/// - Bash 工具的本地子进程（`crates/tool-builtin/src/bash.rs`）
/// - 任何「不被信任」的子进程默认环境
///
/// 设计原则：API key / OAuth token / 其他敏感凭据绝不在白名单内。
/// 共享给插件/Bash 等多个调用点，避免各 crate 重复维护。
pub fn safe_env_subset() -> Vec<(String, String)> {
    const KEEP: &[&str] = &[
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
    ];
    KEEP.iter()
        .filter_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .map(|v| {
            // SAFETY: KEEP 是 static str，safe 拼接。
            let key = KEEP
                .iter()
                .find(|k| std::env::var(k).ok().as_deref() == Some(v.as_str()))
                .copied()
                .unwrap_or("");
            (key.to_string(), v)
        })
        .collect()
}
