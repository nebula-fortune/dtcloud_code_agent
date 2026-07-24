use super::git;
use super::git::{current_head, describe_tags, rev_count_head_to_upstream};
use super::meta::{short_sha, write_meta};
use super::{
    company_ai_rules_path, dtcloud_base_path, UpdateError, UpdateReport, UpdateStatus,
    COMPANY_AI_RULES_REPO, DTCLOUD_REPO,
};
use std::path::Path;

/// 受管更新核心逻辑（可复用）。
///
/// 已存在则 `git pull --ff-only`；不存在返回 `Err`。`strict=true` 在 pull
/// 失败时返回 `Err`；否则写 meta 并 warn。
///
/// 失败分类：
/// - 本地与上游分叉（`rev-list HEAD..@{u}` > 0）→ `UpdateStatus::Diverged`，
///   strict 时返回 `UpdateError::Diverged`；
/// - 其他 pull 失败（网络、权限、`@{{u}}` 不可解析等）→ `UpdateStatus::Failed(msg)`，
///   strict 时返回 `UpdateError::Git(msg)`。
///
/// 失败时 `local_after` 与 `local_before` 保持一致（pull 未生效），便于
/// 调用方直观看出「本地 X、远端在 N 个 commit 之后」。`remote_ahead` 记录
/// 上游偏移（fetch 缓存里 @{u} 指向的 commit 数）。
///
/// meta 写入失败视为严重错误（meta 是受管状态的唯一来源，丢失会令调用方对
/// 本地状态的视图错位），与成功路径一致：失败时 `?` 上抛（→ `UpdateError::Git`）。
fn update_at_impl(
    path: &Path,
    component: &str,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    if !path.exists() {
        return Err(UpdateError::Git(format!(
            "{component} 未安装（{} 不存在）。请先运行 `dtcode init dtcloud`。",
            path.display()
        )));
    }
    let mut report = UpdateReport {
        component: component.to_string(),
        path: path.to_path_buf(),
        source: source.to_string(),
        local_before: short_sha(&current_head(path)),
        local_after: String::new(),
        remote_ahead: 0,
        tags: Vec::new(),
        status: UpdateStatus::UpToDate,
        pinned: false,
    };
    let status = git::run_git()
        .args(["-C", &path.to_string_lossy(), "pull", "--ff-only"])
        .status()
        .map_err(|e| UpdateError::Git(format!("git pull 启动失败: {e}")))?;
    if !status.success() {
        let msg = format!("`git pull` 退出码 {:?}", status.code());
        // 区分分叉 vs 网络/git 错误：分叉时上游领先 N 个 commit（N > 0），
        // rev-list 返回正数；其他情形（rev-list 失败或返回 0）保持 Failed。
        let remote_ahead = rev_count_head_to_upstream(path).unwrap_or(0);
        report.status = if remote_ahead > 0 {
            UpdateStatus::Diverged
        } else {
            UpdateStatus::Failed(msg.clone())
        };
        // pull 未生效，本地 HEAD 不变；明确把 local_after 设为 local_before
        // 而不是留空，方便调用方对比。
        report.local_after = report.local_before.clone();
        report.remote_ahead = remote_ahead as usize;
        // meta 写入失败与成功路径一致上抛：受管状态丢了 = 异常，调用方必须知晓。
        write_meta(path, &report)?;
        if strict {
            return Err(match report.status {
                UpdateStatus::Diverged => UpdateError::Diverged {
                    local: report.local_before.clone(),
                    remote_ahead: report.remote_ahead,
                },
                UpdateStatus::Failed(m) => UpdateError::Git(m),
                _ => unreachable!(),
            });
        }
        match &report.status {
            UpdateStatus::Diverged => {
                eprintln!(
                    "   ⚠ 本地分支与远端分叉（pull --ff-only 无法 fast-forward），将保持当前版本。"
                );
            }
            UpdateStatus::Failed(m) => {
                eprintln!("   ⚠ {m}，将保持当前版本。");
            }
            _ => unreachable!(),
        }
        return Ok(report);
    }
    report.local_after = short_sha(&current_head(path));
    report.tags = describe_tags(path);
    // pull 成功，HEAD 已与 @{u} 同步。
    report.remote_ahead = 0;
    report.status = if report.local_before == report.local_after {
        UpdateStatus::UpToDate
    } else {
        UpdateStatus::Updated
    };
    write_meta(path, &report)?;
    Ok(report)
}

/// 路径参数化的 DTCloud 更新（用于端到端测试）。
pub fn update_dtcloud_at(
    path: &Path,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    update_at_impl(path, "dtcloud", source, strict)
}

