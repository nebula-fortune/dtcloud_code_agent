//! 工作区信任模型（Batch 6.3 ①，对标 gemini-cli v0.59–v0.65 的 fail-closed 语义）。
//!
//! 判定依据**只有**用户级配置 `~/.dtcloud-code/config.toml` 的
//! `[workspace].trusted_paths`：项目级配置里的同名段永远不参与判定，
//! 否则不受信项目可以自己把自己写进受信列表，等于没有信任模型。
//!
//! 匹配语义：条目按绝对路径规范化（`~` 前缀展开、Windows verbatim
//! `\\?\` 前缀剥离）。命中规则为**精确匹配或目录前缀匹配**——
//! [`Path::starts_with`] 按路径分量比较，`/a/proj` 不会误匹配 `/a/proj-x`。
//! 尾部 `/**` 等价于「该目录及所有子目录」（即目录前缀，唯一支持的通配
//! 形态）；其他通配符一律 fail-closed 不匹配——宽松解释只会放大信任面。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 不受信工作区的降级提示文案（启动日志一次性输出）。
pub const UNTRUSTED_NOTICE_TEXT: &str = "🔒 项目设置未受信：项目级 hooks / MCP 已停用（用户级配置不受影响）。运行 `dtcode trust add` 信任当前目录。";

/// 把工作区加入用户级受信列表的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustAddOutcome {
    /// 本次新写入了一条受信路径。
    Added,
    /// 已在受信列表（精确命中或被受信目录前缀覆盖），幂等跳过。
    AlreadyTrusted,
}

static UNTRUSTED_NOTICE: OnceLock<()> = OnceLock::new();

