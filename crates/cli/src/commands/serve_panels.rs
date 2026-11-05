//! WebUI 面板区 HTTP 端点：行级内容搜索、Git 读写、AI 代码审查（SSE）。
//!
//! Git 逻辑从 desktop `src-tauri/src/commands/git.rs` 移植（porcelain 解析、
//! 仓库根解析、staged/unstaged 合并 diff、discard 语义保持一致）；
//! 审查提示词与流程从 `code_review.rs` 移植，Tauri 事件流改为 SSE。
//!
//! 所有 git 子进程以 `root` 为 cwd（默认进程 cwd）；`root` 参数沿用
//! files_handler 的安全策略：canonicalize 后必须仍在进程 cwd 子树内。

use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::commands::serve::{internal_api_error, ApiError, AppState};

// ────────────────────────────── 工作区根解析 ──────────────────────────────

/// 可选 `path`/`root` 参数限定工作区子目录（与 files_handler 同一安全策略：
/// canonicalize 后必须仍在进程 cwd 内，否则回落到 cwd）。
/// 注意 Windows 下 canonicalize 返回 `\\?\` 前缀路径，与 current_dir() 的
/// 普通路径前缀比较恒为 false——两侧都必须规范化后再比较。
fn resolve_workspace_root(path_param: Option<&str>) -> Result<PathBuf, ApiError> {
    let cwd = std::env::current_dir()
        .map_err(|error| internal_api_error("无法读取当前工作目录", error))?;
    let cwd_canonical = cwd.canonicalize().unwrap_or_else(|_| cwd.clone());
    let root = match path_param {
        Some(p) if !p.trim().is_empty() => PathBuf::from(p)
            .canonicalize()
            .ok()
            .filter(|path| path.starts_with(&cwd_canonical))
            .unwrap_or(cwd.clone()),
        _ => cwd,
    };
    Ok(root)
}

/// 解析 bool 查询参数：`1`/`true`/`yes`/`on` 视为开，其余为关。
fn flag_param(query: &std::collections::HashMap<String, String>, name: &str) -> bool {
    matches!(
        query.get(name).map(String::as_str),
        Some("1" | "true" | "yes" | "on")
    )
}

/// status 面板轮询携带的全量 diff 上限。
const MAX_STATUS_DIFF_BYTES: usize = 256 * 1024;
/// 审查 prompt 携带的 diff 总上限，防止超大变更撑爆模型上下文。
const MAX_REVIEW_DIFF_BYTES: usize = 96 * 1024;

/// 按 UTF-8 字符边界截断字符串；发生截断时在末尾追加 note。
fn truncate_with_note(text: &str, max_bytes: usize, note: &str) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n{}", &text[..end], note)
}

// ────────────────────────────── 行级内容搜索 ──────────────────────────────

/// GET /api/search?q=...&case=1&regex=1[&path=...] —— 行级内容搜索，
/// 响应 shape 与前端共享类型 SearchResult 对齐（desktop global_search 同语义）。
pub async fn search_line_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let needle = query
        .get("q")
        .map(String::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if needle.is_empty() {
        return Ok(axum::Json(serde_json::json!({ "results": [] })));
    }
    let case_sensitive = flag_param(&query, "case");
    let regex_mode = flag_param(&query, "regex");
    let root = resolve_workspace_root(query.get("path").map(String::as_str))?;
    let results = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::text_search::search_text(&root, &needle, case_sensitive, regex_mode)
    })
    .await
    .map_err(|error| internal_api_error("项目内容搜索任务异常", error))?
    .map_err(|error| {
        (
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": error })),
        )
    })?;
    Ok(axum::Json(serde_json::json!({ "results": results })))
}

/// POST body 的 root 优先，其次 ?root= 查询参数。
fn root_of<'a>(
    body_root: &'a Option<String>,
    query: &'a std::collections::HashMap<String, String>,
) -> Option<&'a str> {
    body_root
        .as_deref()
        .or_else(|| query.get("root").map(String::as_str))
}

// ────────────────────────────── Git 数据与操作 ──────────────────────────────

#[derive(Serialize, Clone)]
pub struct GitCommitInfo {
    pub hash: String,
    pub message: String,
    pub author: String,
    pub date: String,
}

#[derive(Serialize, Clone)]
pub struct GitFile {
    pub path: String,
    pub status: String,
    pub additions: usize,
    pub deletions: usize,
    pub staged: bool,
    pub has_unstaged: bool,
    pub untracked: bool,
}

