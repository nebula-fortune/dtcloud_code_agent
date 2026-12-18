//! bash tool: run a shell command.
//!
//! 档A remote workspace: when a [`dtcloud_code_core::remote::RemoteTarget`] is
//! attached via [`Bash::with_remote`], `execute` shells out to the system `ssh`
//! client (`ssh -o BatchMode=yes <host> '<command>'`) instead of `bash -c`. The
//! command is wrapped in single quotes with `'` escaped to `'\''` so shell
//! metacharacters (`|`, `;`, `$`, backticks, etc.) are interpreted by the
//! *remote* shell, not by local argv parsing — passing `&args.command` raw
//! would make OpenSSH treat the entire string as argv0 and fail on anything
//! beyond a bare exec name. Other built-ins still run locally — this is the
//! intentional 档A scope (full remote FileSystem is 档B/C). The remote path
//! skips `run_in_background` (ssh already detaches via the user's ControlMaster
//! if configured; detached spawn over ssh is 档B territory).

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use dtcloud_code_core::util::safe_env_subset;
use dtcloud_code_permission::bash_safety::check_dangerous_command;
use serde::Deserialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Local handle counter for background commands (used to label log files).
/// The real OS pid is returned to the caller; this only disambiguates log paths.
static BG_HANDLE: AtomicU64 = AtomicU64::new(1);

/// 取消守卫：execute future 被上层 `select!` 丢弃（agent 取消）或提前返回
/// 时触发 token。Windows 沙箱路径据此终止仍在运行的限制令牌子进程——该
/// 路径的阻塞等待无法靠 drop 取消。进程已退出后触发是无害 no-op。
#[cfg(windows)]
struct CancelOnDrop(tokio_util::sync::CancellationToken);

#[cfg(windows)]
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// Log path keyed by a local handle (disambiguates files), NOT the OS pid.
/// Returns `None` when `$HOME` is unset — the spawned background process
/// still runs to completion; only the on-disk log file is omitted.
fn bg_log_path(handle: u64) -> Option<String> {
    let dir = dirs_like_bg_dir()?;
    Some(format!("{dir}/{handle}.log"))
}

/// Resolve the background log directory, creating it if needed.
///
/// Resolves via [`dtcloud_code_core::util::dtcloud_data_dir`]. On `$HOME`
/// unset we return `None` — the bg process still runs, it just has no
/// on-disk log (the parent had nothing to point it at). The brief
/// allows this no-op because the foreground command result is unaffected.
fn dirs_like_bg_dir() -> Option<String> {
    let base = dtcloud_code_core::util::dtcloud_data_dir()?;
    let dir = base.join("bg");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.to_string_lossy().into_owned())
}

/// bash tool. When `remote` is `Some`, commands route over SSH to the remote
/// host (档A remote workspace); otherwise they run locally via `bash -c`.
pub struct Bash {
    remote: Option<Arc<RemoteTarget>>,
    /// 子进程 env 隔离开关（默认 true）：
    /// - true  → `env_clear()` + 仅透传安全子集（PATH / HOME / LANG /
    ///   LC_* / TMPDIR / USER / SHELL / TERM / TZ）。与 MCP 子进程使用同一
    ///   白名单（`core::util::safe_env_subset`），防止 agent 跑
    ///   `Bash: env > /tmp/leak` / `Bash: echo $API_KEY` 时直接泄敏感凭据。
    /// - false → 继承父进程完整环境（逃生门）。极少数真的依赖父环境
    ///   （如某些用户脚本硬编码 `$DEEPSEEK_API_KEY`）可显式关掉。
    safe_env: bool,
    /// `change_dir` 写入的工作目录覆盖：模型未显式传 `workdir` 时作为
    /// 子进程 cwd。进程全局 cwd 永不被修改（serve 多会话漂移修复）。
    workdir_override: Option<crate::change_dir::SharedWorkdir>,
    /// 本会话工作根：显式 workdir 与 change_dir 覆盖都缺席时的默认工作目录。
    workspace_root: Option<Arc<std::path::PathBuf>>,
    /// OS 级沙箱策略（Linux landlock + seccomp，`[sandbox].os`）。
    /// None = 不启用 OS 强制（默认）。每次 spawn 前 `prepare()`（父进程侧），
    /// pre_exec 里 apply（子进程侧，规避 fork 后 malloc）。
    /// 非 unix 目标仅在装配层被写入、不会被读取（policy 恒 None）。
    #[cfg_attr(not(unix), allow(dead_code))]
    os_sandbox: Option<Arc<dtcloud_code_core::os_sandbox::OsSandboxPolicy>>,
    /// `rm` 改写为移入系统回收站（`[sandbox].trash_rm`，装配层注入；
    /// 构造默认 false 保持单测/旧调用点行为不变——生产链路按 config 注入）。
    trash_rm: bool,
}

impl Bash {
    /// Default local bash tool. 子进程 env 隔离默认开启。
    #[must_use]
    pub fn new() -> Self {
        Self {
            remote: None,
            safe_env: true,
            workdir_override: None,
            workspace_root: None,
            os_sandbox: None,
            trash_rm: false,
        }
    }

    /// 指定本会话工作根：模型未显式传 `workdir`、`change_dir` 也没覆盖时，命令
    /// 在这个目录下执行（并行 + worktree 隔离需要：进程 cwd 是全局的，两个会话
    /// 各自 chdir 会互相踩）。
    #[must_use]
    pub fn with_workspace_root(mut self, root: Arc<std::path::PathBuf>) -> Self {
        self.workspace_root = Some(root);
        self
    }

    /// Attach a remote target so subsequent `execute` calls route the command
    /// over SSH to the remote host. Consumes an `Arc` clone of the target so
    /// every `Bash` instance in a registry shares the same host.
    #[must_use]
    pub fn with_remote(mut self, target: Arc<RemoteTarget>) -> Self {
        self.remote = Some(target);
        self
    }

    /// 是否对子进程应用 env_clear + 安全子集（默认 true）。
    /// 设为 false 关闭隔离，让命令继承父进程完整环境——逃生门。
    #[must_use]
    pub fn with_safe_env(mut self, safe: bool) -> Self {
        self.safe_env = safe;
        self
    }

    /// Attach the shared workdir-override cell written by `change_dir`.
    #[must_use]
    pub fn with_workdir_override(mut self, shared: crate::change_dir::SharedWorkdir) -> Self {
        self.workdir_override = Some(shared);
        self
    }

    /// 注入 OS 沙箱策略（仅本地执行路径生效；远程 ssh 子进程不受本地沙箱约束）。
    #[must_use]
    pub fn with_os_sandbox(
        mut self,
        policy: Arc<dtcloud_code_core::os_sandbox::OsSandboxPolicy>,
    ) -> Self {
        self.os_sandbox = Some(policy);
        self
    }

    /// 启用 `rm` → 系统回收站改写（见 `try_rewrite_rm_to_trash`）。
    #[must_use]
    pub fn with_trash_rm(mut self, enabled: bool) -> Self {
        self.trash_rm = enabled;
        self
    }
}

impl Default for Bash {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    command: String,
    #[serde(default = "default_timeout")]
    timeout_seconds: u64,
    /// If true, spawn the command detached and return immediately with a pid + log path.
    #[serde(default)]
    run_in_background: bool,
    /// Optional working directory for the command (per-agent cwd 第一增量：
    /// 不改变进程全局 cwd，仅作用于本次子进程）。必须存在且为目录。
    #[serde(default)]
    workdir: Option<String>,
}

fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT_SECONDS
}

/// 默认超时（秒）。
const DEFAULT_TIMEOUT_SECONDS: u64 = 120;
/// `timeout_seconds` 上限（秒）：模型可传任意大的超时，把 agent turn
/// 卡在一次 bash 调用上（「思考中」卡死事故的放大器之一）。超过即钳到
/// 该值并在结果里注记。
const MAX_TIMEOUT_SECONDS: u64 = 600;

/// 钳制模型传入的 timeout：返回 `(生效值, 是否被钳)`。
fn clamp_timeout(requested: u64) -> (u64, bool) {
    (
        requested.min(MAX_TIMEOUT_SECONDS),
        requested > MAX_TIMEOUT_SECONDS,
    )
}

/// Resolve and validate the optional `workdir`: canonicalize (collapses
/// `..` and symlinks) and require an existing directory. Returns `None`
/// when no workdir was given (command inherits the process cwd as before).
fn resolve_workdir(
    workdir: &Option<String>,
) -> std::result::Result<Option<std::path::PathBuf>, dtcloud_code_core::error::CoreError> {
    match workdir {
        None => Ok(None),
        Some(w) => {
            let canon = std::path::PathBuf::from(w).canonicalize().map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "workdir '{w}' cannot be resolved: {e}"
                ))
            })?;
            if !canon.is_dir() {
                return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "workdir '{w}' is not a directory"
                )));
            }
            Ok(Some(canon))
        }
    }
}