/// 路径参数化的企业 AI 规范更新（用于端到端测试）。
pub fn update_company_ai_rules_at(
    path: &Path,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    update_at_impl(path, "company-ai-rules", source, strict)
}

/// 拉取 DTCloud 仓库最新代码。
///
/// 已存在则 `git pull --ff-only`；不存在返回 `Err`（首次 install 走
/// `clone_dtcloud`）。`strict=true` 在 pull 失败时返回 `Err`；否则仅 warn。
pub fn update_dtcloud(strict: bool) -> Result<UpdateReport, UpdateError> {
    update_dtcloud_at(&dtcloud_base_path(), DTCLOUD_REPO, strict)
}

/// 检查 DTCloud 更新（**fetch-only**：只 `git fetch`，不 pull，不写 meta）。
///
/// 返回 `local_before = HEAD`（当前未变）、`local_after = ""`（不变就不记）、
/// `remote_ahead = rev-list --count HEAD..@{u}`；`status = UpToDate`。
/// `strict=false` 时若 fetch 失败则 warn 并按 `UpToDate/0` 报告（check 语义是
/// 「查询」，不是「变更」；网络问题不应升级为错误）；`strict=true` 时 fetch
/// 失败 → `Err(UpdateError::Git(msg))`，与 update 路径一致。
pub fn check_dtcloud_update(strict: bool) -> Result<UpdateReport, UpdateError> {
    check_at_impl(&dtcloud_base_path(), "dtcloud", DTCLOUD_REPO, strict)
}

/// 拉取企业 AI 规范仓库最新代码。
pub fn update_company_ai_rules(strict: bool) -> Result<UpdateReport, UpdateError> {
    update_company_ai_rules_at(&company_ai_rules_path(), COMPANY_AI_RULES_REPO, strict)
}

/// 检查企业 AI 规范更新（**fetch-only**：只 `git fetch`，不 pull，不写 meta）。
pub fn check_company_ai_rules_update(strict: bool) -> Result<UpdateReport, UpdateError> {
    check_at_impl(
        &company_ai_rules_path(),
        "company-ai-rules",
        COMPANY_AI_RULES_REPO,
        strict,
    )
}

/// 路径参数化的 DTCloud 检查（用于端到端测试）。
pub fn check_dtcloud_at(
    path: &Path,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    check_at_impl(path, "dtcloud", source, strict)
}

/// 路径参数化的企业 AI 规范检查（用于端到端测试）。
pub fn check_company_ai_rules_at(
    path: &Path,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    check_at_impl(path, "company-ai-rules", source, strict)
}

/// 受管 check 核心逻辑（fetch-only）。
///
/// `git fetch` 更新远端 tracking refs（不动 working tree，不动 meta），
/// 再用 `rev-list --count HEAD..@{u}` 报告远端偏移。`strict=false` 时 fetch
/// 失败 warn 并按 UpToDate/0 报告（check 的语义是「查询」，网络抖动不应
/// 升级为错误）；`strict=true` 时 fetch 失败 → `Err(UpdateError::Git(msg))`，
/// 让 CI 一致 fail。
fn check_at_impl(
    repo: &Path,
    component: &str,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    if !repo.exists() {
        return Err(UpdateError::Git(format!(
            "{component} 未安装（{} 不存在）。请先运行 `dtcode init dtcloud`。",
            repo.display()
        )));
    }
    let fetch = git::run_git()
        .args(["-C", &repo.to_string_lossy(), "fetch", "--quiet"])
        .status()
        .map_err(|e| UpdateError::Git(format!("git fetch 启动失败: {e}")))?;
    if !fetch.success() {
        let msg = format!("`git fetch` 退出码 {:?}", fetch.code());
        if strict {
            return Err(UpdateError::Git(msg));
        }
        eprintln!("   ⚠ {msg}，按 UpToDate/0 报告。");
        return Ok(UpdateReport {
            component: component.to_string(),
            path: repo.to_path_buf(),
            source: source.to_string(),
            local_before: short_sha(&current_head(repo)),
            local_after: String::new(),
            remote_ahead: 0,
            tags: describe_tags(repo),
            status: UpdateStatus::UpToDate,
            pinned: false,
        });
    }
    let remote_ahead = rev_count_head_to_upstream(repo).unwrap_or(0) as usize;
    let local_before = short_sha(&current_head(repo));
    let tags = describe_tags(repo);
    Ok(UpdateReport {
        component: component.to_string(),
        path: repo.to_path_buf(),
        source: source.to_string(),
        local_before,
        local_after: String::new(), // check 不改本地，留空表示「无变化」
        remote_ahead,
        tags,
        status: UpdateStatus::UpToDate,
        pinned: false,
    })
}