#[derive(Serialize, Clone)]
pub struct GitStatus {
    pub files: Vec<GitFile>,
    pub current_diff: String,
    /// B12：git 失败原因（"不在 git 仓库"/权限等）——此前静默空态，
    /// 前端无法区分"干净"与"坏了"。空串 = 正常。
    #[serde(default)]
    pub warning: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct GitDiscardResult {
    pub restored: Vec<String>,
    pub deleted_untracked: Vec<String>,
    /// B10：逐文件失败清单（路径+原因）；部分成功不再被整单错误吞掉。
    #[serde(default)]
    pub failed: Vec<(String, String)>,
}

#[derive(Debug)]
struct RepoPath {
    /// 相对仓库根的 pathspec（git 命令必须以仓库根为 cwd，B9）。
    relative: String,
    absolute: PathBuf,
    /// 仓库根——B9：此前 git 子进程以 workspace root 为 cwd，而 relative
    /// 按仓库根计算；root 是仓库子目录时 pathspec 全部错位。
    repo_root: PathBuf,
}

/// 构造以 `root` 为 cwd 的只读 git 命令：设 GIT_OPTIONAL_LOCKS=0，让
/// status/diff 等只读操作不抢 index.lock（git 2.15+），避免轮询与
/// 交互式 add/commit 撞锁。
fn git_readonly_at(root: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("git");
    cmd.env("GIT_OPTIONAL_LOCKS", "0").current_dir(root);
    // 关闭 quotepath：中文等非 ASCII 路径原样输出，porcelain/diff 不再出现八进制转义。
    cmd.args(["-c", "core.quotepath=false"]);
    cmd
}

/// 跑 git 子进程并返回 stdout（失败/非零退出返回 None）。
async fn git_output(root: &Path, args: &[&str]) -> Option<String> {
    let o = git_readonly_at(root).args(args).output().await.ok()?;
    if o.status.success() {
        Some(String::from_utf8_lossy(&o.stdout).to_string())
    } else {
        None
    }
}

fn git_error(context: &str, error: impl std::fmt::Display) -> ApiError {
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        axum::Json(serde_json::json!({ "error": format!("{context}: {error}") })),
    )
}

fn git_failure(stderr: &[u8]) -> ApiError {
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        axum::Json(serde_json::json!({
            "error": String::from_utf8_lossy(stderr).to_string(),
        })),
    )
}

fn parse_porcelain_line(line: &str) -> Option<GitFile> {
    if line.len() < 3 {
        return None;
    }
    let bytes = line.as_bytes();
    let index_status = bytes[0] as char;
    let worktree_status = bytes[1] as char;
    let untracked = index_status == '?' && worktree_status == '?';
    let staged = !matches!(index_status, ' ' | '?');
    let has_unstaged = !matches!(worktree_status, ' ' | '?');
    let status = if untracked {
        '?'
    } else if has_unstaged {
        worktree_status
    } else {
        index_status
    };
    // porcelain v1（非 -z）对 rename/copy 条目输出 "XY orig -> dest"：
    // 取箭头右侧的当前路径；路径自身含 " -> " 时无法消歧，是该格式的已知限制。
    let raw_path = line[3..].trim();
    let path = match raw_path.rsplit_once(" -> ") {
        Some((_, dest)) => dest.trim(),
        None => raw_path,
    };
    Some(GitFile {
        path: path.to_string(),
        status: status.to_string(),
        additions: 0,
        deletions: 0,
        staged,
        has_unstaged,
        untracked,
    })
}

/// GET /api/git/info[?root=...] —— 当前分支 + 最近提交。
pub async fn git_info_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let root = resolve_workspace_root(query.get("root").map(String::as_str))?;
    // B12：branch 拉不到 = 不在 git 仓库 / git 坏了——给前端可见原因而非空态。
    let branch_output = git_output(&root, &["rev-parse", "--abbrev-ref", "HEAD"]).await;
    let warning = branch_output
        .is_none()
        .then(|| "not a git repository".to_string());
    let branch = branch_output
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let log = git_output(
        &root,
        &["log", "--oneline", "--format=%H|%s|%an|%cr", "-20"],
    )
    .await
    .unwrap_or_default();
    let commits: Vec<GitCommitInfo> = log
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(4, '|').collect();
            if parts.len() == 4 {
                Some(GitCommitInfo {
                    hash: parts[0].to_string(),
                    message: parts[1].to_string(),
                    author: parts[2].to_string(),
                    date: parts[3].to_string(),
                })
            } else {
                None
            }
        })
        .collect();
    Ok(axum::Json(serde_json::json!({
        "branch": branch,
        "commits": commits,
        "warning": warning.unwrap_or_default(),
    })))
}

/// GET /api/git/status[?root=...]
pub async fn git_status_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Result<axum::Json<GitStatus>, ApiError> {
    let root = resolve_workspace_root(query.get("root").map(String::as_str))?;
    let output = git_readonly_at(&root)
        .args(["status", "--porcelain"])
        .output()
        .await
        .map_err(|e| git_error("git status 失败", e))?;
    if !output.status.success() {
        return Ok(axum::Json(GitStatus {
            files: Vec::new(),
            current_diff: String::new(),
            warning: git_failure(&output.stderr).1.to_string(),
        }));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let files: Vec<GitFile> = stdout.lines().filter_map(parse_porcelain_line).collect();
    let diff = git_output(&root, &["diff"]).await.unwrap_or_default();
    // status 面板高频轮询：diff 载荷设上限，避免大工作区每次轮询传 MB 级文本。
    let diff = truncate_with_note(
        &diff,
        MAX_STATUS_DIFF_BYTES,
        "…（diff 超过 256 KB，已截断；完整差异可按文件查看）",
    );
    Ok(axum::Json(GitStatus {
        files,
        current_diff: diff,
        warning: String::new(),
    }))
}

/// repo root 缓存（B2）：`rev-parse --show-toplevel` 是子进程调用，批量操作
/// （stage/unstage/discard ×N 文件）经 resolve_repo_path 每文件重复跑一次。
/// serve 生命周期内仓库根不变，进程内缓存；仓库移动属极端场景（重启恢复）。
async fn cached_repo_root(root: &Path) -> Option<std::path::PathBuf> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<PathBuf, PathBuf>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = guard.get(root) {
            return Some(hit.clone());
        }
    }
    let out = git_output(root, &["rev-parse", "--show-toplevel"]).await?;
    let canonical = std::fs::canonicalize(out.trim()).ok()?;
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(root.to_path_buf(), canonical.clone());
    Some(canonical)
}