/// Rewrite a lone middle-of-line `&` to `&&`, leaving `&&` (logical AND)
/// and a trailing `&` (real backgrounding intent) alone.
///
/// Why: the LLM often hands us natural-language phrasings like
/// `"git commit & push"` meaning "commit then push", but `bash -c` will
/// treat the `&` as the background operator and split the command. The
/// user-visible output then looks broken (one half runs detached, the
/// other half errors). Peer agents (Claude Code / Cursor / Aider) sidestep
/// this by either quoting via shell wrappers or training the model to use
/// `&&`; we add a defense-in-depth pass at the tool layer so an uncareful
/// LLM call still does the right thing.
///
/// Rules (evaluated in order):
/// 1. `&` whose previous byte is also `&` → already `&&`, emit single `&`.
/// 2. `&` whose previous non-whitespace byte is `&` (e.g. `ls & & other`)
///    → whitespace-separated pair, treat as `&&` pair, emit single `&`.
/// 3. `&` whose next non-whitespace byte is `&` (e.g. `make & & test`)
///    → first half of `&&`, emit single `&`.
/// 4. `&` followed only by whitespace + EOL → real backgrounding, emit `&`.
/// 5. Otherwise → lone middle-of-line `&` ("commit & push" intent),
///    emit `&&`.
fn normalize_bare_ampersand(cmd: &str) -> String {
    let bytes = cmd.as_bytes();
    let mut out = String::with_capacity(cmd.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'&' {
            // 按**字符**整体拷贝。此前是 `out.push(bytes[i] as char)`——把每个
            // 字节当成 Latin-1 码点，多字节 UTF-8 会被拆成一串字符（'买' 的
            // 三个字节变成 "ä¹°"）。因为这条函数对**每条** bash 命令都跑，
            // 结果是任何带非 ASCII 参数的命令在到达子进程前就已损坏。
            // `&` 是 ASCII，按字节扫描的判断仍然成立；只有拷贝必须跨字符。
            let Some(ch) = cmd[i..].chars().next() else {
                break; // 不可能：i < bytes.len() 且 i 恒在字符边界上
            };
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        // Rule 0：重定向里的 `&` 不是命令分隔符，原样保留。
        //
        // `2>&1` / `>&2` / `<&0`（前一字节是 `>` 或 `<`）与 `&>` / `&>>`
        // （后一字节是 `>`）都是**合法重定向**。把它们改写成 `&&` 会让 shell
        // 直接语法错——实测 `python3 -m unittest discover -v 2>&1` 被改成了
        // `2>&&1`，bash 报「未预期的记号 &」。
        if i > 0 && matches!(bytes[i - 1], b'>' | b'<') {
            out.push('&');
            i += 1;
            continue;
        }
        if bytes.get(i + 1) == Some(&b'>') {
            out.push('&');
            i += 1;
            continue;
        }
        // Rule 1: adjacent '&' in input.
        if i > 0 && bytes[i - 1] == b'&' {
            out.push('&');
            i += 1;
            continue;
        }
        // Look ahead through spaces/tabs to find the next non-whitespace
        // byte. We'll use this both for the rule-3 check and the
        // trailing check (rule 4/5).
        let mut j = i + 1;
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        // Rule 3: next non-ws byte is '&' → we're the first half of &&.
        if j < bytes.len() && bytes[j] == b'&' {
            out.push('&');
            i += 1;
            continue;
        }
        // Rule 2: walk back through whitespace; if we hit a `&`, the
        // current `&` is a whitespace-separated mate to it — preserve as
        // a single `&` to avoid producing `&&&` triples.
        let mut prev = i;
        let mut prev_amp = false;
        while prev > 0 {
            prev -= 1;
            if bytes[prev] != b' ' && bytes[prev] != b'\t' {
                prev_amp = bytes[prev] == b'&';
                break;
            }
        }
        if prev_amp {
            out.push('&');
            i += 1;
            continue;
        }
        // Rules 4/5: trailing vs middle of line.
        let trailing = j >= bytes.len() || bytes[j] == b'\n';
        if trailing {
            out.push('&');
        } else {
            out.push('&');
            out.push('&');
        }
        i += 1;
    }
    out
}

/// Git Bash 常见安装布局（相对 base 目录）。顺序即优先级：`Git\bin` 先于
/// `Git\usr\bin`（两者都是 msys bash，但 `bin` 是 Git for Windows 的首选入口）。
#[cfg(any(windows, test))]
const GIT_BASH_LAYOUTS: &[&[&str]] = &[
    &["Git", "bin", "bash.exe"],
    &["Git", "usr", "bin", "bash.exe"],
    &["Programs", "Git", "bin", "bash.exe"],
    &["Programs", "Git", "usr", "bin", "bash.exe"],
];

/// 路径比较用的规范化：分隔符统一成 `\`、剥掉 `\\?\` 扩展前缀与尾部分隔符、
/// ASCII 小写。Windows 路径比较大小写不敏感，而 PATH 里混用正/反斜杠很常见
/// （Git Bash / MSYS 写入的 PATH 多为正斜杠），旧实现的 `starts_with("{root}\\")`
/// 只认反斜杠，正斜杠的系统目录会被漏判成「非系统目录」而选中 WSL 启动器。
#[cfg(any(windows, test))]
fn normalize_path_for_compare(path: &str) -> String {
    let unified = path.trim().replace('/', "\\");
    // 空输入必须留空：补分隔符的规则只对真路径生效，否则 `path_is_within` 的
    // 「root 为空恒 false」守卫会被 `"\\"` 顶掉。
    if unified.is_empty() {
        return String::new();
    }
    let stripped = unified.strip_prefix(r"\\?\").unwrap_or(&unified);
    let trimmed = stripped.trim_end_matches('\\');
    // 盘符根 `C:\` / `\` 不能被剥成 `C:` / 空串——补回一个分隔符交给前缀比较。
    let normalized = if trimmed.is_empty() || trimmed.ends_with(':') {
        format!("{trimmed}\\")
    } else {
        trimmed.to_string()
    };
    normalized.to_ascii_lowercase()
}

/// `dir` 是否等于 `root` 或位于其下（规范化后比较）；`root` 为空时恒 false。
/// 前缀相同但不是子目录（`C:\WindowsOld` vs `C:\Windows`）必须判 false。
#[cfg(any(windows, test))]
fn path_is_within(dir: &str, root: &str) -> bool {
    let root = normalize_path_for_compare(root);
    if root.is_empty() {
        return false;
    }
    let dir = normalize_path_for_compare(dir);
    if dir == root {
        return true;
    }
    let prefix = if root.ends_with('\\') {
        root
    } else {
        format!("{root}\\")
    };
    dir.starts_with(&prefix)
}

/// `dir` 是否是 Windows 系统目录（或其子目录）。`roots` 同时含 env 原值与
/// canonicalize 后的真实路径：PATH 里可能出现 8.3 短名或经 junction/symlink 的
/// 等价路径，纯字符串比较认不出，对 `dir` 也做一次 canonicalize 兜底。
#[cfg(any(windows, test))]
fn is_system_dir(dir: &std::path::Path, roots: &[String]) -> bool {
    let raw = dir.to_string_lossy();
    if roots.iter().any(|root| path_is_within(&raw, root)) {
        return true;
    }
    match std::fs::canonicalize(dir) {
        Ok(canon) => {
            let canon = canon.to_string_lossy();
            roots.iter().any(|root| path_is_within(&canon, root))
        }
        Err(_) => false,
    }
}

/// 在给定的 base 目录里按常见布局找 Git Bash；都找不到返回 None。
#[cfg(any(windows, test))]
fn find_git_bash(bases: &[std::path::PathBuf]) -> Option<std::path::PathBuf> {
    for base in bases {
        for layout in GIT_BASH_LAYOUTS {
            let candidate = layout.iter().fold(base.clone(), |p, part| p.join(part));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 按 PATH 顺序找第一个不在 Windows 系统目录内的 `bash.exe`；找不到返回 None
/// （调用方退回裸名 `bash`，保留 WSL 兜底）。
#[cfg(any(windows, test))]
fn find_bash_in_path(
    path: &std::ffi::OsStr,
    system_root: Option<&str>,
) -> Option<std::path::PathBuf> {
    let roots: Vec<String> = system_root
        .map(|root| {
            let mut v = vec![root.to_string()];
            if let Ok(canon) = std::fs::canonicalize(root) {
                v.push(canon.to_string_lossy().into_owned());
            }
            v
        })
        .unwrap_or_default();
    for dir in std::env::split_paths(path) {
        if is_system_dir(&dir, &roots) {
            continue;
        }
        let candidate = dir.join("bash.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Git Bash 的 base 目录候选（顺序即优先级）：先环境变量，再常见硬编码安装根。
/// 后者是必需的——沙箱/服务环境下 `ProgramFiles` 等变量可能被裁掉，而那正是
/// 这个兜底存在的场景；没有它时默认安装的 `C:\Program Files\Git` 就找不到了。
#[cfg(windows)]
fn git_bash_base_dirs() -> Vec<std::path::PathBuf> {
    let mut bases = Vec::new();
    for var in [
        "ProgramFiles",
        "ProgramW6432",
        "ProgramFiles(x86)",
        "LOCALAPPDATA",
    ] {
        if let Some(base) = std::env::var_os(var) {
            bases.push(std::path::PathBuf::from(base));
        }
    }
    bases.push(std::path::PathBuf::from(r"C:\Program Files"));
    bases.push(std::path::PathBuf::from(r"C:\Program Files (x86)"));
    bases
}

/// 定位 bash 可执行文件。
///
/// Windows 的 CreateProcess 搜索顺序把系统目录排在 PATH 之前，机器装了 WSL
/// 时裸名 `bash` 会命中 `System32\bash.exe`（WSL 启动器）而不是 Git Bash：
/// 子进程看不到 Windows 环境变量、工作目录/路径语义也全变。优先找 Git Bash
/// 常见安装位置，再按 PATH 顺序找第一个 `bash.exe`（跳过 Windows 系统目录），
/// 都没有才退回裸名保留 WSL 兜底。
#[cfg(windows)]
pub(crate) fn bash_program() -> std::ffi::OsString {
    use std::ffi::OsString;
    use std::sync::OnceLock;
    static RESOLVED: OnceLock<OsString> = OnceLock::new();
    RESOLVED
        .get_or_init(|| {
            if let Some(found) = find_git_bash(&git_bash_base_dirs()) {
                return found.into_os_string();
            }
            let system_root =
                std::env::var_os("SystemRoot").map(|p| p.to_string_lossy().into_owned());
            if let Some(path) = std::env::var_os("PATH") {
                if let Some(found) = find_bash_in_path(&path, system_root.as_deref()) {
                    return found.into_os_string();
                }
            }
            OsString::from("bash")
        })
        .clone()
}

#[cfg(not(windows))]
pub(crate) fn bash_program() -> std::ffi::OsString {
    std::ffi::OsString::from("bash")
}

/// 对子进程应用 env 隔离开关：`safe_env=true` 时 `env_clear()` 然后仅透传
/// `core::util::safe_env_subset` 列出的白名单内变量；`false` 时不动 cmd，
/// 让子进程继承父进程完整环境（逃生门）。
///
/// 抽出来因为 ssh / 本地前台 / 本地后台三条路径都要调用——写三遍
/// 容易漂移。
fn apply_safe_env(cmd: &mut std::process::Command, safe_env: bool) {
    if !safe_env {
        return;
    }
    cmd.env_clear();
    for (k, v) in safe_env_subset() {
        cmd.env(k, v);
    }
}

/// tokio 版本的同名 helper（`tokio::process::Command` 也要单独抽出来——
/// `tokio::process::Command::env_clear` 同样存在但签名/借用与 std 不同，
/// 不能复用 `apply_safe_env`）。
fn apply_safe_env_tokio(cmd: &mut tokio::process::Command, safe_env: bool) {
    if !safe_env {
        return;
    }
    cmd.env_clear();
    for (k, v) in safe_env_subset() {
        cmd.env(k, v);
    }
}

// ───────────────── Windows OS 沙箱执行路径（二期） ─────────────────

/// Windows 受限执行的 env 对：safe_env 时白名单子集，否则继承父环境。
#[cfg(windows)]
fn windows_env_pairs(safe_env: bool) -> Vec<(String, String)> {
    if safe_env {
        safe_env_subset()
    } else {
        std::env::vars().collect()
    }
}

/// Windows 受限模式下 Git Bash 可用性探测（OnceLock 缓存）：
/// 先放行 msys 命名对象（Low 标签），再以受限 token 跑 `bash -c exit`——
/// 放行失败或 bash 仍 fatal（异常环境）时返回 false，工具给出明确指引。
#[cfg(windows)]
fn windows_bash_sandbox_usable() -> bool {
    use std::sync::OnceLock;
    static USABLE: OnceLock<bool> = OnceLock::new();
    *USABLE.get_or_init(|| {
        // 先放行 msys 命名对象（BaseNamedObjects\msys-* 子树打 Low 标签），
        // 再探测受限 bash 真实可用性
        if !dtcloud_code_core::os_sandbox_msys::ensure_msys_relaxed() {
            return false;
        }
        let policy = dtcloud_code_core::os_sandbox::OsSandboxPolicy {
            mode: dtcloud_code_core::os_sandbox::OsSandboxMode::ReadOnly,
            workspace_root: std::env::current_dir().unwrap_or_default(),
            extra_writable: vec![],
        };
        let cmdline = windows_bash_command_line("exit 0");
        let env_pairs = windows_env_pairs(true);
        match dtcloud_code_core::os_sandbox_win::run_capture(&policy, &cmdline, None, &env_pairs) {
            Ok(out) => out.code == Some(0),
            Err(_) => false,
        }
    })
}

/// 把一个 argv 参数按 MSVC CRT 引用规则转义成单个命令行 token。
///
/// 真实 CRT 规则（`CommandLineToArgvW` 约定，反斜杠处理是**统一的**）：
/// - 连续 `n` 个反斜杠，仅当其后紧跟 `"`（无论该引号是转义引号 `\"` 还是
///   开/闭引号）或参数结尾时翻倍为 `2n`；否则原样保留（字面量）。
///   引号内外规则一致——CRT 不区分，解析器也不区分。
/// - 需要字面 `"` 时前导一个反斜杠转义（`\"`）；此时反斜杠串紧邻 `"`，
///   按上面的翻倍规则处理。
/// - 空串或含空格/Tab/双引号的参数必须用双引号包裹。
///
/// 推论：`C:\path\` 这类尾部反斜杠（需包裹、紧邻收尾引号）必须翻倍为
/// `C:\path\\`，否则收尾引号前的反斜杠会把它转义掉。
///
/// 此前 `windows_bash_command_line` 用「全部反斜杠翻倍 + 双引号包裹」的保守
/// 拼接，且只转义 `"` 不处理引号边界——命令含 `"` 时 CRT 解析可能把参数
/// 边界错位，让 bash 收到被截断/重组的命令行。本函数逐字符精确转义，
/// 保证 bash 的 `argv[1]` 与原始 command 逐字节一致。
///
/// 条件编译：唯一生产调用方 `windows_bash_command_line` 是 `cfg(windows)`，
/// 而跨平台的 CRT 解析往返测试要在 Linux 上跑，故仅在 windows 或 test 下编译
/// ——否则非 Windows 构建会得到一个未使用函数的 dead_code 警告（CI 的
/// `clippy -D warnings` 会判失败）。
#[cfg(any(windows, test))]
#[must_use]
fn escape_win32_argv_token(s: &str) -> String {
    // 含空格/Tab/引号或为空 → 需要引号包裹。
    let needs_quotes = s.is_empty() || s.contains([' ', '\t', '"']);
    let mut out = String::with_capacity(s.len() + 2);
    if needs_quotes {
        out.push('"');
    }
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        match bytes[i] {
            b'\\' => {
                // 数连续反斜杠。
                let mut bs = 0;
                while i + bs < len && bytes[i + bs] == b'\\' {
                    bs += 1;
                }
                // 反斜杠串紧邻 `"` 或参数结尾 → 翻倍（CRT 统一规则）。
                let next = bytes.get(i + bs).copied();
                let double = matches!(next, Some(b'"') | None);
                let emit = if double { bs * 2 } else { bs };
                out.push_str(&"\\".repeat(emit));
                i += bs;
            }
            b'"' => {
                // 双引号：需包裹时一律 `\"` 转义为字面引号。
                if needs_quotes {
                    out.push_str("\\\"");
                } else {
                    out.push('"');
                }
                i += 1;
            }
            _ => {
                // 与 normalize_bare_ampersand 同一类问题：逐字节 `b as char`
                // 会把多字节 UTF-8 拆成 Latin-1 字符（Windows 上带中文参数的
                // 命令行同样会被毁）。按字符整体拷贝。
                let Some(ch) = s[i..].chars().next() else {
                    break; // 不可能：i < len 且 i 恒在字符边界上
                };
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    if needs_quotes {
        out.push('"');
    }
    out
}

/// 把 `bash -c <command>` 组装成 CreateProcessAsUser 的命令行。
///
/// command 经 [`escape_win32_argv_token`] 转义为单个字面 argv token——bash 的
/// `argv[1]` 与原始 command 逐字节一致，杜绝命令行边界错位。门控
/// （`check_dangerous_command`）检查的就是这份原始 command 串。
#[cfg(windows)]
fn windows_bash_command_line(command: &str) -> String {
    let bash = bash_program();
    format!(
        "{} -c {}",
        escape_win32_argv_token(&bash.to_string_lossy()),
        escape_win32_argv_token(command)
    )
}

#[async_trait]
impl Tool for Bash {
    fn name(&self) -> &'static str {
        "Bash"
    }

    fn description(&self) -> &'static str {
        "Run a shell command and return its stdout and stderr. Use timeout_seconds to limit execution time (default 120s, max 600s). Set run_in_background=true to spawn a detached command and return immediately with the OS pid + log path (use Bash `tail -f ~/.dtcloud-code/bg/<handle>.log` to follow)."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "Shell command to run" },
                "timeout_seconds": { "type": "integer", "description": "Timeout in seconds (default 120, max 600). Ignored when run_in_background=true." },
                "run_in_background": { "type": "boolean", "description": "If true, spawn detached and return the OS pid + log path immediately instead of waiting for output.", "default": false },
                "workdir": { "type": "string", "description": "Optional working directory for the command (must exist). Defaults to the process cwd." }
            },
            "required": ["command"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // 钳制 timeout 上限：模型可传任意大的 timeout_seconds 把 agent
        // turn 卡在一次 bash 调用上。被钳时在结果里注记生效值。
        let (timeout_seconds, timeout_clamped) = clamp_timeout(args.timeout_seconds);

        // Normalize the natural-language "&" trap. The LLM often emits
        // "git commit & push" meaning "commit then push"; bash -c would
        // split that at the '&' and the visible output goes haywire.
        // Convert middle-of-line bare '&' to '&&' before any other
        // processing, so the dangerous-command check and remote/foreground
        // paths all see the intended command.
        let command = normalize_bare_ampersand(&args.command);

        // Pre-flight safety net: refuse obviously destructive commands
        // (rm -rf /, dd to device, mkfs, fork bombs, …). This runs regardless
        // of permission policy, since policy is string-pattern based and the
        // dangerous-command heuristics catch aliases the policy may miss.
        // Runs identically for local and remote — the remote host's filesystem
        // is no less worth protecting than the local one.
        if let Some(reason) = check_dangerous_command(&command) {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "Refused by bash safety check: {reason}. If this is a false positive, run the command manually."
            )));
        }

        // rm → 系统回收站改写：仅本地路径、且整条命令是单个 rm 调用时接管
        // （复合命令/带分隔符的一律放行原流程）。接管的调用不再 spawn bash。
        if self.trash_rm && self.remote.is_none() {
            if let Some(result) = try_rewrite_rm_to_trash(&command).await {
                return result;
            }
        }

        // workdir（可选）：仅作用于本次子进程，不改进程全局 cwd。
        // 回退顺序：显式参数 → change_dir 覆盖 → 本会话工作根。
        let workdir = resolve_workdir(&args.workdir)?
            .or_else(|| {
                self.workdir_override
                    .as_ref()
                    .and_then(|cell| cell.read().ok().and_then(|g| g.clone()))
            })
            .or_else(|| {
                self.workspace_root
                    .as_deref()
                    .map(|root| root.to_path_buf())
            });

        // 档A remote workspace: route over SSH to the remote host. We reuse the
        // system `ssh` client (no SSH library) so the user's `~/.ssh/config`
        // aliases, ControlMaster multiplexing, and agent forwarding all work.
        // BatchMode=yes refuses interactive prompts (no hung passphrase mid-run);
        // ConnectTimeout=10 bounds the wait per call (a dead host surfaces
        // quickly rather than stalling the agent loop).
        if let Some(remote) = &self.remote {
            // run_in_background over ssh is not supported in档A — detached spawn
            // over ssh would need a remote log path and pid回传 (档B territory).
            if args.run_in_background {
                return Err(dtcloud_code_core::error::CoreError::ToolError(
                    "run_in_background is not supported over --remote (档A); drop the flag or wait synchronously".to_string(),
                ));
            }
            let mut ssh = tokio::process::Command::new("ssh");
            ssh.kill_on_drop(true);
            ssh.args(["-o", "BatchMode=yes"]);
            ssh.args(["-o", "ConnectTimeout=10"]);
            ssh.args(["-o", "StrictHostKeyChecking=accept-new"]);
            apply_safe_env_tokio(&mut ssh, self.safe_env);
            if let Some(port) = remote.port() {
                ssh.arg("-p").arg(port.to_string());
            }
            ssh.arg(remote.host_arg());
            // workdir 在远端同样生效：cd 失败即整条命令失败（&& 短路）。
            let remote_cmd = match &workdir {
                Some(wd) => format!(
                    "cd '{}' && {}",
                    wd.display().to_string().replace('\'', r"'\''"),
                    command
                ),
                None => command.clone(),
            };
            ssh.arg(format!("'{}'", remote_cmd.replace('\'', r"'\''")));
            let output = tokio::time::timeout(
                std::time::Duration::from_secs(timeout_seconds),
                ssh.output(),
            )
            .await
            .map_err(|_| {
                dtcloud_code_core::error::CoreError::ToolError(
                    "remote command timed out".to_string(),
                )
            })?
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to run remote command: {e}"
                ))
            })?;
            let mut out = render_output(&output.stdout, &output.stderr, output.status);
            if timeout_clamped {
                out.push_str(&format!(
                    "\n[note: timeout_seconds clamped to {MAX_TIMEOUT_SECONDS}s]"
                ));
            }
            return Ok(out);
        }

        if args.run_in_background {
            return self.spawn_background(&command, workdir).await;
        }

        // Windows OS 沙箱（restricted token + Low IL）：无 pre_exec 挂点，
        // 整个 spawn 走 os_sandbox_win 的 CreateProcessAsUserW 封装。
        // Git Bash 兼容：msys 运行时依赖 \BaseNamedObjects\msys-* 命名对象，
        // 守卫内先放行该子树（打 Low 标签）再探测受限 bash 真实可用性；
        // 放行失败/异常环境仍给出明确指引，避免静默劣化。
        #[cfg(windows)]
        if let Some(policy) = &self.os_sandbox {
            use std::os::windows::process::ExitStatusExt;
            if !windows_bash_sandbox_usable() {
                return Err(dtcloud_code_core::error::CoreError::ToolError(
                    "Windows OS 沙箱与 Git Bash 的 msys 运行时不兼容（Low IL 无法创建 msys 全局命名对象）。
                     请将 [sandbox].os 设为 \"off\"（或等待 msys 命名对象放行支持），
                     或在 Linux 上使用完整沙箱。".to_string(),
                ));
            }
            let env_pairs = windows_env_pairs(self.safe_env);
            let cmdline = windows_bash_command_line(&command);
            let cwd = workdir.clone();
            let policy = policy.clone();
            // run_capture 是阻塞 FFI（含等待子进程），放阻塞线程 + 沿用
            // 前台超时。cancel token 让看门线程在超时或上层取消时
            // TerminateProcess，避免沙箱子进程与阻塞线程一起泄漏。
            let cancel = tokio_util::sync::CancellationToken::new();
            let _cancel_guard = CancelOnDrop(cancel.clone());
            let blocking_cancel = cancel.clone();
            let spawned = tokio::task::spawn_blocking(move || {
                dtcloud_code_core::os_sandbox_win::run_capture_cancellable(
                    &policy,
                    &cmdline,
                    cwd.as_deref(),
                    &env_pairs,
                    &blocking_cancel,
                )
            });
            let timed =
                tokio::time::timeout(std::time::Duration::from_secs(timeout_seconds), spawned)
                    .await;
            let output = match timed {
                Ok(joined) => joined
                    .map_err(|e| {
                        dtcloud_code_core::error::CoreError::ToolError(format!(
                            "sandboxed spawn failed: {e}"
                        ))
                    })?
                    .map_err(|e| {
                        dtcloud_code_core::error::CoreError::ToolError(format!(
                            "failed to run sandboxed command: {e}"
                        ))
                    })?,
                Err(_) => {
                    // 先触发 token 击杀子进程，再向模型报超时。
                    cancel.cancel();
                    return Err(dtcloud_code_core::error::CoreError::ToolError(
                        "command timed out".to_string(),
                    ));
                }
            };
            let status = match output.code {
                Some(code) => std::process::ExitStatus::from_raw(code as u32),
                None => std::process::ExitStatus::from_raw(1),
            };
            let mut out = render_output(&output.stdout, &output.stderr, status);
            if timeout_clamped {
                out.push_str(&format!(
                    "
[note: timeout_seconds clamped to {MAX_TIMEOUT_SECONDS}s]"
                ));
            }
            return Ok(out);
        }
        if args.run_in_background {
            return self.spawn_background(&command, workdir).await;
        }

        // 本地 OS 沙箱（Linux landlock + seccomp）：父进程侧 prepare，
        // spawn 的 pre_exec 里 apply。prepare 失败 fail-closed——显式开启
        // 沙箱的用户应得到响亮的错误而不是静默降级（非 Linux 平台 policy
        // 恒为 None，不会走到 prepare）。cfg(unix)：pre_exec 仅 unix 存在。
        #[cfg(unix)]
        let prepared_sandbox = match &self.os_sandbox {
            Some(policy) => Some(std::sync::Arc::new(
                policy
                    .prepare()
                    .map_err(dtcloud_code_core::error::CoreError::ToolError)?,
            )),
            None => None,
        };

        let output = tokio::time::timeout(std::time::Duration::from_secs(timeout_seconds), {
            let mut cmd = tokio::process::Command::new(bash_program());
            cmd.kill_on_drop(true).arg("-c").arg(&command);
            apply_safe_env_tokio(&mut cmd, self.safe_env);
            if let Some(wd) = &workdir {
                cmd.current_dir(wd);
            }
            #[cfg(unix)]
            if let Some(prepared) = &prepared_sandbox {
                let prepared = std::sync::Arc::clone(prepared);
                unsafe {
                    cmd.pre_exec(move || prepared.apply().map_err(std::io::Error::other));
                }
            }
            cmd.output()
        })
        .await
        .map_err(|_| {
            dtcloud_code_core::error::CoreError::ToolError("command timed out".to_string())
        })?
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("failed to run command: {e}"))
        })?;

        let mut out = render_output(&output.stdout, &output.stderr, output.status);
        if timeout_clamped {
            out.push_str(&format!(
                "\n[note: timeout_seconds clamped to {MAX_TIMEOUT_SECONDS}s]"
            ));
        }
        Ok(out)
    }
}