/// 读取用户级 `[workspace].trusted_paths`。
///
/// 读不到 / 解析失败一律返回空表（fail-closed）：用户配置坏了不应该把
/// 机器上的所有项目都顺带变成受信。项目级配置**不会**被读取。
#[must_use]
pub fn trusted_paths() -> Vec<String> {
    let Some(path) = crate::loader::user_config_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(value) = toml::from_str::<toml::Value>(&text) else {
        return Vec::new();
    };
    value
        .get("workspace")
        .and_then(|w| w.get("trusted_paths"))
        .and_then(toml::Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 工作区是否受信（`trusted_paths` 任一条目命中）。
#[must_use]
pub fn is_workspace_trusted(workspace: &Path) -> bool {
    path_is_trusted(workspace, &trusted_paths())
}

/// 纯匹配内核：条目为绝对路径（可带 `~` 前缀 / 尾部 `/**`），
/// 精确或目录前缀命中即受信。
#[must_use]
pub fn path_is_trusted(workspace: &Path, entries: &[String]) -> bool {
    let workspace = normalize(workspace);
    if workspace.as_os_str().is_empty() {
        return false;
    }
    entries
        .iter()
        .filter_map(|entry| entry_path(entry))
        .any(|entry| workspace.starts_with(normalize(&entry)))
}

/// 把 `workspace` 加入用户级受信列表（保留文件其他内容，幂等）。
pub fn add_trusted_path(workspace: &Path) -> Result<TrustAddOutcome, String> {
    let normalized = normalize(workspace);
    if normalized.as_os_str().is_empty() {
        return Err("cannot resolve workspace path".to_string());
    }
    // 已被某个受信目录覆盖时不再追加冗余条目。
    if path_is_trusted(&normalized, &trusted_paths()) {
        return Ok(TrustAddOutcome::AlreadyTrusted);
    }

    let path = crate::loader::user_config_path()
        .ok_or_else(|| "HOME unset; cannot resolve user config path".to_string())?;
    let mut value: toml::Value = if path.exists() {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        toml::from_str(text.as_str()).map_err(|e| format!("parse {}: {e}", path.display()))?
    } else {
        toml::Value::Table(toml::map::Map::new())
    };
    let root = value
        .as_table_mut()
        .ok_or_else(|| "config root is not a TOML table".to_string())?;
    let workspace_table = root
        .entry("workspace".to_string())
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
    let workspace_table = workspace_table
        .as_table_mut()
        .ok_or_else(|| "[workspace] is not a TOML table".to_string())?;
    let list = workspace_table
        .entry("trusted_paths".to_string())
        .or_insert_with(|| toml::Value::Array(Vec::new()));
    let list = list
        .as_array_mut()
        .ok_or_else(|| "workspace.trusted_paths is not a TOML array".to_string())?;
    let entry = toml::Value::String(normalized.to_string_lossy().to_string());
    if !list.contains(&entry) {
        list.push(entry);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let out = toml::to_string_pretty(&value).map_err(|e| e.to_string())?;
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(TrustAddOutcome::Added)
}

/// 不受信工作区的降级提示：进程内只打印一次（MCP / hooks 两个过滤点共用）。
///
/// 返回 `true` 表示本次调用真的打印了（首次命中）；后续调用静默返回
/// `false`，避免 TUI / serve 里同一提示反复刷屏。
pub fn note_untrusted_once() -> bool {
    if UNTRUSTED_NOTICE.set(()).is_err() {
        return false;
    }
    eprintln!("{UNTRUSTED_NOTICE_TEXT}");
    true
}

/// 【MCP 过滤点】工作区不受信时项目级 mcpServers 不启用。
///
/// `merged` 是 loader 把项目层（项目 TOML `[[mcp_servers]]` / `.dtcloud-code`
/// 下的项目 JSON）并入后的完整列表；`user_layer` 是用户文件层条目（生产 =
/// `crate::loader::load_user_layer().mcp_servers`）。返回 `Some(用户层条目)`
/// 表示调用方应把启用列表整体回落为用户层（全局层不受影响）；返回 `None`
/// 表示保持合并结果不动（受信，或项目层没贡献任何条目——替换本来就是
/// no-op，也不提示）。项目层确实贡献了条目时经 [`note_untrusted_once`]
/// 提示一次（与 hooks 过滤点共用，进程内至多一行）。
#[must_use]
pub fn gate_project_mcp_servers(
    workspace: &Path,
    merged: &[crate::McpServerEntry],
    user_layer: &[crate::McpServerEntry],
) -> Option<Vec<crate::McpServerEntry>> {
    if is_workspace_trusted(workspace) {
        return None;
    }
    // 项目层没贡献条目时替换是 no-op：不替换也不提示（避免无配置工作区刷屏）。
    if merged == user_layer {
        return None;
    }
    note_untrusted_once();
    Some(user_layer.to_vec())
}

/// 绝对路径规范化：相对路径按 cwd 展开，尽量 `canonicalize`，再剥离
/// Windows verbatim 前缀（否则 `\\?\C:\...` 永远匹配不上用户手写的
/// `C:\...`）。
fn normalize(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let canon = std::fs::canonicalize(&abs).unwrap_or(abs);
    strip_verbatim_prefix(canon)
}

/// 解析一个受信条目：展开 `~`、接受尾部 `/**`（等价目录前缀）、
/// 其余通配符 fail-closed 返回 `None`（不匹配任何路径）。
fn entry_path(entry: &str) -> Option<PathBuf> {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed.trim_end_matches(['/', '\\']);
    let literal = base
        .strip_suffix("/**")
        .or_else(|| base.strip_suffix("\\**"))
        .unwrap_or(trimmed);
    if literal.chars().any(|c| matches!(c, '*' | '?' | '[' | ']')) {
        return None;
    }
    Some(expand_tilde(literal))
}

/// 展开前导 `~` / `~/`；解析不到 home 时按原样返回（自然匹配不上）。
/// pub 供写入侧（CLI `trust add`）复用：避免 Windows shell 不展开 `~` 时
/// 把字面 `~` 目录写进受信列表。
pub fn expand_tilde(entry: &str) -> PathBuf {
    match entry.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') => {
            match crate::loader::home_dir() {
                Some(home) => home.join(rest.trim_start_matches(['/', '\\'])),
                None => PathBuf::from(entry),
            }
        }
        _ => PathBuf::from(entry),
    }
}

#[cfg(windows)]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

#[cfg(not(windows))]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::McpServerEntry;

    fn entries(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn exact_path_is_trusted() {
        let dir = std::env::temp_dir().join(format!("dtcode-trust-exact-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(path_is_trusted(
            &dir,
            &entries(&[dir.to_string_lossy().as_ref()])
        ));
    }

    #[test]
    fn directory_prefix_is_trusted() {
        let root = std::env::temp_dir().join(format!("dtcode-trust-prefix-{}", std::process::id()));
        let child = root.join("sub").join("project");
        std::fs::create_dir_all(&child).unwrap();
        let trusted = entries(&[root.to_string_lossy().as_ref()]);
        assert!(path_is_trusted(&child, &trusted));
        // 精确条目反过来不覆盖父目录（信任向子目录单向传递）。
        assert!(!path_is_trusted(
            &root,
            &entries(&[child.to_string_lossy().as_ref()])
        ));
    }

    #[test]
    fn string_prefix_sibling_is_not_trusted() {
        let root = std::env::temp_dir().join(format!("dtcode-trust-sib-{}", std::process::id()));
        let sibling =
            std::env::temp_dir().join(format!("dtcode-trust-sib-x-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        // `/a/proj` 不能误匹配 `/a/proj-x`：按路径分量比较。
        assert!(!path_is_trusted(
            &sibling,
            &entries(&[root.to_string_lossy().as_ref()])
        ));
    }

    #[test]
    fn trailing_double_star_is_directory_prefix() {
        let root = std::env::temp_dir().join(format!("dtcode-trust-glob-{}", std::process::id()));
        let child = root.join("inner");
        std::fs::create_dir_all(&child).unwrap();
        let pattern = format!("{}/**", root.to_string_lossy());
        assert!(path_is_trusted(&child, &entries(&[pattern.as_str()])));
    }

    #[test]
    fn other_wildcards_fail_closed() {
        let dir = std::env::temp_dir().join(format!("dtcode-trust-wild-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pattern = format!("{}/*", dir.parent().unwrap().to_string_lossy());
        // 单 `*` 不做通配解释：宁可不受信，也不放大信任面。
        assert!(!path_is_trusted(&dir, &entries(&[pattern.as_str()])));
        assert!(!path_is_trusted(&dir, &entries(&[""])));
        assert!(!path_is_trusted(&dir, &[]));
    }

    #[test]
    fn notice_is_emitted_exactly_once() {
        // 用局部 OnceLock 测一次性语义，避免进程级全局状态与并行测试耦合。
        let flag = OnceLock::new();
        let emit = |flag: &OnceLock<()>| flag.set(()).is_ok();
        assert!(emit(&flag));
        assert!(!emit(&flag));
    }

    #[test]
    fn add_trusted_path_is_idempotent_and_preserves_content() {
        let home = std::env::temp_dir().join(format!("dtcode-trust-home-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let cfg_path = home.join("config.toml");
        std::fs::write(&cfg_path, "default_model = \"keep-me\"\n").unwrap();
        let _guard = crate::loader::UserConfigPathGuard::redirect_to(cfg_path.clone());

        let ws = home.join("workspace");
        std::fs::create_dir_all(&ws).unwrap();

        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Added);
        assert_eq!(
            add_trusted_path(&ws).unwrap(),
            TrustAddOutcome::AlreadyTrusted
        );

        let text = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(text.contains("keep-me"), "existing keys preserved");
        assert_eq!(trusted_paths().len(), 1);
        assert!(is_workspace_trusted(&ws));
        // 子目录被前缀覆盖，也不再重复追加。
        let child = ws.join("sub");
        std::fs::create_dir_all(&child).unwrap();
        assert_eq!(
            add_trusted_path(&child).unwrap(),
            TrustAddOutcome::AlreadyTrusted
        );
        assert_eq!(trusted_paths().len(), 1);

        std::fs::remove_dir_all(&home).ok();
    }

    fn mcp_entry(name: &str, command: &str) -> McpServerEntry {
        McpServerEntry {
            name: name.to_string(),
            transport: "stdio".to_string(),
            command: command.to_string(),
            args: Vec::new(),
            env: std::collections::HashMap::new(),
            url: String::new(),
            headers: std::collections::HashMap::new(),
            call_timeout_seconds: None,
            inherit_parent_env: false,
            oauth_client_id: None,
        }
    }

    #[test]
    fn mcp_gate_blocks_project_servers_when_untrusted() {
        let home = std::env::temp_dir().join(format!("dtcode-trust-mcp-u-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("config.toml"),
            "[[mcp_servers]]\nname = \"user-srv\"\ncommand = \"user-cmd\"\n",
        )
        .unwrap();
        let _guard = crate::loader::UserConfigPathGuard::redirect_to(home.join("config.toml"));
        let ws = home.join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        // 合并列表 = 用户层一条 + 项目层一条；不受信 → 回落用户层。
        let merged = vec![
            mcp_entry("user-srv", "user-cmd"),
            mcp_entry("proj-srv", "proj-cmd"),
        ];
        let user_layer = crate::loader::load_user_layer().mcp_servers;
        assert_eq!(user_layer.len(), 1, "user layer sanity");

        let gated = gate_project_mcp_servers(&ws, &merged, &user_layer);
        assert_eq!(
            gated.as_deref(),
            Some(user_layer.as_slice()),
            "project servers must fall back to the user layer"
        );
        // 门控已触发过一次性提示 → 再次调用必须返回 false（「至多一次」
        // 不变量；若并行用例抢先置位过全局 OnceLock，本断言同样成立）。
        assert!(!note_untrusted_once());

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn mcp_gate_keeps_merged_servers_when_trusted() {
        let home = std::env::temp_dir().join(format!("dtcode-trust-mcp-t-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let _guard = crate::loader::UserConfigPathGuard::redirect_to(home.join("config.toml"));
        let ws = home.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Added);

        let merged = vec![mcp_entry("proj-srv", "proj-cmd")];
        assert_eq!(
            gate_project_mcp_servers(&ws, &merged, &[]),
            None,
            "受信工作区保持 loader 合并结果不动（项目级正常启用）"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn mcp_gate_single_star_entry_fails_closed() {
        let home = std::env::temp_dir().join(format!("dtcode-trust-mcp-w-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        // 单 `*` 不是受支持的通配形态。路径用正斜杠书写（Windows 反斜杠在
        // TOML basic string 里是非法转义；正斜杠路径 Windows 同样接受）。
        let pattern = format!("{}/*", home.to_string_lossy().replace('\\', "/"));
        std::fs::write(
            home.join("config.toml"),
            format!("[workspace]\ntrusted_paths = ['{pattern}']\n"),
        )
        .unwrap();
        let _guard = crate::loader::UserConfigPathGuard::redirect_to(home.join("config.toml"));
        let ws = home.join("proj");
        std::fs::create_dir_all(&ws).unwrap();

        assert!(
            !is_workspace_trusted(&ws),
            "single-star entry must not match (fail-closed)"
        );
        // 项目层贡献了一条、用户层为空：不受信 → 回落空列表（全部拦截）。
        let merged = vec![mcp_entry("proj-srv", "proj-cmd")];
        assert_eq!(
            gate_project_mcp_servers(&ws, &merged, &[]),
            Some(Vec::new()),
            "untrusted workspace must not enable any project server"
        );

        std::fs::remove_dir_all(&home).ok();
    }
}