/// 解析请求中的仓库相对/绝对路径为（仓库内相对路径, 绝对路径），
/// 拒绝仓库外路径。与 desktop 版语义一致。
async fn resolve_repo_path(root: &Path, path: &str) -> Result<RepoPath, ApiError> {
    if path.trim().is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "Git 路径不能为空" })),
        ));
    }
    let repo_root = cached_repo_root(root).await.ok_or_else(|| {
        (
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "当前目录不在 Git 仓库中" })),
        )
    })?;
    let requested = std::path::Path::new(path);
    let candidate = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        root.join(requested)
    };
    // canonicalize 在同步 FS 上执行，包进 spawn_blocking（与 files_handler 同模式）。
    let resolved = tokio::task::spawn_blocking(move || {
        if candidate.exists() {
            std::fs::canonicalize(&candidate).map_err(|e| e.to_string())
        } else {
            let parent = candidate
                .parent()
                .ok_or_else(|| "文件路径没有父目录".to_string())?;
            let parent = std::fs::canonicalize(parent).map_err(|e| e.to_string())?;
            candidate
                .file_name()
                .map(|name| parent.join(name))
                .ok_or_else(|| "文件路径无效".to_string())
        }
    })
    .await
    .map_err(|e| internal_api_error("Git 路径解析任务异常", e))?
    .map_err(|e| git_error("解析文件路径失败", e))?;
    let relative = resolved
        .strip_prefix(&repo_root)
        .map_err(|_| {
            (
                axum::http::StatusCode::FORBIDDEN,
                axum::Json(serde_json::json!({ "error": "拒绝读取 Git 仓库外的文件" })),
            )
        })?
        .to_str()
        .ok_or_else(|| internal_api_error("Git 路径无效", "路径不是有效的 UTF-8"))?
        .replace('\\', "/");
    if relative.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "Git 路径不能指向仓库根目录" })),
        ));
    }
    Ok(RepoPath {
        relative,
        absolute: resolved,
        repo_root,
    })
}

fn join_file_diffs(unstaged: &str, staged: &str) -> String {
    match (unstaged.is_empty(), staged.is_empty()) {
        (false, false) => format!("## 未暂存变更\n{unstaged}\n## 已暂存变更\n{staged}"),
        (false, true) => unstaged.to_string(),
        (true, false) => staged.to_string(),
        (true, true) => String::new(),
    }
}

/// 单文件 diff：unstaged + staged 合并；未跟踪文件用 no-index 生成新增差异。
/// 审查端点复用。
async fn git_diff_data(root: &Path, path: &str) -> Result<String, ApiError> {
    let repo_path = resolve_repo_path(root, path).await?;
    let relative = repo_path.relative.clone();
    // B9：pathspec 相对仓库根，git 子进程必须 cd 到仓库根。
    let git_cwd = std::sync::Arc::new(repo_path.repo_root.clone());

    let unstaged = git_readonly_at(&git_cwd)
        .args(["diff", "--", &relative])
        .output()
        .await
        .map_err(|e| git_error("git diff 失败", e))?;
    if !unstaged.status.success() {
        return Err(git_failure(&unstaged.stderr));
    }
    let staged = git_readonly_at(&git_cwd)
        .args(["diff", "--cached", "--", &relative])
        .output()
        .await
        .map_err(|e| git_error("git staged diff 失败", e))?;
    if !staged.status.success() {
        return Err(git_failure(&staged.stderr));
    }

    let unstaged_text = String::from_utf8_lossy(&unstaged.stdout);
    let staged_text = String::from_utf8_lossy(&staged.stdout);
    if !unstaged_text.is_empty() || !staged_text.is_empty() {
        return Ok(join_file_diffs(&unstaged_text, &staged_text));
    }

    // `git diff` 不展示未跟踪文件；用 no-index 生成与 /dev/null 的新增差异。
    // no-index 在“存在差异”时退出码为 1，这是成功结果而不是错误。
    let tracked = git_readonly_at(&git_cwd)
        .args(["ls-files", "--error-unmatch", "--", &relative])
        .output()
        .await
        .map_err(|e| git_error("git ls-files 失败", e))?;
    if !tracked.status.success() && repo_path.absolute.is_file() {
        let untracked = git_readonly_at(&git_cwd)
            .args(["diff", "--no-index", "--", "/dev/null"])
            .arg(&repo_path.absolute)
            .output()
            .await
            .map_err(|e| git_error("git untracked diff 失败", e))?;
        if matches!(untracked.status.code(), Some(0 | 1)) {
            return Ok(String::from_utf8_lossy(&untracked.stdout).to_string());
        }
        return Err(git_failure(&untracked.stderr));
    }

    Ok(String::new())
}