/// Format the cleaned stdout + stderr + exit code into the LLM-facing string.
/// Extracted from `execute` so the remote (ssh) and local (bash) paths render
/// identically — both clean the output (Token Efficient Mode) and append the
/// exit code on non-zero status.
fn render_output(stdout: &[u8], stderr: &[u8], status: std::process::ExitStatus) -> String {
    let raw_stdout = String::from_utf8_lossy(stdout);
    let raw_stderr = String::from_utf8_lossy(stderr);

    // Clean stdout/stderr before sending to the LLM (MiMo Token Efficient
    // Mode): strip ANSI/progress noise, redact secrets, elide long lines.
    // Never-worse gate keeps raw bytes if cleaning didn't shrink output.
    // NB: only the inline LLM-facing text is cleaned — disk/TUI keep raw.
    let stdout = crate::output_clean::clean_bash_output(&raw_stdout).0;
    let stderr = crate::output_clean::clean_bash_output(&raw_stderr).0;

    let mut result = String::new();
    if !stdout.is_empty() {
        result.push_str(&stdout);
    }
    if !stderr.is_empty() {
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str("[stderr] ");
        result.push_str(&stderr);
    }

    if !status.success() {
        result.push_str(&format!("\n[exit code: {}]", status.code().unwrap_or(-1)));
    }

    result
}

