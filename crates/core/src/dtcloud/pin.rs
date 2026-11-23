use super::git;
use super::git::{current_head, describe_tags};
use super::meta::{short_sha, write_meta};
use super::{
    company_ai_rules_path, dtcloud_base_path, init_command, UpdateError, UpdateReport,
    UpdateStatus, COMPANY_AI_RULES_REPO, DTCLOUD_REPO,
};
use crate::dtframe::{dtframe_base_path, DTFRAME_REPO};
use std::path::{Path, PathBuf};

/// Pin 核心逻辑：checkout → 写项目级 lock + meta 到 `lock_root`。
///
/// 注意：pin 后**不**做 `git pull`。理由：checkout 到具体 commit-ish 后
/// HEAD 已落到目标 commit，再 pull 会进 detached HEAD 且通常失败；
/// pin 的语义本身就是「锁定到这个 commit」，无需再拉新。
///
/// meta 写盘失败与 update 路径一致上抛：受管状态丢了 = 异常，调用方必须知晓。
pub(super) fn pin_at_impl(
    path: &Path,
    component: &str,
    source: &str,
    sha_or_tag: &str,
    lock_root: &Path,
) -> Result<UpdateReport, UpdateError> {
    if !path.exists() {
        return Err(UpdateError::Git(format!(
            "{component} 未安装。请先运行 `{}` 或 `dtcode update {component}`。",
            init_command(component)
        )));
    }
    let before = short_sha(&current_head(path));
    let status = git::run_git()
        .args(["-C", &path.to_string_lossy(), "checkout", sha_or_tag])
        .status()
        .map_err(|e| UpdateError::Git(format!("git checkout 启动失败: {e}")))?;
    if !status.success() {
        return Err(UpdateError::Git(format!(
            "`git checkout {sha_or_tag}` 失败（退出码 {:?}）",
            status.code()
        )));
    }
    let after = short_sha(&current_head(path));
    let tags = describe_tags(path);
    let status_enum = if before == after {
        UpdateStatus::UpToDate
    } else {
        UpdateStatus::Updated
    };
    let lock_path = lock_root.join(format!(".{component}.lock"));
    let lock = serde_json::json!({
        "commit": &after,
        "tag": tags.first().cloned().unwrap_or_default(),
        "pinned_at": now_unix_secs(),
        "source": source,
    });
    let lock_json = serde_json::to_string_pretty(&lock)
        .map_err(|e| UpdateError::Git(format!("序列化 {} 失败: {e}", lock_path.display())))?;
    crate::util::atomic_write_with_mode(&lock_path, lock_json.as_bytes(), 0o600)
        .map_err(|e| UpdateError::Git(format!("写 {} 失败: {e}", lock_path.display())))?;
    let report = UpdateReport {
        component: component.to_string(),
        path: path.to_path_buf(),
        source: source.to_string(),
        local_before: before,
        local_after: after,
        remote_ahead: 0, // pin 不 fetch；HEAD 已脱离 @{u}，记 0（语义见字段文档）
        tags,
        status: status_enum,
        pinned: true,
    };
    write_meta(path, &report)?;
    Ok(report)
}

/// 路径参数化的 DTCloud pin（lock 写到 cwd，用于端到端测试）。
pub fn pin_dtcloud_at(
    path: &Path,
    source: &str,
    sha_or_tag: &str,
) -> Result<UpdateReport, UpdateError> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    pin_at_impl(path, "dtcloud", source, sha_or_tag, &cwd)
}

/// 路径参数化的企业 AI 规范 pin（lock 写到 cwd，用于端到端测试）。
pub fn pin_company_ai_rules_at(
    path: &Path,
    source: &str,
    sha_or_tag: &str,
) -> Result<UpdateReport, UpdateError> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    pin_at_impl(path, "company-ai-rules", source, sha_or_tag, &cwd)
}

/// 解析 lock 文件目标目录。
///
/// `Some(p)` 走指定路径；`None` 回退到 `current_dir()`（保留旧默认行为）。
/// 用 `unwrap_or_else` 处理 cwd 读取失败（罕见，如 cwd 被删），回退到 `.`。
fn resolve_lock_root(lock_dir: Option<&Path>) -> PathBuf {
    match lock_dir {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    }
}

/// 将 DTCloud 钉到指定 commit-ish（短 SHA / 全 SHA / tag / branch）。
///
/// checkout → 写项目级 lock。lock 写入位置由 `lock_dir` 决定：`Some` 走指定
/// 目录；`None` 回退到 `current_dir()`（保留旧默认）。CLI 用 `--project-root`
/// 把 worktree / monorepo 场景的 lock 落到正确位置，避免被丢进临时目录。
pub fn pin_dtcloud(sha_or_tag: &str, lock_dir: Option<&Path>) -> Result<UpdateReport, UpdateError> {
    let lock_root = resolve_lock_root(lock_dir);
    pin_at_impl(
        &dtcloud_base_path(),
        "dtcloud",
        DTCLOUD_REPO,
        sha_or_tag,
        &lock_root,
    )
}

/// 将企业 AI 规范钉到指定 commit-ish。`lock_dir` 语义同 `pin_dtcloud`。
pub fn pin_company_ai_rules(
    sha_or_tag: &str,
    lock_dir: Option<&Path>,
) -> Result<UpdateReport, UpdateError> {
    let lock_root = resolve_lock_root(lock_dir);
    pin_at_impl(
        &company_ai_rules_path(),
        "company-ai-rules",
        COMPANY_AI_RULES_REPO,
        sha_or_tag,
        &lock_root,
    )
}

/// 路径参数化的 dt_frame 参考源码 pin（lock 写到 cwd，用于端到端测试）。
pub fn pin_dtframe_at(
    path: &Path,
    source: &str,
    sha_or_tag: &str,
) -> Result<UpdateReport, UpdateError> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    pin_at_impl(path, "dtframe", source, sha_or_tag, &cwd)
}

/// 将 dt_frame 参考源码钉到指定 commit-ish。`lock_dir` 语义同 `pin_dtcloud`。
pub fn pin_dtframe(sha_or_tag: &str, lock_dir: Option<&Path>) -> Result<UpdateReport, UpdateError> {
    let lock_root = resolve_lock_root(lock_dir);
    pin_at_impl(
        &dtframe_base_path(),
        "dtframe",
        DTFRAME_REPO,
        sha_or_tag,
        &lock_root,
    )
}

/// 当前 Unix 纪元秒数（自 `chrono` 风格改为纯 `std::time` —— 不引第三方依赖）。
///
/// 用途：lock 文件里的 `pinned_at` 时间戳。**不是** ISO 8601 —— 是裸秒数
/// （`format!("{secs}")`），人类可读够用且无 chrono 依赖。
fn now_unix_secs() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}