/// GET /api/git/diff?path=...[&root=...]
pub async fn git_diff_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let path = query.get("path").map(String::as_str).unwrap_or("");
    if path.trim().is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "缺少 path 参数" })),
        ));
    }
    let root = resolve_workspace_root(query.get("root").map(String::as_str))?;
    let diff = git_diff_data(&root, path).await?;
    Ok(axum::Json(serde_json::json!({ "diff": diff })))
}

#[derive(Deserialize)]
pub struct GitPathsBody {
    pub paths: Vec<String>,
    #[serde(default)]
    pub root: Option<String>,
}

async fn resolve_git_paths(root: &Path, paths: &[String]) -> Result<Vec<RepoPath>, ApiError> {
    if paths.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "至少选择一个文件" })),
        ));
    }
    let mut resolved = Vec::with_capacity(paths.len());
    let mut seen = std::collections::HashSet::with_capacity(paths.len());
    for path in paths {
        let repo_path = resolve_repo_path(root, path).await?;
        if !seen.insert(repo_path.relative.clone()) {
            return Err((
                axum::http::StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({
                    "error": format!("重复的 Git 文件路径: {}", repo_path.relative),
                })),
            ));
        }
        resolved.push(repo_path);
    }
    Ok(resolved)
}

/// POST /api/git/stage {paths, root?}（root 亦可用 ?root= 查询参数传入）
pub async fn git_stage_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    axum::Json(body): axum::Json<GitPathsBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let root = resolve_workspace_root(root_of(&body.root, &query))?;
    let paths = resolve_git_paths(&root, &body.paths).await?;
    let mut command = tokio::process::Command::new("git");
    // B9：pathspec 相对仓库根；root 可能是仓库子目录，必须 cd 仓库根。
    command
        .current_dir(&paths[0].repo_root)
        .args(["add", "-A", "--"]);
    command.args(paths.iter().map(|p| &p.relative));
    let output = command
        .output()
        .await
        .map_err(|e| git_error("git add 失败", e))?;
    if !output.status.success() {
        return Err(git_failure(&output.stderr));
    }
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

/// POST /api/git/unstage {paths, root?}（root 亦可用 ?root= 查询参数传入）
pub async fn git_unstage_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    axum::Json(body): axum::Json<GitPathsBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let root = resolve_workspace_root(root_of(&body.root, &query))?;
    let paths = resolve_git_paths(&root, &body.paths).await?;
    let mut command = tokio::process::Command::new("git");
    command
        .current_dir(&paths[0].repo_root)
        .args(["restore", "--staged", "--"]);
    command.args(paths.iter().map(|p| &p.relative));
    let output = command
        .output()
        .await
        .map_err(|e| git_error("git restore --staged 失败", e))?;
    if !output.status.success() {
        return Err(git_failure(&output.stderr));
    }
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

async fn file_porcelain_status(root: &Path, path: &str) -> Result<String, ApiError> {
    let output = git_readonly_at(root)
        .args([
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--",
            path,
        ])
        .output()
        .await
        .map_err(|e| git_error("git status 失败", e))?;
    if !output.status.success() {
        return Err(git_failure(&output.stderr));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// POST /api/git/discard {paths, root?}（root 亦可用 ?root= 查询参数传入）——
/// 丢弃未提交改动；未跟踪/新暂存文件删除。
pub async fn git_discard_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    axum::Json(body): axum::Json<GitPathsBody>,
) -> Result<axum::Json<GitDiscardResult>, ApiError> {
    let root = resolve_workspace_root(root_of(&body.root, &query))?;
    let paths = resolve_git_paths(&root, &body.paths).await?;
    let mut states = Vec::with_capacity(paths.len());
    for path in paths {
        let status = file_porcelain_status(&root, &path.relative).await?;
        states.push((path, status));
    }

    let mut result = GitDiscardResult {
        restored: Vec::new(),
        deleted_untracked: Vec::new(),
        // B10：逐文件 continue-on-error——中途失败不再整单报错丢失已生效部分。
        failed: Vec::new(),
    };
    // B9：discard 的 git 子进程同 stage/unstage——cd 仓库根。
    // （states 由 resolve_git_paths 的产物派生，仓库根一致，取首条。）
    let repo_root = states
        .first()
        .map(|(p, _)| p.repo_root.clone())
        .unwrap_or_else(|| root.to_path_buf());
    for (path, status) in states {
        let relative = path.relative.clone();
        if status.starts_with("??") || status.starts_with('A') {
            if path.absolute.is_dir() {
                return Err((
                    axum::http::StatusCode::BAD_REQUEST,
                    axum::Json(serde_json::json!({
                        "error": format!("不支持递归丢弃目录: {relative}"),
                    })),
                ));
            }
            if status.starts_with('A') {
                let output = tokio::process::Command::new("git")
                    .current_dir(&repo_root)
                    .args(["rm", "--cached", "-f", "--", &relative])
                    .output()
                    .await;
                match output {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => {
                        // B10：记录失败继续下一个，不整单报错。
                        result
                            .failed
                            .push((relative.clone(), git_failure(&o.stderr).1.to_string()));
                        continue;
                    }
                    Err(e) => {
                        result
                            .failed
                            .push((relative.clone(), format!("git rm --cached: {e}")));
                        continue;
                    }
                }
            }
            if path.absolute.is_file() {
                // 文件删除走 spawn_blocking，避免阻塞 async worker。
                let abs = path.absolute.clone();
                tokio::task::spawn_blocking(move || std::fs::remove_file(&abs))
                    .await
                    .map_err(|e| internal_api_error("删除未跟踪文件任务异常", e))?
                    .map_err(|e| git_error("删除未跟踪文件失败", format!("{relative}: {e}")))?;
            }
            result.deleted_untracked.push(relative);
            continue;
        }
        if status.trim().is_empty() {
            continue;
        }
        let output = tokio::process::Command::new("git")
            .current_dir(&repo_root)
            .args([
                "restore",
                "--source=HEAD",
                "--staged",
                "--worktree",
                "--",
                &relative,
            ])
            .output()
            .await;
        match output {
            Ok(o) if o.status.success() => result.restored.push(relative),
            Ok(o) => result
                .failed
                .push((relative, git_failure(&o.stderr).1.to_string())),
            Err(e) => result.failed.push((relative, format!("git restore: {e}"))),
        }
    }
    Ok(axum::Json(result))
}

#[derive(Deserialize)]
pub struct GitCommitBody {
    pub message: String,
    #[serde(default)]
    pub root: Option<String>,
}

/// POST /api/git/commit {message, root?}（root 亦可用 ?root= 查询参数传入）——
/// 只提交已暂存内容，不替用户 git add。
pub async fn git_commit_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    axum::Json(body): axum::Json<GitCommitBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let message = body.message.trim();
    if message.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "提交信息不能为空" })),
        ));
    }
    let root = resolve_workspace_root(root_of(&body.root, &query))?;
    // `git diff --cached --quiet` 无 staged 改动时退出码为 0。
    let staged = tokio::process::Command::new("git")
        .current_dir(&root)
        .args(["diff", "--cached", "--quiet"])
        .status()
        .await
        .map_err(|e| git_error("git 检查暂存区失败", e))?;
    if staged.success() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({
                "error": "没有已暂存的改动，请先暂存要提交的文件",
            })),
        ));
    }
    let commit = tokio::process::Command::new("git")
        .current_dir(&root)
        .args(["commit", "-m", message])
        .output()
        .await
        .map_err(|e| git_error("git commit 失败", e))?;
    if !commit.status.success() {
        return Err(git_failure(&commit.stderr));
    }
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