impl Bash {
    /// Spawn a detached command, redirecting stdout+stderr to a log file,
    /// and return immediately with the real OS pid + log path.
    async fn spawn_background(
        &self,
        command: &str,
        workdir: Option<std::path::PathBuf>,
    ) -> Result<String> {
        // Local handle only labels the log file; it is NOT the pid we return.
        let handle = BG_HANDLE.fetch_add(1, Ordering::SeqCst);
        // env_clear 开关需在 spawn_blocking 闭包内用到，提前 clone
        // （否则闭包 borrow `&self` 不能 outlive `'static`）。
        let safe_env = self.safe_env;
        // `$HOME` may be unset on minimal containers — in that case the
        // bg process still runs (the user's command output just has no
        // on-disk log to tail). The caller gets a clear "no log" line
        // instead of a relative path that resolves into cwd.
        let log_path_opt = bg_log_path(handle);
        let log_path_display = match &log_path_opt {
            Some(p) => p.clone(),
            None => "<no log: $HOME unset>".to_string(),
        };
        // 登记（只记录、不终止）：退出时把仍存活的后台任务报给用户，避免
        // 「agent 起过什么」在长会话里彻底失忆。命令预览在这里就取好——后面
        // 它被 move 进 spawn 闭包了。
        let command_preview = preview_command(command);
        let log_for_registry = log_path_opt.clone();

        let cmd_for_spawn = command.to_string();
        // 后台受限路径需要 policy；仅在 Windows 沙箱路径消费（Linux 走下方
        // prepare + pre_exec），故在 cfg(windows) 内声明避免 unix 下未使用。
        #[cfg(windows)]
        let os_sandbox_ref = self.os_sandbox.clone();

        // OS 沙箱：后台路径同样生效（非 Linux 平台 policy 恒为 None，
        // prepare 不会被调用）。cfg(unix)：下方 pre_exec 仅 unix 存在。
        #[cfg(unix)]
        let prepared_sandbox = match &self.os_sandbox {
            Some(policy) => Some(std::sync::Arc::new(
                policy
                    .prepare()
                    .map_err(dtcloud_code_core::error::CoreError::ToolError)?,
            )),
            None => None,
        };

        // Detached spawn: std{out,err} → log file (when available), stdin
        // → /dev/null, process detached from the agent's process group.
        // We return the real OS pid reported by the kernel so callers can
        // actually `kill <pid>` (previously we returned this counter, which
        // made the advertised pid useless).
        let pid = tokio::task::spawn_blocking(move || -> std::io::Result<u32> {
            // Windows OS 沙箱：后台路径同样走受限 spawn（stdio=日志文件）
            #[cfg(windows)]
            if let (Some(policy), Some(log_path)) = (&os_sandbox_ref, log_path_opt.as_deref()) {
                let env_pairs = windows_env_pairs(safe_env);
                let cmdline = windows_bash_command_line(&cmd_for_spawn);
                return dtcloud_code_core::os_sandbox_win::run_detached(
                    policy,
                    &cmdline,
                    workdir.as_deref(),
                    &env_pairs,
                    std::path::Path::new(log_path),
                )
                .map_err(|e| std::io::Error::other(e.to_string()));
            }
            let log_file = match log_path_opt {
                Some(path) => Some(
                    std::fs::OpenOptions::new()
                        .create(true)
                        .write(true)
                        .truncate(true)
                        .open(&path)?,
                ),
                None => None,
            };

            let mut child = std::process::Command::new(bash_program());
            child.arg("-c").arg(&cmd_for_spawn);
            apply_safe_env(&mut child, safe_env);
            if let Some(wd) = &workdir {
                child.current_dir(wd);
            }
            child.stdin(std::process::Stdio::null());
            if let Some(ref lf) = log_file {
                child.stdout(lf.try_clone()?);
                child.stderr(lf.try_clone()?);
            } else {
                // `$HOME` unset: drop stdout/stderr (no log file to
                // write to). The child still runs detached.
                child.stdout(std::process::Stdio::null());
                child.stderr(std::process::Stdio::null());
            }

            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                let sandbox_to_apply = prepared_sandbox;
                unsafe {
                    child.pre_exec(move || {
                        // 成为新会话组长，脱离控制终端，父进程退出后仍继续运行
                        let _ = setsid();
                        // OS 沙箱在脱离会话之后应用（单闭包注册，顺序确定）
                        if let Some(prepared) = &sandbox_to_apply {
                            prepared.apply().map_err(std::io::Error::other)?;
                        }
                        Ok(())
                    });
                }
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                // DETACHED_PROCESS: 脱离父进程的控制台会话
                // CREATE_NO_WINDOW: 不弹出新的控制台窗口
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                child.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
            }

            // spawn() 返回一个脱离的子进程；其 id() 即内核 pid。
            // Unix 上 setsid() 已使其脱离会话，Windows 上 DETACHED_PROCESS 同理，
            // 故子进程在本闭包返回后仍持续运行。起收割线程 wait 它，
            // 避免子进程退出后变成僵尸（父进程从不 wait 会留 <defunct>）。
            let mut child = child.spawn()?;
            let pid = child.id();
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(pid)
        })
        .await
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("spawn task failed: {e}"))
        })?
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to spawn background command: {e}"
            ))
        })?;

        // 登记成功启动的后台任务（仅记录，不做任何终止）。
        crate::bg_registry::register(crate::bg_registry::BackgroundJob {
            pid,
            command: command_preview,
            log: log_for_registry,
        });

        Ok(format!(
            "Started in background.\npid: {pid}\nlog: {log_path_display}\nFollow output with: tail -f {log_path_display}"
        ))
    }
}

/// 把命令压成单行并截断，作为登记表里的「这是哪条命令」。
fn preview_command(command: &str) -> String {
    const MAX: usize = 120;
    let single_line: String = command.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.chars().count() <= MAX {
        return single_line;
    }
    let truncated: String = single_line.chars().take(MAX).collect();
    format!("{truncated}…")
}

// setsid(2) 将子进程脱离控制终端。内联声明以避免为单次调用引入 libc crate。
#[cfg(unix)]
extern "C" {
    fn setsid() -> i32;
}

// ───────────────────── rm → 系统回收站改写 ─────────────────────