// ────────────────────────────── AI 代码审查（SSE） ──────────────────────────────

#[derive(Deserialize, Default)]
pub struct ReviewQuery {
    #[serde(default)]
    pub root: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct ReviewBody {
    #[serde(default)]
    pub paths: Vec<String>,
}

/// SSE 事件：与 desktop 的 review-event 契约一致（PanelStreamEvent 的
/// event_type/data），事件名为 status/chunk/done/error，data 为文本。
fn review_event(event_type: &str, data: &str) -> axum::response::sse::Event {
    axum::response::sse::Event::default()
        .event(event_type)
        .data(data)
}

/// POST /api/review {paths}[?root=...] —— AI 审查当前变更，SSE 返回
/// `status` / `chunk`（正文增量）/ `done` / `error` 事件。
///
/// 客户端断开（SSE body 被 drop）时经 CancellationToken 取消在途
/// LLM 请求；provider 侧所有等待点都应响应该 token。
pub async fn review_handler(
    state: State<AppState>,
    Query(query): Query<ReviewQuery>,
    axum::Json(body): axum::Json<ReviewBody>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;

    let root = resolve_workspace_root(query.root.as_deref())?;
    let paths = body.paths;
    // 共享 cell 读取（switch 热切换后审查面板随新 provider 走）。短临界区。
    let provider = state
        .provider
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();

    let (tx, rx) = tokio::sync::mpsc::channel::<
        Result<axum::response::sse::Event, std::convert::Infallible>,
    >(64);
    let cancel = tokio_util::sync::CancellationToken::new();
    let task_cancel = cancel.clone();

    tokio::spawn(async move {
        if let Err(e) = run_review(&provider, &root, &paths, &tx, &task_cancel).await {
            let _ = tx.send(Ok(review_event("error", &e))).await;
        }
    });

    // 客户端断开 → Response 被 drop → 包装流被 drop → cancel 触发，
    // provider 的在途请求随之取消，任务退出。
    struct CancelOnDropStream {
        cancel: tokio_util::sync::CancellationToken,
        inner: std::pin::Pin<
            Box<
                dyn futures::Stream<
                        Item = Result<axum::response::sse::Event, std::convert::Infallible>,
                    > + Send,
            >,
        >,
    }
    impl futures::Stream for CancelOnDropStream {
        type Item = Result<axum::response::sse::Event, std::convert::Infallible>;
        fn poll_next(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            self.inner.as_mut().poll_next(cx)
        }
    }
    impl Drop for CancelOnDropStream {
        fn drop(&mut self) {
            self.cancel.cancel();
        }
    }

    let stream = CancelOnDropStream {
        cancel,
        inner: Box::pin(tokio_stream::wrappers::ReceiverStream::new(rx)),
    };
    Ok(axum::response::Sse::new(stream)
        .keep_alive(axum::response::sse::KeepAlive::default())
        .into_response())
}

async fn run_review(
    provider: &std::sync::Arc<dyn dtcloud_code_core::provider::Provider>,
    root: &Path,
    paths: &[String],
    tx: &tokio::sync::mpsc::Sender<Result<axum::response::sse::Event, std::convert::Infallible>>,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(), String> {
    // 审查范围：指定 paths 时按文件取 diff（覆盖未暂存/已暂存/未跟踪），
    // 否则审查整个工作区。
    let full_diff = if paths.is_empty() {
        let diff = git_output(root, &["diff"]).await.unwrap_or_default();
        let staged = git_output(root, &["diff", "--cached"])
            .await
            .unwrap_or_default();
        if diff.is_empty() && staged.is_empty() {
            let _ = tx
                .send(Ok(review_event(
                    "chunk",
                    "没有检测到代码变更（git diff 为空）。请先修改代码后再审查。",
                )))
                .await;
            let _ = tx.send(Ok(review_event("done", ""))).await;
            return Ok(());
        }
        // 单段各占一半预算，总量不超过 MAX_REVIEW_DIFF_BYTES。
        let diff = truncate_with_note(
            &diff,
            MAX_REVIEW_DIFF_BYTES / 2,
            "…（未暂存变更超过 48 KB，超出部分未纳入审查）",
        );
        let staged = truncate_with_note(
            &staged,
            MAX_REVIEW_DIFF_BYTES / 2,
            "…（已暂存变更超过 48 KB，超出部分未纳入审查）",
        );
        if !diff.is_empty() && !staged.is_empty() {
            format!(
                "## 未暂存变更\n\n```diff\n{diff}\n```\n\n## 已暂存变更\n\n```diff\n{staged}\n```"
            )
        } else if !staged.is_empty() {
            format!("```diff\n{staged}\n```")
        } else {
            format!("```diff\n{diff}\n```")
        }
    } else {
        let mut scoped = Vec::new();
        for path in paths {
            let file_diff = git_diff_data(root, path).await.map_err(|e| {
                let axum::Json(value) = e.1;
                value
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("git diff 失败")
                    .to_string()
            })?;
            if !file_diff.is_empty() {
                scoped.push(file_diff);
            }
        }
        if scoped.is_empty() {
            let _ = tx
                .send(Ok(review_event(
                    "chunk",
                    "指定文件没有检测到代码变更。请先修改代码后再审查。",
                )))
                .await;
            let _ = tx.send(Ok(review_event("done", ""))).await;
            return Ok(());
        }
        let joined = truncate_with_note(
            &scoped.join("\n"),
            MAX_REVIEW_DIFF_BYTES,
            "…（变更超过 96 KB，超出部分未纳入审查）",
        );
        format!("```diff\n{joined}\n```")
    };

    let _ = tx.send(Ok(review_event("status", "正在审查代码..."))).await;

    let prompt = format!(
        "你是一位资深代码审查工程师。请审查以下代码变更，从以下维度给出评价：\n\n\
         ## 审查维度\n\
         1. **正确性** — 逻辑是否正确？有无 bug？\n\
         2. **安全性** — 有无安全漏洞？（注入、XSS、敏感信息泄露等）\n\
         3. **性能** — 有无性能问题？\n\
         4. **可读性** — 代码风格、命名是否清晰？\n\
         5. **最佳实践** — 是否遵循语言/框架的最佳实践？\n\n\
         ## 代码变更\n\
         {full_diff}\n\n\
         ## 输出格式\n\
         请用以下格式输出：\n\n\
         ### 总体评分\n\
         ⭐ X/5 — 一句话总结\n\n\
         ### 详细分析\n\
         逐维度分析，指出具体问题。\n\n\
         ### 问题列表\n\
         按严重程度排列（🔴 严重 / 🟡 警告 / 🟢 建议）\n\n\
         ### 改进建议\n\
         具体的改进方向。"
    );

    let messages = std::sync::Arc::new(vec![
        dtcloud_code_core::message::Message::system(
            "你是一位资深代码审查工程师，擅长发现代码中的问题和风险。",
        ),
        dtcloud_code_core::message::Message::user(prompt),
    ]);
    let request = dtcloud_code_core::provider::Request {
        messages,
        tools: std::sync::Arc::new(Vec::new()),
        model: None,
        reasoning_effort: None,
        max_tokens: None,
    };

    let _ = tx
        .send(Ok(review_event("status", "AI 正在分析代码...")))
        .await;

    let mut chunks = provider
        .stream(request, cancel.clone())
        .await
        .map_err(|e| format!("审查请求失败: {e}"))?;

    let mut text = String::new();
    let mut errored: Option<String> = None;
    while let Some(chunk) = chunks.recv().await {
        match chunk {
            Ok(dtcloud_code_core::provider::Chunk::TextDelta(delta)) => {
                text.push_str(&delta);
                let _ = tx.send(Ok(review_event("chunk", &delta))).await;
            }
            Ok(_) => {}
            Err(e) => {
                errored = Some(format!("审查失败: {e}"));
                break;
            }
        }
    }
    if let Some(e) = errored {
        let _ = tx.send(Ok(review_event("error", &e))).await;
        return Ok(());
    }
    if text.is_empty() {
        let _ = tx.send(Ok(review_event("chunk", "审查结果为空"))).await;
    }
    let _ = tx.send(Ok(review_event("done", ""))).await;
    Ok(())
}

// ────────────────────────────── Rules / Memories 面板 ──────────────────────────────
//
// 逻辑分别在 core::rules（白名单文件读写，与 desktop Tauri 命令共享）和
// dtcloud-code-memory（SQLite+FTS5，与 agent 的 remember/recall 工具同库）。
// 响应 shape 对齐 desktop 前端面板消费类型（RuleFile / MemoryEntry）。

/// 面板 home：`home_override`（测试注入）优先，否则真实 $HOME。
fn panel_home(state: &AppState) -> Option<PathBuf> {
    state
        .home_override
        .clone()
        .or_else(dtcloud_code_core::util::home_dir)
}

fn rules_api_error(error: dtcloud_code_core::rules::RulesError) -> ApiError {
    use dtcloud_code_core::rules::RulesError as E;
    let status = match &error {
        // 白名单外路径/名称一律 403（与 git 面板"仓库外路径"语义一致）。
        E::PathNotAllowed | E::CreateNotAllowed | E::DeleteNotAllowed => {
            axum::http::StatusCode::FORBIDDEN
        }
        E::AlreadyExists(_) => axum::http::StatusCode::CONFLICT,
        E::Io { .. } => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
    };
    (
        status,
        axum::Json(serde_json::json!({ "error": error.to_string() })),
    )
}

/// GET /api/rules[?root=...] —— 全局 + 项目规则文件列表。
pub async fn rules_list_handler(
    state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let root = resolve_workspace_root(query.get("root").map(String::as_str))?;
    let home = panel_home(&state);
    let rules = dtcloud_code_core::rules::list_rules(home.as_deref(), &root).await;
    Ok(axum::Json(serde_json::json!({ "rules": rules })))
}

#[derive(Deserialize)]
pub struct RuleCreateBody {
    pub name: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub root: Option<String>,
}

/// POST /api/rules {name, content, root?} —— 创建项目规则文件（已存在则 409）。
pub async fn rule_create_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    axum::Json(body): axum::Json<RuleCreateBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let root = resolve_workspace_root(root_of(&body.root, &query))?;
    dtcloud_code_core::rules::create_rule(&root, &body.name, &body.content)
        .await
        .map_err(rules_api_error)?;
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct RuleSaveBody {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub root: Option<String>,
}

/// POST /api/rules/save {path, content, root?} —— 覆盖保存（全局/项目白名单）。
pub async fn rule_save_handler(
    state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    axum::Json(body): axum::Json<RuleSaveBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let root = resolve_workspace_root(root_of(&body.root, &query))?;
    let home = panel_home(&state);
    dtcloud_code_core::rules::save_rule(home.as_deref(), &root, &body.path, &body.content)
        .await
        .map_err(rules_api_error)?;
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct RulePathBody {
    pub path: String,
    #[serde(default)]
    pub root: Option<String>,
}

/// POST /api/rules/delete {path, root?} —— 删除项目规则（全局不可删）。
pub async fn rule_delete_handler(
    _state: State<AppState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    axum::Json(body): axum::Json<RulePathBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let root = resolve_workspace_root(root_of(&body.root, &query))?;
    dtcloud_code_core::rules::delete_rule(&root, &body.path)
        .await
        .map_err(rules_api_error)?;
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

/// 打开记忆库：生产路径走 `Memory::load()` 进程级缓存连接（与 agent 工具
/// 同库同连接）；测试注入 `home_override` 时用显式路径打开，隔离真实用户库。
fn open_panel_memory(state: &AppState) -> dtcloud_code_memory::Memory {
    match &state.home_override {
        Some(home) => {
            dtcloud_code_memory::Memory::load_from(&home.join(".dtcloud-code").join("memory.db"))
        }
        None => dtcloud_code_memory::Memory::load(),
    }
}

/// GET /api/memories —— 全部记忆条目（按 key 排序）。
pub async fn memories_list_handler(
    state: State<AppState>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let memory = open_panel_memory(&state);
    // rusqlite 连接是同步阻塞 IO：整段进 spawn_blocking（与 desktop
    // memory.rs / core memory_tools.rs 同一范式）。
    let entries = tokio::task::spawn_blocking(move || memory.list())
        .await
        .map_err(|error| internal_api_error("记忆列表任务异常", error))?;
    let memories: Vec<serde_json::Value> = entries
        .into_iter()
        .map(|(key, value)| serde_json::json!({ "key": key, "value": value }))
        .collect();
    Ok(axum::Json(serde_json::json!({ "memories": memories })))
}

#[derive(Deserialize)]
pub struct MemorySetBody {
    pub key: String,
    #[serde(default)]
    pub value: String,
}

/// POST /api/memories {key, value} —— 新增或覆盖记忆。
pub async fn memory_set_handler(
    state: State<AppState>,
    axum::Json(body): axum::Json<MemorySetBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let key = body.key.trim().to_string();
    if key.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "key 不能为空" })),
        ));
    }
    let memory = open_panel_memory(&state);
    let value = body.value;
    tokio::task::spawn_blocking(move || memory.remember(&key, &value))
        .await
        .map_err(|error| internal_api_error("记忆写入任务异常", error))?;
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct MemoryDeleteBody {
    pub key: String,
}

/// POST /api/memories/delete {key} —— 删除记忆（不存在的 key 幂等成功）。
pub async fn memory_delete_handler(
    state: State<AppState>,
    axum::Json(body): axum::Json<MemoryDeleteBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let key = body.key.trim().to_string();
    if key.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "key 不能为空" })),
        ));
    }
    let memory = open_panel_memory(&state);
    tokio::task::spawn_blocking(move || memory.forget(&key))
        .await
        .map_err(|error| internal_api_error("记忆删除任务异常", error))?;
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

// ────────────────────────────── 公众号激活（免费通道） ──────────────────────────────

/// 网关基地址（config `free_gateway_url` 经三级解析：env > config > 默认）。
fn gateway_base(state: &AppState) -> String {
    dtcloud_code_config::free_gateway_base_url(Some(&state.config.free_gateway_url))
}

/// 设备 ID：device-id 文件首读会生成并落盘（同步 fs），放 spawn_blocking
/// 遵循 async 路径不做阻塞 IO 的约定。
async fn require_device_id() -> Result<String, ApiError> {
    tokio::task::spawn_blocking(dtcloud_code_config::device_id)
        .await
        .map_err(|error| internal_api_error("设备 ID 任务异常", error))?
        .ok_or_else(|| {
            (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({
                    "error": "无法获取设备 ID（~/.dtcloud-code/device-id 读写失败）"
                })),
            )
        })
}