/// 使改写 bail 的 shell 元字符：命令一旦包含这些就不再是"单个 rm 调用"
/// （复合命令、重定向、命令替换、变量展开），放行原流程交权限门处置。
const RM_REWRITE_METACHARS: [char; 10] = ['&', '|', ';', '`', '(', ')', '>', '<', '$', '\n'];

/// rm 改写支持的 flag 集合：-r/-R（递归）与 -f（忽略不存在）及其组合
/// （-rf/-fr/-Rf…）。出现任何其他 flag（-i/--interactive/-v/--…）一律不接管。
fn is_supported_rm_flag_char(c: char) -> bool {
    matches!(c, 'r' | 'R' | 'f')
}

/// 最小 shell 词法切分：空白分隔、支持成对的单/双引号（引号内保留空白）。
/// 引号不成对返回 None（宁可不接管也不解析错路径）。
fn tokenize_simple(command: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in command.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => match ch {
                '\'' | '"' => quote = Some(ch),
                c if c.is_whitespace() => {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                }
                c => current.push(c),
            },
        }
    }
    if quote.is_some() {
        return None;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Some(tokens)
}

/// 尝试把整条命令识别为"可接管的 rm 调用"。返回 None 表示不满足接管条件
/// （调用方继续原流程）；Some((paths, recursive, force)) 表示可改写。
fn parse_plain_rm(command: &str) -> Option<(Vec<String>, bool, bool)> {
    if command
        .chars()
        .any(|c| RM_REWRITE_METACHARS.contains(&c) || c == '\r')
    {
        return None;
    }
    let tokens = tokenize_simple(command)?;
    let mut iter = tokens.into_iter();
    if iter.next()? != "rm" {
        return None;
    }
    let mut recursive = false;
    let mut force = false;
    let mut paths = Vec::new();
    for token in iter {
        if token.starts_with('-') && token.len() > 1 {
            // flag 簇（-rf）：每个字符都必须在支持集合内
            if !token.chars().skip(1).all(is_supported_rm_flag_char) {
                return None;
            }
            recursive |= token.contains('r') || token.contains('R');
            force |= token.contains('f');
        } else {
            paths.push(token);
        }
    }
    if paths.is_empty() {
        // rm 无操作数：交给真实 rm 输出它的用法错误，语义一致
        return None;
    }
    Some((paths, recursive, force))
}