/// GET /api/gateway/qrcode：公众号带参二维码（scene = 本机 device_id，
/// 返回 SVG 供前端 data URL 内联 + 原始 URL）。
pub async fn gateway_qrcode_handler(
    state: State<AppState>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let device_id = require_device_id().await?;
    let base = gateway_base(&state);
    let qr = dtcloud_code_core::activation::fetch_qrcode(&base, &device_id)
        .await
        .map_err(|error| {
            (
                axum::http::StatusCode::BAD_GATEWAY,
                axum::Json(serde_json::json!({ "error": error.to_string() })),
            )
        })?;
    let svg = dtcloud_code_core::activation::render_qr_svg(&qr.url).map_err(|error| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": error.to_string() })),
        )
    })?;
    Ok(axum::Json(
        serde_json::json!({ "qr_svg": svg, "url": qr.url }),
    ))
}

/// GET /api/gateway/activation：本机设备激活状态与今日额度（前端 3s 轮询，
/// 网关不可达返回 502 由前端静默重试）。
pub async fn gateway_activation_handler(
    state: State<AppState>,
) -> Result<axum::Json<dtcloud_code_core::activation::GatewayActivation>, ApiError> {
    let device_id = require_device_id().await?;
    let base = gateway_base(&state);
    let dto = dtcloud_code_core::activation::fetch_activation(&base, &device_id)
        .await
        .map_err(|error| {
            (
                axum::http::StatusCode::BAD_GATEWAY,
                axum::Json(serde_json::json!({ "error": error.to_string() })),
            )
        })?;
    Ok(axum::Json(dto))
}