/// rm → 系统回收站：把"整条命令是单个 rm 调用"的场景改写为移入回收站
/// （Windows 回收站 / Linux freedesktop Trash），可从系统回收站恢复。
/// 返回 Some(Result) 表示已接管；None 表示不满足条件，走原 bash 流程。
/// 输出仿 rm：成功无输出（附一行回收站注记）；`-f` 静默吞"文件不存在"；
/// 无 `-f` 时缺失文件按 rm 语义报错（stderr 文案 + exit 1）。
async fn try_rewrite_rm_to_trash(command: &str) -> Option<Result<String>> {
    let (paths, recursive, force) = parse_plain_rm(command)?;

    // trash crate 走系统 API（Windows COM / freedesktop），放阻塞线程执行
    let moved = tokio::task::spawn_blocking(move || -> Vec<(String, std::io::Result<()>)> {
        paths
            .into_iter()
            .map(|path| {
                let result = if !std::path::Path::new(&path).exists() {
                    // 与 rm 一致：-f 静默；否则报 cannot remove
                    if force {
                        Ok(())
                    } else {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            "No such file or directory",
                        ))
                    }
                } else if !recursive && std::path::Path::new(&path).is_dir() {
                    // 与 rm 一致：不带 -r 删目录报错
                    Err(std::io::Error::new(
                        std::io::ErrorKind::IsADirectory,
                        "is a directory",
                    ))
                } else {
                    trash::delete(&path).map_err(std::io::Error::other)
                };
                (path, result)
            })
            .collect()
    })
    .await;

    let moved = match moved {
        Ok(moved) => moved,
        Err(e) => {
            return Some(Err(dtcloud_code_core::error::CoreError::ToolError(
                format!("trash task failed: {e}"),
            )));
        }
    };

    let mut out = String::new();
    let mut failed = false;
    for (path, result) in moved {
        match result {
            Ok(()) => {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&format!("[trash] moved to recycle bin: {path}"));
            }
            Err(e) => {
                failed = true;
                if !out.is_empty() {
                    out.push('\n');
                }
                // 仿 rm 的 stderr 文案；trash 失败也走同一出口（exit 1）
                out.push_str(&format!("rm: cannot remove '{path}': {e}"));
            }
        }
    }
    if failed {
        out.push_str("\n[exit code: 1]");
    } else {
        out.push_str(
            "\n[note: rm was rewritten to a move into the OS recycle bin/trash; recoverable from there]",
        );
    }
    Some(Ok(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 配了工作根且没有显式 workdir / change_dir 覆盖时，命令在工作根下执行。
    ///
    /// 这是并行 + worktree 隔离的落点：不给根的话子进程会继承进程 cwd，两个会话
    /// 就会在同一个目录里互相踩。
    #[tokio::test]
    async fn workspace_root_becomes_default_workdir() {
        let root = std::env::temp_dir().join(format!("rooted-bash-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();

        let out = Bash::new()
            .with_workspace_root(std::sync::Arc::new(root.clone()))
            .execute(serde_json::json!({ "command": "pwd" }))
            .await
            .expect("bash under workspace root");

        // Windows/MSYS 的 pwd 输出 POSIX 风格路径（/tmp/...），canonicalize 认不出；
        // 同 bash_workdir_runs_command_in_given_dir：统一断言目录名，非 Windows 下
        // 再额外比对 canonical 全路径。
        let file_name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        assert!(
            out.contains(&file_name),
            "pwd 应落在工作根下，实际输出: {out:?}"
        );
        // 比较 canonicalize 后的路径：临时目录可能经符号链接（macOS /tmp）。
        #[cfg(not(windows))]
        {
            let want = root.canonicalize().unwrap_or_else(|_| root.clone());
            let got = std::path::Path::new(out.trim())
                .canonicalize()
                .unwrap_or_else(|_| std::path::PathBuf::from(out.trim()));
            assert_eq!(got, want, "pwd 应落在工作根下，实际输出: {out:?}");
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    // ── normalize_bare_ampersand ─────────────────────────────────────
    // The LLM often hands us natural-language phrasings like
    // "git commit & push" meaning "commit then push". Without
    // normalization, bash -c would treat `&` as the background operator
    // and split the command. These tests pin the normalization rules.

    #[test]
    fn normalize_middle_ampersand_becomes_double() {
        // The exact scenario from the bug report.
        assert_eq!(
            normalize_bare_ampersand("git commit & push"),
            "git commit && push"
        );
    }

    #[test]
    fn normalize_leaves_existing_double_ampersand_alone() {
        assert_eq!(
            normalize_bare_ampersand("make build && make test"),
            "make build && make test"
        );
    }

    /// 回归：shell 重定向里的 `&` 是语法成分，不是分隔符。
    ///
    /// 实测事故：`python3 -m unittest discover -v 2>&1` 被改写成 `2>&&1`，
    /// bash 报「未预期的记号 &」，模型得多花一轮重试。
    #[test]
    fn normalize_preserves_shell_redirections() {
        assert_eq!(
            normalize_bare_ampersand("python3 -m unittest discover -v 2>&1"),
            "python3 -m unittest discover -v 2>&1"
        );
        assert_eq!(normalize_bare_ampersand("cmd >&2"), "cmd >&2");
        assert_eq!(normalize_bare_ampersand("cmd <&0"), "cmd <&0");
        assert_eq!(normalize_bare_ampersand("cmd &>out.log"), "cmd &>out.log");
        assert_eq!(normalize_bare_ampersand("cmd &>>out.log"), "cmd &>>out.log");
        // 重定向之后若还有真正的「自然语言 and」，那个仍然要改写。
        assert_eq!(
            normalize_bare_ampersand("make 2>&1 & make test"),
            "make 2>&1 && make test"
        );
        // 与中文参数共存互不影响。
        assert_eq!(
            normalize_bare_ampersand("python3 脚本.py 参数 2>&1"),
            "python3 脚本.py 参数 2>&1"
        );
    }

    /// 回归：多字节 UTF-8 必须原样保留。
    ///
    /// 旧实现逐字节 `bytes[i] as char`（按 Latin-1 变字符），'买' 的三个字节
    /// 会变成 "ä¹°"——这条函数对**每条** bash 命令都跑，于是任何带非 ASCII
    /// 参数的命令在子进程收到前就已经损坏（用户可见症状：中文变乱码）。
    #[test]
    fn normalize_preserves_multibyte_characters() {
        assert_eq!(normalize_bare_ampersand("echo 买牛奶"), "echo 买牛奶");
        assert_eq!(
            normalize_bare_ampersand("python3 脚本.py 参数"),
            "python3 脚本.py 参数"
        );
        // `&` 改写与中文保真必须同时成立。
        assert_eq!(
            normalize_bare_ampersand("echo 买牛奶 & echo 好的"),
            "echo 买牛奶 && echo 好的"
        );
        // emoji（4 字节）同理。
        assert_eq!(normalize_bare_ampersand("echo 🚀"), "echo 🚀");
    }

    #[test]
    fn normalize_keeps_trailing_background_ampersand() {
        // User/LLM genuinely means "background this": don't change.
        assert_eq!(normalize_bare_ampersand("sleep 10 &"), "sleep 10 &");
        // Same with a trailing newline.
        assert_eq!(normalize_bare_ampersand("sleep 10 &\n"), "sleep 10 &\n");
    }

    #[test]
    fn normalize_handles_multiple_middle_ampersands() {
        assert_eq!(
            normalize_bare_ampersand("echo a & echo b & echo c"),
            "echo a && echo b && echo c"
        );
    }

    #[test]
    fn normalize_ignores_ampersand_inside_double_ampersand() {
        // First '&' of "&&" must not be doubled; the second '&' must not
        // be doubled either (it's already part of the pair).
        assert_eq!(normalize_bare_ampersand("ls & & other"), "ls & & other");
    }

    #[test]
    fn normalize_handles_tabs_as_whitespace() {
        assert_eq!(normalize_bare_ampersand("foo\t&\tbar"), "foo\t&&\tbar");
    }

    #[test]
    fn normalize_is_noop_when_no_ampersand() {
        assert_eq!(
            normalize_bare_ampersand("echo hello world"),
            "echo hello world"
        );
        assert_eq!(normalize_bare_ampersand(""), "");
    }

    // ── timeout_seconds 上限钳制 ─────────────────────────────────────
    // 模型可传任意大的 timeout_seconds 把 agent turn 卡死（「思考中」
    // 卡死事故的放大器）。超过 600s 必须钳到 600 并在结果里注记。

    #[test]
    fn clamp_timeout_caps_at_max() {
        assert_eq!(clamp_timeout(120), (120, false));
        assert_eq!(clamp_timeout(600), (600, false));
        assert_eq!(clamp_timeout(601), (600, true));
        assert_eq!(clamp_timeout(u64::MAX), (600, true));
    }

    #[tokio::test]
    async fn bash_over_max_timeout_is_clamped_and_noted() {
        let out = Bash::new()
            .execute(serde_json::json!({
                "command": "echo clamp-ok",
                "timeout_seconds": 999999
            }))
            .await
            .unwrap();
        assert!(out.contains("clamp-ok"), "missing stdout: {out}");
        assert!(
            out.contains("timeout_seconds clamped to 600"),
            "missing clamp note: {out}"
        );
    }

    #[tokio::test]
    async fn bash_within_max_timeout_has_no_clamp_note() {
        let out = Bash::new()
            .execute(serde_json::json!({
                "command": "echo no-clamp",
                "timeout_seconds": 600
            }))
            .await
            .unwrap();
        assert!(out.contains("no-clamp"), "missing stdout: {out}");
        assert!(!out.contains("clamped"), "unexpected clamp note: {out}");
    }

    #[tokio::test]
    async fn bash_normalizes_lone_middle_ampersand() {
        // End-to-end: simulate the bug-report scenario using `echo` so we
        // don't actually need git on the test host. Without the fix, the
        // command would be split at '&' and the second `echo push` would
        // run detached — sometimes returning before stdout is captured.
        // With the fix, `&&` runs serially and both echoes appear.
        let out = Bash::new()
            .execute(serde_json::json!({
                "command": "echo commit & echo push",
                "timeout_seconds": 5
            }))
            .await
            .unwrap();
        assert!(out.contains("commit"), "missing 'commit' in: {out}");
        assert!(out.contains("push"), "missing 'push' in: {out}");
    }

    #[tokio::test]
    async fn bash_preserves_trailing_background_ampersand() {
        // Backgrounding should still work — only middle-of-line `&` is
        // normalized. `true &` runs `true` in background and exits 0
        // immediately, so we just check the call returns.
        let out = Bash::new()
            .execute(serde_json::json!({
                "command": "true &",
                "timeout_seconds": 5
            }))
            .await
            .unwrap();
        // We don't assert on stdout (background processes may not flush
        // before our wait); the contract is "doesn't crash, doesn't
        // double-ampersand into something that fails".
        assert!(!out.contains("error"), "unexpected error: {out}");
    }

    #[tokio::test]
    async fn bash_foreground_returns_stdout() {
        let out = Bash::new()
            .execute(serde_json::json!({ "command": "echo foreground-ok", "timeout_seconds": 5 }))
            .await
            .unwrap();
        assert!(out.contains("foreground-ok"));
    }

    #[tokio::test]
    async fn bash_workdir_runs_command_in_given_dir() {
        let dir = std::env::temp_dir().join(format!("dtcloud-bash-wd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = Bash::new()
            .execute(serde_json::json!({
                "command": "pwd",
                "timeout_seconds": 5,
                "workdir": dir.to_string_lossy(),
            }))
            .await
            .unwrap();
        // Windows/MSYS 的 pwd 输出 POSIX 风格路径（/c/Users/...），与
        // canonicalize 的 \?\C:\... 无法直接比对；统一断言目录名 +
        // 非_WINDOWS 下额外比对 canonical 全路径。
        let file_name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        assert!(
            out.contains(&file_name),
            "pwd must report the workdir: {out}"
        );
        #[cfg(not(windows))]
        {
            let canon = dir.canonicalize().unwrap();
            assert!(
                out.contains(&canon.display().to_string()),
                "pwd must report the workdir: {out}"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn bash_falls_back_to_change_dir_override() {
        let dir = std::env::temp_dir().join(format!("dtcloud-bash-ovr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let shared = crate::change_dir::new_shared_workdir();
        crate::change_dir::ChangeDir::new(Arc::clone(&shared))
            .execute(serde_json::json!({ "path": dir.to_string_lossy() }))
            .await
            .unwrap();

        let out = Bash::new()
            .with_workdir_override(Arc::clone(&shared))
            .execute(serde_json::json!({ "command": "pwd", "timeout_seconds": 5 }))
            .await
            .unwrap();
        assert!(
            out.contains(dir.file_name().unwrap().to_string_lossy().as_ref()),
            "pwd must report the change_dir override: {out}"
        );
        #[cfg(not(windows))]
        {
            let canon = dir.canonicalize().unwrap();
            assert!(
                out.contains(&canon.display().to_string()),
                "pwd must report the change_dir override: {out}"
            );
        }

        // An explicit `workdir` arg wins over the override.
        let other = std::env::temp_dir().join(format!("dtcloud-bash-ovr2-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        let out = Bash::new()
            .with_workdir_override(shared)
            .execute(serde_json::json!({
                "command": "pwd",
                "timeout_seconds": 5,
                "workdir": other.to_string_lossy(),
            }))
            .await
            .unwrap();
        assert!(
            out.contains(other.file_name().unwrap().to_string_lossy().as_ref()),
            "explicit workdir must win: {out}"
        );
        #[cfg(not(windows))]
        {
            let other_canon = other.canonicalize().unwrap();
            assert!(
                out.contains(&other_canon.display().to_string()),
                "explicit workdir must win: {out}"
            );
        }

        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&other).ok();
    }

    #[tokio::test]
    async fn bash_workdir_missing_dir_is_rejected() {
        let err = Bash::new()
            .execute(serde_json::json!({
                "command": "pwd",
                "workdir": "/nonexistent-dir-xyz-12345",
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("cannot be resolved"), "got: {err}");
    }

    #[tokio::test]
    async fn bash_workdir_file_path_is_rejected() {
        let f = std::env::temp_dir().join(format!("dtcloud-bash-wd-file-{}", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        let err = Bash::new()
            .execute(serde_json::json!({
                "command": "pwd",
                "workdir": f.to_string_lossy(),
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not a directory"), "got: {err}");
        std::fs::remove_file(&f).ok();
    }

    #[tokio::test]
    async fn bash_background_writes_log_file() {
        // Detached background spawn writes its stdout to a log file. The
        // detached child is never waited on, so under heavy parallel test load
        // (full `cargo test --workspace`) the kernel may schedule it late or
        // the FS flush can lag. To keep this test deterministic we retry the
        // spawn a few times, each time polling a short window for the marker.
        // 后台日志落在 `$HOME/.dtcloud-code/bg/`：换成临时 HOME，别写用户
        // 真实的目录（每次跑测试都会覆盖那里的 1.log）。
        let _home = crate::test_home::ScopedTempHome::acquire("bash-bg").await;
        let marker = "dtcloud-code-bg-marker-9f3a";
        let mut last_log_path = String::new();
        let mut seen = false;

        for _ in 0..5 {
            let out = Bash::new()
                .execute(serde_json::json!({
                    "command": format!("echo {}", marker),
                    "run_in_background": true,
                }))
                .await
                .unwrap();

            // Reply must advertise pid + log path.
            assert!(out.contains("pid:"), "reply missing pid: {out}");
            let log_line = out
                .lines()
                .find(|l| l.starts_with("log: "))
                .expect("reply missing log: line");
            last_log_path = log_line.trim_start_matches("log: ").trim().to_string();

            // Poll a short window for the marker to flush to the log file.
            for _ in 0..20 {
                if let Ok(contents) = std::fs::read_to_string(&last_log_path) {
                    if contents.contains(marker) {
                        seen = true;
                        break;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            if seen {
                break;
            }
        }
        assert!(seen, "marker not found in log file {last_log_path}");
    }

    /// C1 regression: when a remote `RemoteTarget` is attached, the SSH argv
    /// MUST be wrapped in single quotes with `'` escaped to `'\''`. Without
    /// that, OpenSSH treats the command as argv0 (not a shell string) and any
    /// metacharacter (`|`, `;`, `$`, backtick) fails. The test asserts the
    /// wire format — the escaping is the contract, the bytes are the truth.
    /// Skipped when the local `ssh` binary is missing so CI without it stays
    /// green.
    #[tokio::test]
    #[cfg_attr(
        windows,
        ignore = "fake ssh 依赖 POSIX shebang；Windows 的 Command::new 不解析 .cmd"
    )]
    async fn bash_remote_wraps_command_in_single_quotes() {
        use std::io::Write;
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;

        // Real ssh is required; skip otherwise.
        if std::process::Command::new("ssh")
            .arg("-V")
            .output()
            .is_err()
        {
            eprintln!("ssh not installed; skipping remote wire-format test");
            return;
        }

        // Make a remote target without pinging — `Remote::without_ping` skips
        // the connectivity probe so the test is hermetic. The host is bogus
        // on purpose: we only care about the argv shape, never the result.
        let Ok(remote) = dtcloud_code_core::remote::Remote::without_ping("ssh://test-host-alias")
        else {
            eprintln!("Remote::without_ping failed unexpectedly");
            return;
        };

        // Wire a fake `ssh` binary by prepending a temp dir to PATH. The fake
        // script writes each argv element on its own line so the test can
        // inspect what bash.rs actually passes.
        let tmp = tempfile::TempDir::new().unwrap();
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let dump_path = tmp.path().join("argv.txt");
        #[cfg(unix)]
        let (script, path_sep) = (bin_dir.join("ssh"), ':');
        #[cfg(windows)]
        let (script, path_sep) = (bin_dir.join("ssh.cmd"), ';');
        {
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&script)
                .unwrap();
            #[cfg(unix)]
            f.set_permissions(std::fs::Permissions::from_mode(0o755))
                .unwrap();
            writeln!(
                f,
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> {}\ndone\nexit 0\n",
                dump_path.display()
            )
            .unwrap();
        }

        let prev_path = std::env::var_os("PATH");
        let new_path = match &prev_path {
            Some(p) => format!("{}{}{}", bin_dir.display(), path_sep, p.to_string_lossy()),
            None => bin_dir.display().to_string(),
        };
        std::env::set_var("PATH", &new_path);

        // Build a Bash tool with the remote attached and a command with two
        // metacharacters that would explode if the shell got them unquoted.
        let cmd = "echo a | grep b ; echo done";
        let tool = Bash::new().with_remote(Arc::new((*remote.target()).clone()));
        let _ = tool
            .execute(serde_json::json!({
                "command": cmd,
                "timeout_seconds": 5,
            }))
            .await;

        // Restore PATH before any further assertion so a failure below does
        // not leak the fake binary to subsequent tests.
        match prev_path {
            Some(p) => std::env::set_var("PATH", p),
            None => std::env::remove_var("PATH"),
        }

        // Read what the fake ssh actually saw.
        let argv_dump = std::fs::read_to_string(&dump_path).expect("fake ssh must write argv");
        let lines: Vec<&str> = argv_dump.lines().collect();
        // The wrapping contract is: command wrapped in `'...'` with `'` escaped
        // to `'\''`. So for `echo a | grep b ; echo done` the last line must
        // be exactly the single-quoted form.
        let expected = format!("'{cmd}'");
        let saw_cmd = lines.contains(&expected.as_str());
        assert!(
            saw_cmd,
            "remote command must be single-quoted on the wire\n\
             expected literal line: {expected:?}\n\
             got lines: {lines:?}"
        );
        // It must also NOT appear raw — that would mean the escaping regressed
        // and the command was passed as argv0 (the original bug).
        let raw = lines.contains(&cmd);
        assert!(
            !raw,
            "raw command leaked through unquoted: lines = {lines:?}"
        );
    }

    /// 端到端验证 Bash 工具的凭据隔离：
    /// 设 sentinel var 模拟父进程持 API key（与 MCP 子进程验证同思路）。
    /// 默认 safe_env=true → 子进程看不到；显式 with_safe_env(false) → 能看到。
    const SENTINEL: &str = "DTCLOUD_BASH_SAFE_ENV_TEST_SENTINEL";
    // 用一个绝对不会触发 output_clean 密钥脱敏正则的值——避免我们想测的
    // 「子进程能否看到父 env」被输出清洗管线二次干扰。`fakesecret-...`
    // 不匹配 `sk-`/`Bearer `/`ghp_` 等任何 secret regex 模式。
    const FAKE_KEY: &str = "fakesecret-must-not-leak-9876543210";

    #[tokio::test]
    async fn bash_safe_env_blocks_parent_env() {
        std::env::set_var(SENTINEL, FAKE_KEY);

        // 默认（safe_env=true）：子进程应看不到 sentinel
        let out = Bash::new()
            .execute(serde_json::json!({
                "command": format!("printf '%s' \"${{{SENTINEL:-}}}\""),
                "timeout_seconds": 5,
            }))
            .await
            .expect("execute safe_env=true");
        assert!(
            out.trim().is_empty(),
            "safe_env=true 时子进程不应能看到父 env var {SENTINEL}，实际 stdout={out:?}"
        );

        // 显式 with_safe_env(false)：子进程能看到（逃生门）
        let out = Bash::new()
            .with_safe_env(false)
            .execute(serde_json::json!({
                "command": format!("printf '%s' \"${{{SENTINEL:-}}}\""),
                "timeout_seconds": 5,
            }))
            .await
            .expect("execute safe_env=false");
        assert_eq!(
            out.trim(),
            FAKE_KEY,
            "safe_env=false 时子进程必须能看到（逃生门），实际 stdout={out:?}"
        );

        std::env::remove_var(SENTINEL);
    }

    /// 正向对照：safe_env=true 不会破坏 HOME 等白名单内变量的透传
    /// （HOME 几乎所有系统都有）。
    #[tokio::test]
    async fn bash_safe_env_still_passes_safe_subset() {
        let out = Bash::new()
            .execute(serde_json::json!({
                "command": "printf '%s' \"${HOME:-}\"",
                "timeout_seconds": 5,
            }))
            .await
            .expect("execute");
        assert!(
            !out.trim().is_empty(),
            "HOME 应在白名单内能透传，实际 stdout={out:?}"
        );
    }

    // ── escape_win32_argv_token（MSVC CRT 引用规则）───────────────────
    // 该函数只在 Windows 生效（`windows_bash_command_line` 被 cfg(windows)）。
    // Linux 上没有 CRT 解析，无法做真实端到端；正确判据是用一个
    // `CommandLineToArgvW` 解析器模拟 CRT 行为，验证「转义 → 解析」逐字节
    // 还原原始 command。Windows 上真实路径由 CreateProcess + CRT 承担，
    // 语义与这里的解析器一致。

    /// 模拟 `CommandLineToArgvW`：把一条 Windows 命令行解析成 argv 数组。
    /// CRT 统一规则（引号内外一致）：
    /// - `2n` 个反斜杠 + `"` → 输出 `n` 个反斜杠，`"` 是开/闭引号；
    /// - `2n+1` 个反斜杠 + `"` → 首个是转义符，剩 `2n` 还原 `n` 个，引号
    ///   是字面量 → 输出 `n` 个反斜杠 + 字面 `"`；
    /// - 其余反斜杠串 → 原样字面输出；
    /// - 空格/Tab 分隔 token（引号内除外）。返回解析出的各段。
    ///
    /// 实现要点：反斜杠分支只消耗反斜杠本身，引号永远留给后续迭代处理——
    /// 否则奇数分支吞掉引号后 `in_quotes` 状态会错乱。
    #[cfg(not(windows))]
    fn parse_win32_command_line(cmd: &str) -> Vec<String> {
        let mut argv: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut in_quotes = false;
        let mut has_token = false; // 是否已开始一个 token（区分空串 token）
        let chars: Vec<char> = cmd.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '\\' {
                // 数连续反斜杠（只消耗反斜杠，不碰后面的引号）。
                let mut bs = 0;
                while i + bs < chars.len() && chars[i + bs] == '\\' {
                    bs += 1;
                }
                has_token = true;
                match chars.get(i + bs) {
                    Some('"') if bs % 2 == 0 => {
                        // 2n 个反斜杠 + 引号 → n 个反斜杠；引号留给后续迭代。
                        cur.extend(std::iter::repeat_n('\\', bs / 2));
                    }
                    Some('"') => {
                        // 2n+1 个反斜杠 + 引号 → n 个反斜杠 + 字面引号；
                        // 引号是字面量，直接消耗，不进 in_quotes。
                        cur.extend(std::iter::repeat_n('\\', bs / 2));
                        cur.push('"');
                        i += bs + 1;
                        continue;
                    }
                    // 反斜杠串后跟普通字符：全部字面保留。
                    Some(_) => {
                        cur.extend(std::iter::repeat_n('\\', bs));
                    }
                    // 反斜杠串到 token 结尾：无引号 token 末尾的 2n 个还原
                    // n 个（首个是转义符），2n+1 个原样保留。
                    None => {
                        let emit = if bs % 2 == 0 { bs / 2 } else { bs };
                        cur.extend(std::iter::repeat_n('\\', emit));
                    }
                }
                i += bs;
            } else if c == '"' {
                in_quotes = !in_quotes;
                has_token = true;
                i += 1;
            } else if (c == ' ' || c == '\t') && !in_quotes {
                if has_token {
                    argv.push(std::mem::take(&mut cur));
                    has_token = false;
                }
                i += 1;
            } else {
                cur.push(c);
                has_token = true;
                i += 1;
            }
        }
        if has_token || in_quotes {
            argv.push(cur);
        }
        argv
    }

    /// 转义 → CRT 解析往返：解析结果的第一个 token 必须逐字节还原 command。
    #[cfg(not(windows))]
    fn win32_token_roundtrip(command: &str) {
        let token = escape_win32_argv_token(command);
        // 解析 `bash -c <token>`：argv[0]=bash, argv[1]=-c, argv[2]=token。
        let argv = parse_win32_command_line(&format!("bash -c {token}"));
        assert_eq!(
            argv.get(2).map(String::as_str),
            Some(command),
            "roundtrip mismatch: command={command:?} token={token:?} argv={argv:?}"
        );
    }

    #[test]
    fn win32_token_plain_unchanged() {
        // 无空格/引号/反斜杠：原样，不加引号。
        assert_eq!(escape_win32_argv_token("ls"), "ls");
        // 含空格：必须引号包裹（否则 CRT 会按空格切分成多个 argv）。
        assert_eq!(
            escape_win32_argv_token("rm -rf /tmp/x"),
            "\"rm -rf /tmp/x\""
        );
    }

    #[test]
    fn win32_token_space_gets_quoted() {
        assert_eq!(escape_win32_argv_token("echo hi"), "\"echo hi\"");
    }

    /// 回归：Windows 侧同一类字节转字符问题——多字节 UTF-8 不得被拆成
    /// Latin-1 字符（带中文参数的命令行在 Windows 上同样会被毁）。
    #[test]
    fn win32_token_preserves_multibyte_characters() {
        assert_eq!(escape_win32_argv_token("买牛奶"), "买牛奶");
        // 含空格时加引号，但内容仍然保真。
        assert_eq!(escape_win32_argv_token("echo 买牛奶"), "\"echo 买牛奶\"");
        // CRT 引用规则往返：解析回来必须与原文逐字节一致。Windows 上真实路径
        // 由 CreateProcess + CRT 承担，模拟解析器只在其他平台可用。
        #[cfg(not(windows))]
        win32_token_roundtrip("python3 脚本.py 参数&其它");
    }

    #[test]
    fn win32_token_empty_gets_quoted() {
        assert_eq!(escape_win32_argv_token(""), "\"\"");
    }

    #[test]
    fn win32_token_embedded_quote_escaped() {
        // `echo "x"` → 引号包裹，内层 `"` 转义为 `\"`。
        assert_eq!(escape_win32_argv_token("echo \"x\""), "\"echo \\\"x\\\"\"");
    }

    #[test]
    fn win32_token_trailing_backslash_doubled_at_param_end() {
        // CRT 统一规则：反斜杠串紧邻 `"` 或参数结尾必须翻倍。`C:\path\`
        // 含反斜杠但无空格/引号 → 不包裹引号；尾部反斜杠紧邻参数结尾，
        // 翻倍为 `C:\path\\`，否则解析会把下一 token 首字符当转义吃掉。
        assert_eq!(escape_win32_argv_token("C:\\path\\"), "C:\\path\\\\");
    }

    #[test]
    fn win32_token_backslash_run_before_non_quote_not_doubled() {
        // 反斜杠后跟普通字符：不翻倍（只有贴 `"` 或结尾才翻倍）。
        // 输入 `a\b`（单个反斜杠夹 b）保持原样。
        assert_eq!(escape_win32_argv_token("a\\b"), "a\\b");
    }

    #[test]
    #[cfg(not(windows))]
    fn win32_token_roundtrip_preserves_command() {
        // 转义 → CRT 解析往返：各 token 必须逐字节还原。覆盖空格、引号、
        // 反斜杠、命令替换字符——这些正是此前保守拼接会错位边界的地方。
        for cmd in [
            "echo hi",
            "echo \"x\"",
            "echo 'single'",
            "echo a\\b",
            "echo \"quoted \\\"inner\\\"\"",
            "echo $(whoami)",
            "echo `date`",
            "C:\\path\\",
            "a\\b\\\"c",
            "",
        ] {
            win32_token_roundtrip(cmd);
        }
    }

    // ── Git Bash 路径解析（bash_program 的可测内核）──────────────────────

    /// 规范化：正/反斜杠统一、尾部分隔符与 `\\?\` 扩展前缀剥掉、ASCII 小写。
    #[test]
    fn normalize_path_for_compare_unifies_separators_case_and_prefix() {
        assert_eq!(
            normalize_path_for_compare("C:/Windows/System32/"),
            r"c:\windows\system32"
        );
        assert_eq!(
            normalize_path_for_compare(r"C:\WINDOWS\System32"),
            r"c:\windows\system32"
        );
        assert_eq!(
            normalize_path_for_compare(r"\\?\C:\Windows\"),
            r"c:\windows"
        );
        // 盘符根不能被剥成 `C:`（前缀比较会失效）。
        assert_eq!(normalize_path_for_compare(r"C:\"), r"c:\");
        assert_eq!(normalize_path_for_compare(""), "");
    }

    /// 系统目录判定：正斜杠 / 大小写 / 尾斜杠 / `\\?\` 变体都算系统目录内；
    /// 前缀相同但不是子目录（`WindowsOld`）必须判 false。
    #[test]
    fn path_is_within_matches_system_root_variants() {
        for dir in [
            r"C:\Windows",
            r"C:\WINDOWS",
            r"C:\Windows\",
            "C:/Windows/System32",
            r"C:\Windows\System32",
            r"C:\Windows\System32\",
            r"\\?\C:\Windows\System32",
            r"c:\windows\system32",
        ] {
            assert!(path_is_within(dir, r"C:\Windows"), "{dir} 应判为系统目录内");
        }
        for dir in [
            r"C:\WindowsOld",
            r"C:\Windows2\System32",
            r"D:\Windows\System32",
            r"C:\Program Files\Git\bin",
        ] {
            assert!(
                !path_is_within(dir, r"C:\Windows"),
                "{dir} 不应判为系统目录内"
            );
        }
        assert!(!path_is_within(r"C:\Windows", ""), "root 为空时恒 false");
        assert!(path_is_within(r"C:\Windows\System32", r"C:\"));
    }

    /// 默认安装的 `Program Files\Git\bin\bash.exe`（即 `C:\Program Files\Git`）
    /// 必须能命中；同一 base 下 `bin` 优先于 `usr\bin`。
    #[test]
    fn find_git_bash_locates_program_files_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let program_files = tmp.path().join("Program Files");
        let bin = program_files.join("Git").join("bin");
        let usr_bin = program_files.join("Git").join("usr").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&usr_bin).unwrap();
        std::fs::write(bin.join("bash.exe"), b"stub").unwrap();
        std::fs::write(usr_bin.join("bash.exe"), b"stub").unwrap();

        let found = find_git_bash(&[program_files]).expect("应命中 Git\\bin\\bash.exe");
        assert_eq!(found, bin.join("bash.exe"), "bin 布局优先于 usr\\bin");
    }

    /// 其余布局：`Git\usr\bin` 与 per-user 的 `Programs\Git\bin` 也要能命中。
    #[test]
    fn find_git_bash_covers_usr_bin_and_programs_layouts() {
        let tmp = tempfile::tempdir().unwrap();

        let base_usr = tmp.path().join("usr-only");
        let usr_bin = base_usr.join("Git").join("usr").join("bin");
        std::fs::create_dir_all(&usr_bin).unwrap();
        std::fs::write(usr_bin.join("bash.exe"), b"stub").unwrap();
        assert_eq!(
            find_git_bash(&[base_usr]).expect("Git\\usr\\bin 布局"),
            usr_bin.join("bash.exe")
        );

        let local = tmp.path().join("Local");
        let programs_bin = local.join("Programs").join("Git").join("bin");
        std::fs::create_dir_all(&programs_bin).unwrap();
        std::fs::write(programs_bin.join("bash.exe"), b"stub").unwrap();
        assert_eq!(
            find_git_bash(&[local]).expect("Programs\\Git\\bin 布局"),
            programs_bin.join("bash.exe")
        );
    }

    /// base 目录里没有 Git Bash（含目录根本不存在）时返回 None，交给 PATH 兜底。
    #[test]
    fn find_git_bash_returns_none_when_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(find_git_bash(&[empty, tmp.path().join("missing")]), None);
    }

    /// PATH 扫描：系统目录（`System32`）里的 `bash.exe` 是 WSL 启动器，必须跳过，
    /// 命中后面的 Git Bash。
    #[test]
    fn find_bash_in_path_skips_system_dir_bash() {
        let tmp = tempfile::tempdir().unwrap();
        let sys_root = tmp.path().join("Windows");
        let system32 = sys_root.join("System32");
        let git_bin = tmp.path().join("Git").join("bin");
        for dir in [&system32, &git_bin] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("bash.exe"), b"stub").unwrap();
        }
        let root = sys_root.to_string_lossy().into_owned();

        let path = std::env::join_paths([&system32, &git_bin]).unwrap();
        assert_eq!(
            find_bash_in_path(&path, Some(&root)).expect("应跳过 System32 命中 Git Bash"),
            git_bin.join("bash.exe")
        );
    }

    /// Windows 专项：PATH 条目写成正斜杠 / 大写 / 尾斜杠时仍要跳过系统目录。
    /// Git Bash / MSYS 写入的 PATH 多为正斜杠，旧实现的
    /// `starts_with("{root}\\")` 只认反斜杠，会漏判并选中 WSL 启动器。
    #[test]
    #[cfg(windows)]
    fn find_bash_in_path_skips_forward_slash_uppercase_system_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let sys_root = tmp.path().join("Windows");
        let system32 = sys_root.join("System32");
        let git_bin = tmp.path().join("Git").join("bin");
        for dir in [&system32, &git_bin] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("bash.exe"), b"stub").unwrap();
        }
        let root = sys_root.to_string_lossy().replace('\\', "/");
        let sys_entry = system32.to_string_lossy().replace('\\', "/").to_uppercase() + "/";
        let git_entry = git_bin.to_string_lossy().replace('\\', "/");
        let path = format!("{sys_entry};{git_entry}");

        assert_eq!(
            find_bash_in_path(std::ffi::OsStr::new(&path), Some(&root))
                .expect("正斜杠/大写/尾斜杠的系统目录也必须跳过"),
            git_bin.join("bash.exe")
        );
    }

    /// 只有系统目录里有 `bash.exe` 时返回 None——调用方退回裸名 `bash`（WSL
    /// 兜底），而不是选中 `System32\bash.exe` 的绝对路径。
    #[test]
    fn find_bash_in_path_returns_none_when_only_system_dir_has_bash() {
        let tmp = tempfile::tempdir().unwrap();
        let sys_root = tmp.path().join("Windows");
        let system32 = sys_root.join("System32");
        std::fs::create_dir_all(&system32).unwrap();
        std::fs::write(system32.join("bash.exe"), b"stub").unwrap();
        let root = sys_root.to_string_lossy().into_owned();

        let path = std::env::join_paths([&system32]).unwrap();
        assert_eq!(find_bash_in_path(&path, Some(&root)), None);
        // 没有 SystemRoot 时不跳过任何目录（保持旧行为：按 PATH 顺序取第一个）。
        assert_eq!(
            find_bash_in_path(&path, None),
            Some(system32.join("bash.exe"))
        );
    }
}

// ───────────────────── rm→trash 改写测试 ─────────────────────

#[cfg(test)]
mod trash_rewrite_tests {
    use super::*;

    /// 命令里的路径统一正斜杠：真实 bash 分支（未接管的复合命令）会把
    /// 未加引号的反斜杠当转义吃掉，Windows 路径必须转写。
    fn posix(path: &std::path::Path) -> String {
        path.display().to_string().replace('\\', "/")
    }

    async fn run_trash_bash(command: &str) -> String {
        let bash = Bash::new().with_trash_rm(true);
        bash.execute(serde_json::json!({ "command": command }))
            .await
            .expect("execute ok")
    }

    #[test]
    fn tokenize_simple_handles_quotes_and_bails_on_unbalanced() {
        assert_eq!(
            tokenize_simple(r#"rm "a b.txt" 'c d'"#).unwrap(),
            vec!["rm".to_string(), "a b.txt".to_string(), "c d".to_string()]
        );
        assert_eq!(
            tokenize_simple("rm plain.txt").unwrap(),
            vec!["rm".to_string(), "plain.txt".to_string()]
        );
        assert!(tokenize_simple("rm 'unclosed").is_none());
    }

    #[test]
    fn parse_plain_rm_accepts_supported_flags_only() {
        let (paths, recursive, force) = parse_plain_rm("rm -rf a b").unwrap();
        assert_eq!(paths, vec!["a".to_string(), "b".to_string()]);
        assert!(recursive && force);

        let (_, recursive, force) = parse_plain_rm("rm -R x").unwrap();
        assert!(recursive && !force);

        // 不接管：复合命令 / 重定向 / 变量 / 其他 flag / 非 rm / 无操作数
        assert!(parse_plain_rm("rm a && rm b").is_none());
        assert!(parse_plain_rm("rm a > log").is_none());
        assert!(parse_plain_rm("rm $FILE").is_none());
        assert!(parse_plain_rm("rm -i a").is_none());
        assert!(parse_plain_rm("rm --interactive a").is_none());
        assert!(parse_plain_rm("ls a").is_none());
        assert!(parse_plain_rm("rm").is_none());
    }

    #[tokio::test]
    async fn plain_rm_moves_file_to_trash_and_reports() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("victim.txt");
        std::fs::write(&file, "data").unwrap();

        let out = run_trash_bash(&format!("rm {}", posix(&file))).await;

        assert!(
            !file.exists(),
            "file must be gone from its original location"
        );
        assert!(out.contains("[trash] moved to recycle bin"), "out: {out}");
        assert!(out.contains("recoverable"), "out: {out}");
    }

    #[tokio::test]
    async fn rm_force_swallows_missing_and_plain_rm_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.txt");

        let out = run_trash_bash(&format!("rm -f {}", posix(&missing))).await;
        assert!(!out.contains("cannot remove"), "-f must stay silent: {out}");

        let out = run_trash_bash(&format!("rm {}", posix(&missing))).await;
        assert!(out.contains("cannot remove"), "out: {out}");
        assert!(out.contains("[exit code: 1]"), "out: {out}");
    }

    #[tokio::test]
    async fn rm_directory_without_r_mimics_rm_error() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("sub");
        std::fs::create_dir(&target).unwrap();

        let out = run_trash_bash(&format!("rm {}", posix(&target))).await;
        assert!(out.contains("is a directory"), "out: {out}");
        assert!(out.contains("[exit code: 1]"), "out: {out}");
        assert!(target.exists(), "directory must not be trashed without -r");
    }

    #[tokio::test]
    async fn rm_recursive_trashes_directory() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("tree");
        std::fs::create_dir_all(target.join("nested")).unwrap();
        std::fs::write(target.join("nested/f.txt"), "x").unwrap();

        let out = run_trash_bash(&format!("rm -r {}", posix(&target))).await;

        assert!(!target.exists(), "directory must be trashed");
        assert!(out.contains("[trash]"), "out: {out}");
    }

    #[tokio::test]
    async fn compound_rm_falls_back_to_real_bash() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("c.txt");
        std::fs::write(&file, "x").unwrap();

        let out = run_trash_bash(&format!("echo marker && rm {}", posix(&file))).await;

        // 未接管：真实 bash 执行（有 stdout marker、无 trash 注记），文件被真实 rm 删除
        assert!(out.contains("marker"), "out: {out}");
        assert!(
            !out.contains("[trash]"),
            "compound must not be rewritten: {out}"
        );
        assert!(!file.exists(), "real rm must have removed the file");
    }

    #[tokio::test]
    async fn quoted_paths_are_trashed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("with space.txt");
        std::fs::write(&file, "x").unwrap();

        let out = run_trash_bash(&format!("rm \"{}\"", posix(&file))).await;

        assert!(!file.exists(), "quoted path must be trashed");
        assert!(out.contains("[trash]"), "out: {out}");
    }
}