// ────────────────────────────── 纯函数单测 ──────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_status_distinguishes_index_and_worktree_changes() {
        let staged = parse_porcelain_line("M  staged.rs").unwrap();
        assert!(staged.staged);
        assert!(!staged.has_unstaged);
        assert!(!staged.untracked);

        let mixed = parse_porcelain_line("MM mixed.rs").unwrap();
        assert!(mixed.staged);
        assert!(mixed.has_unstaged);
        assert_eq!(mixed.status, "M");

        let untracked = parse_porcelain_line("?? new.rs").unwrap();
        assert!(!untracked.staged);
        assert!(untracked.untracked);
        assert_eq!(untracked.status, "?");
    }

    #[test]
    fn file_diff_combines_staged_and_unstaged_sections() {
        let combined = join_file_diffs("unstaged\n", "staged\n");
        assert!(combined.contains("## 未暂存变更\nunstaged"));
        assert!(combined.contains("## 已暂存变更\nstaged"));
        assert_eq!(join_file_diffs("only\n", ""), "only\n");
        assert_eq!(join_file_diffs("", "only\n"), "only\n");
        assert_eq!(join_file_diffs("", ""), "");
    }

    #[test]
    fn flag_param_accepts_common_truthy_spellings() {
        let mut query = std::collections::HashMap::new();
        query.insert("case".to_string(), "1".to_string());
        assert!(flag_param(&query, "case"));
        query.insert("regex".to_string(), "false".to_string());
        assert!(!flag_param(&query, "regex"));
        assert!(!flag_param(&query, "missing"));
    }

    #[test]
    fn porcelain_rename_takes_destination_path() {
        let renamed = parse_porcelain_line("R  old.rs -> new.rs").unwrap();
        assert_eq!(renamed.path, "new.rs");
        assert!(renamed.staged);
        assert!(!renamed.has_unstaged);

        let copied = parse_porcelain_line("C  src/a.rs -> src/b.rs").unwrap();
        assert_eq!(copied.path, "src/b.rs");
        assert!(copied.staged);
    }

    #[test]
    fn truncate_with_note_respects_char_boundaries() {
        let text = "中文".repeat(300);
        let cut = truncate_with_note(&text, 10, "…截断");
        assert!(cut.chars().count() < 310);
        assert!(cut.ends_with("…截断"));

        assert_eq!(truncate_with_note("short", 100, "x"), "short");
    }
}
