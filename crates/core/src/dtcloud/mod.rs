//! DTCloud 项目初始化与环境管理。
//!
//! 提供 DTCloud 企业级 ERP 项目的检测、克隆、依赖安装与 AI 规范加载功能。
//! 当用户需要创建项目时，默认假设为 DTCloud 项目；若本地未检测到 DTCloud 环境，
//! 则询问用户是否正在开发 DTCloud 项目（默认是），自动克隆仓库并安装依赖。

mod agents_md;
mod company_ai_rules;
mod context;
mod database;
mod detect;
mod env;
mod git;
mod init;
mod meta;
mod modules;
mod pin;
mod plus;
mod prompt;
mod update;

pub use agents_md::{dtcloud_addons_ai_dir, generate_dtcloud_agents_md};
pub use company_ai_rules::clone_company_ai_rules;
pub use context::{build_dtcloud_context, is_dtcloud_intent};
pub use database::{
    check_postgresql, create_database_user, database_info, detect_database, ensure_database,
    try_install_postgresql, DatabaseStatus,
};
pub use detect::{detect_company_ai_rules, detect_dtcloud, is_dtcloud_project};
pub use env::{check_python_version, setup_dtcloud_environment};
pub use init::{clone_dtcloud, ensure_dtcloud_environment};
pub use modules::{
    list_available_modules, parse_manifest_full, scan_module_models, ModelInfo, ModuleInfo,
};
pub use pin::{
    pin_company_ai_rules, pin_company_ai_rules_at, pin_dtcloud, pin_dtcloud_at, pin_dtframe,
    pin_dtframe_at,
};
pub use plus::{
    build_dtcloud_plus_context, clone_dtcloud_plus, detect_dtcloud_plus, dtcloud_plus_path,
    is_dtcloud_plus_intent,
};
pub use prompt::ask_dtcloud_project;
pub use update::{
    check_company_ai_rules_at, check_company_ai_rules_update, check_dtcloud_at,
    check_dtcloud_update, check_dtframe_at, check_dtframe_update, update_company_ai_rules,
    update_company_ai_rules_at, update_dtcloud, update_dtcloud_at, update_dtframe,
    update_dtframe_at, UpdateError, UpdateReport, UpdateStatus,
};

// 供同族子模块以 `super::ask_confirm` 复用的内部交互 helper（不对外暴露）。
use prompt::ask_confirm;

use std::path::PathBuf;

use crate::util::dtcloud_data_dir;

/// DTCloud 仓库地址（Gitee 镜像）。
pub(super) const DTCLOUD_REPO: &str = "https://gitee.com/dtcloud360/dtcloud.git";

/// 企业级 AI 规范仓库地址（Gitee）。
pub(super) const COMPANY_AI_RULES_REPO: &str =
    "https://gitee.com/open_product/company-ai-rules.git";

/// DTCloud 默认安装目录名（位于 `~/.dtcloud-code/` 下）。
const DTCLOUD_DIR: &str = "dtcloud";

/// 企业级 AI 规范目录名（位于 `~/.dtcloud-code/` 下）。
const COMPANY_AI_RULES_DIR: &str = "company-ai-rules";

// ---------------------------------------------------------------------------
// 命名工具
// ---------------------------------------------------------------------------

/// 模块/字段名转 PascalCase 类名（`library_book` → `LibraryBook`）。
///
/// 单一来源：`tool-builtin` 的模块骨架生成与 `desktop/src-tauri` 的模块
/// 解析面板都依赖它。此前两处各有一份副本，且行为已分叉（一处过滤空段、
/// 一处不过滤）——`a__b` 这类连续下划线会产生大小写不一致的类名。此处统一
/// 采用「过滤空段」语义（更稳健）。
#[must_use]
pub fn to_pascal_case(snake: &str) -> String {
    snake
        .split('_')
        .filter(|seg| !seg.is_empty())
        .map(|seg| {
            let mut chars = seg.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod pascal_tests {
    use super::to_pascal_case;

    #[test]
    fn snake_to_pascal() {
        assert_eq!(to_pascal_case("library_book"), "LibraryBook");
        assert_eq!(to_pascal_case("sale"), "Sale");
        assert_eq!(to_pascal_case("a_b_c"), "ABC");
    }

    #[test]
    fn consecutive_underscores_are_ignored() {
        // 行为分叉的回归点：过滤空段后 `a__b` 仍是 `AB`，不会插出空段。
        assert_eq!(to_pascal_case("a__b"), "AB");
        assert_eq!(to_pascal_case("_lead"), "Lead");
        assert_eq!(to_pascal_case("trail_"), "Trail");
    }

    #[test]
    fn empty_input_is_empty() {
        assert_eq!(to_pascal_case(""), "");
        assert_eq!(to_pascal_case("___"), "");
    }
}

// ---------------------------------------------------------------------------
// 路径工具
// ---------------------------------------------------------------------------

/// DTCloud 基础数据目录：`$HOME/.dtcloud-code/`
///
/// Returns `None` when `$HOME` is unset — callers decide whether to
/// skip the operation (e.g. a non-essential tool feature) or to
/// hard-fail (e.g. project scaffolding, company-ai-rules clone). The
/// previous implementation silently fell back to `.` (the process cwd),
/// which leaked state into whatever the agent was working on; that's
/// the regression C2 of this batch catches for this site.
#[must_use]
pub fn dtcloud_code_dir() -> Option<PathBuf> {
    dtcloud_data_dir()
}

/// DTCloud 源码路径：`~/.dtcloud-code/dtcloud/`
///
/// Panics on `$HOME` unset via [`dtcloud_code_dir_required`] — clone
/// operations must succeed or fail loudly, never silently write into
/// the project cwd.
pub fn dtcloud_base_path() -> PathBuf {
    dtcloud_code_dir_required().join(DTCLOUD_DIR)
}

/// 企业级 AI 规范路径：`~/.dtcloud-code/company-ai-rules/`
pub fn company_ai_rules_path() -> PathBuf {
    dtcloud_code_dir_required().join(COMPANY_AI_RULES_DIR)
}

/// Same as [`dtcloud_code_dir`] but panics if `$HOME` is unset. Used by
/// callers whose operation is mandatory (clone / ensure / scaffold)
/// rather than optional (background log, scaffold of an optional
/// sub-project).
pub fn dtcloud_code_dir_required() -> PathBuf {
    dtcloud_code_dir().unwrap_or_else(|| {
        panic!(
            "$HOME is unset; cannot resolve ~/.dtcloud-code. \
             Set the HOME environment variable to a writable directory and retry."
        )
    })
}

/// “未安装”提示里指向的 init 命令。
///
/// DTCloud 与企业规范都由 `dtcode init dtcloud` 带起；其余受管组件（dtframe）用自己的名字。
pub(super) fn init_command(component: &str) -> String {
    match component {
        "dtcloud" | "company-ai-rules" => "dtcode init dtcloud".to_string(),
        other => format!("dtcode init {other}"),
    }
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::agents_md::trim_to_first_section;
    use super::meta::{meta_path_for, read_meta, short_sha, write_meta};
    use super::pin::pin_at_impl;
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use tempfile::TempDir;

    /// RAII guard for the process-wide cwd: drops restore the captured cwd.
    ///
    /// `std::env::set_current_dir` is process-global; without this guard, a
    /// panic in the middle of a test would leave cwd poisoned for the rest
    /// of the suite (which runs tests in parallel by default). The guard is
    /// declared **before** `set_current_dir(&tmp)`, so Drop runs at scope
    /// exit regardless of panics along the way.
    struct CwdGuard(PathBuf);

    impl Drop for CwdGuard {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }

    fn make_fake_remote(tmp: &std::path::Path, name: &str) -> std::path::PathBuf {
        let remote = tmp.join(format!("{name}-remote"));
        std::fs::create_dir_all(&remote).unwrap();
        // 初始化裸仓库风格（带 working tree），方便后续 clone。
        let init = Command::new("git")
            .current_dir(tmp)
            .args(["init", "-q", "-b", "main", &remote.to_string_lossy()])
            .status();
        assert!(
            init.map(|s| s.success()).unwrap_or(false),
            "git init failed"
        );
        // 配置 user（避免 commit 时缺 user.email/user.name）。
        for kv in [("user.email", "test@test.com"), ("user.name", "Test")] {
            let s = Command::new("git")
                .current_dir(tmp)
                .args(["-C", &remote.to_string_lossy(), "config", kv.0, kv.1])
                .status()
                .expect("spawn git config");
            assert!(s.success(), "git config {} failed in fixture", kv.0);
        }
        std::fs::write(remote.join("README.md"), "v1\n").unwrap();
        let add = Command::new("git")
            .current_dir(tmp)
            .args(["-C", &remote.to_string_lossy(), "add", "."])
            .status();
        assert!(add.map(|s| s.success()).unwrap_or(false), "git add failed");
        let commit = Command::new("git")
            .current_dir(tmp)
            .args(["-C", &remote.to_string_lossy(), "commit", "-q", "-m", "v1"])
            .status();
        assert!(
            commit.map(|s| s.success()).unwrap_or(false),
            "git commit failed"
        );
        remote
    }

    fn clone_at(local: &std::path::Path, remote: &std::path::Path) {
        let s = Command::new("git")
            .current_dir(local.parent().unwrap_or_else(|| Path::new(".")))
            .args([
                "clone",
                "-q",
                &remote.to_string_lossy(),
                &local.to_string_lossy(),
            ])
            .status()
            .expect("spawn git clone");
        assert!(s.success(), "git clone failed: {local:?}");
        for kv in [("user.email", "test@test.com"), ("user.name", "Test")] {
            let _ = Command::new("git")
                .current_dir(local)
                .args(["-C", &local.to_string_lossy(), "config", kv.0, kv.1])
                .status();
        }
    }

    fn add_commit(repo: &std::path::Path, msg: &str) {
        std::fs::write(repo.join("README.md"), format!("{msg}\n")).unwrap();
        let s = Command::new("git")
            .current_dir(repo)
            .args(["-C", &repo.to_string_lossy(), "add", "."])
            .status()
            .expect("spawn git add");
        assert!(s.success(), "git add failed in fixture");
        let s = Command::new("git")
            .current_dir(repo)
            .args(["-C", &repo.to_string_lossy(), "commit", "-q", "-m", msg])
            .status()
            .expect("spawn git commit");
        assert!(s.success(), "git commit failed in fixture");
    }

    fn read_head(repo: &std::path::Path) -> String {
        let out = Command::new("git")
            .current_dir(repo)
            .args(["-C", &repo.to_string_lossy(), "rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse");
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn test_update_dtcloud_at_pulls_new_commit() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);
        // 推进 remote 一个新 commit。
        add_commit(&remote, "v2");

        let report = update_dtcloud_at(&local, "test-remote", false).unwrap();
        assert_eq!(report.component, "dtcloud");
        assert_eq!(report.status, UpdateStatus::Updated);
        assert_ne!(report.local_before, report.local_after);
        assert!(!report.pinned);
        assert_eq!(report.source, "test-remote");
        // meta 文件应当落盘到 component_root。
        assert!(local.join(".dtcloud-meta.json").exists());
        let read_back = read_meta(&local).unwrap();
        assert_eq!(read_back.status, UpdateStatus::Updated);
    }

    #[test]
    fn test_update_dtcloud_at_uptodate_when_no_new_commits() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        let report = update_dtcloud_at(&local, "test-remote", false).unwrap();
        assert_eq!(report.status, UpdateStatus::UpToDate);
        assert_eq!(report.local_before, report.local_after);
        // fresh remote 无 tag，应为空。
        assert!(report.tags.is_empty());
    }

    #[test]
    fn test_update_dtcloud_at_errors_when_path_missing() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("does-not-exist");
        let result = update_dtcloud_at(&missing, "test-remote", false);
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(msg.contains("未安装"), "expected '未安装' in error: {msg}");
    }

    /// strict + Diverged 应返回 `UpdateError::Diverged`，携带 local + remote_ahead。
    #[test]
    fn test_update_dtcloud_at_strict_diverged_returns_diverged_error() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);
        add_commit(&remote, "remote-advance");
        add_commit(&local, "local-advance");

        let result = update_dtcloud_at(&local, "test-remote", true);
        match result {
            Err(UpdateError::Diverged {
                local,
                remote_ahead,
            }) => {
                assert_eq!(remote_ahead, 1, "远端领先 1 个 commit");
                assert_eq!(local.len(), 7, "local 应是短 SHA");
            }
            other => panic!("strict + diverged 应返回 Diverged，实际: {other:?}"),
        }
    }

    #[test]
    fn test_update_dtcloud_at_strict_true_does_not_panic_on_success() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // strict=true 且 pull 成功 → 不应报错。
        let report = update_dtcloud_at(&local, "test-remote", true).unwrap();
        assert_eq!(report.status, UpdateStatus::UpToDate);
    }

    #[test]
    fn test_update_company_ai_rules_at_pulls_new_commit() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "rules");
        let local = tmp.path().join("company-ai-rules");
        clone_at(&local, &remote);
        add_commit(&remote, "rules-v2");

        let report = update_company_ai_rules_at(&local, "test-remote", false).unwrap();
        assert_eq!(report.component, "company-ai-rules");
        assert_eq!(report.status, UpdateStatus::Updated);
        assert_ne!(report.local_before, report.local_after);
        assert!(local.join(".dtcloud-meta.json").exists());
    }

    /// Follow-up 1：本地与远端分叉时（local 和 remote 各自领先于共同祖先），
    /// `update_at_impl` 应返回 `UpdateStatus::Diverged`，而非笼统的 `Failed`。
    #[test]
    fn test_update_dtcloud_at_returns_diverged_when_local_and_remote_have_diverged() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 让 remote 推进一个 commit（remote 现在领先于 local 的共同祖先）。
        add_commit(&remote, "remote-advance");
        // 同时让 local 也提交一个不同的 commit（local 现在也领先于共同祖先）。
        // 此时 local 与 remote 各自有不同的 commit，形成分叉。
        add_commit(&local, "local-advance");

        let before_head = read_head(&local);
        let report = update_dtcloud_at(&local, "test-remote", false).unwrap();
        let after_head = read_head(&local);

        assert_eq!(
            report.status,
            UpdateStatus::Diverged,
            "分叉场景应产出 Diverged；上游验证：本地 {before_head}、远端在 1 个 commit 之后、本地 HEAD 未被改动"
        );
        // pull 没成功，所以 local HEAD 不变。
        assert_eq!(
            before_head, after_head,
            "分叉场景下 pull 失败，本地 HEAD 应不变"
        );
    }

    /// Follow-up 1 反向断言：当 pull 失败**不是**因为分叉（这里是 remote 不可达），
    /// `rev-list HEAD..@{u}` 返回 0（上游 ref 仍指向原 cache 的 commit），
    /// 应保持 `Failed` 而非误判为 `Diverged`。
    #[test]
    fn test_update_dtcloud_at_returns_failed_when_pull_fails_not_diverged() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 把 origin 指向一个不存在的路径：pull 会以「非 git 仓库」失败（exit 1），
        // 但 @{u} 仍是上次成功 fetch 时缓存的 origin/main，rev-list 仍可解析并返回 0。
        let bad_remote = tmp.path().join("nonexistent_remote_xyz");
        let set_url = Command::new("git")
            .args([
                "-C",
                &local.to_string_lossy(),
                "remote",
                "set-url",
                "origin",
                &bad_remote.to_string_lossy(),
            ])
            .status()
            .expect("spawn git remote set-url");
        assert!(
            set_url.success(),
            "set-url must succeed to set up the fixture"
        );

        let report = update_dtcloud_at(&local, "test-remote", false).unwrap();

        match &report.status {
            UpdateStatus::Failed(_) => {} // 期望：网络/路径错误归类为 Failed
            UpdateStatus::Diverged => {
                panic!("remote 不可达应判定为 Failed，不应误判为 Diverged（rev-list HEAD..@{{u}} == 0 意味着没分叉）")
            }
            other => panic!("unexpected status: {other:?}"),
        }
        // local_before / local_after 都应反映未变化的 HEAD。
        assert_eq!(report.local_before, report.local_after);
    }

    #[test]
    fn test_pin_at_writes_lock_file_in_explicit_root() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 通过私有 helper 显式传入 lock_root，避免依赖 cwd（测试可并行）。
        let head = read_head(&local);
        let report = pin_at_impl(&local, "dtcloud", "test-remote", &head, tmp.path()).unwrap();

        assert!(report.pinned);
        let lock_path = tmp.path().join(".dtcloud.lock");
        assert!(lock_path.exists(), "lock 应位于 {}", lock_path.display());
        let lock_content = std::fs::read_to_string(&lock_path).unwrap();
        assert!(lock_content.contains("\"commit\""));
        assert!(lock_content.contains(&head[..7]));
    }

    #[test]
    fn test_pin_at_errors_when_path_missing() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("does-not-exist");
        let result = pin_at_impl(&missing, "dtcloud", "test-remote", "HEAD", tmp.path());
        assert!(result.is_err());
    }

    #[test]
    fn test_pin_dtcloud_at_uses_cwd_for_lock() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // pin_dtcloud_at 走 cwd —— 把 cwd 切到临时目录再调用。
        // `CwdGuard` 在 scope 退出时自动恢复（即便 panic），不污染后续测试。
        // cwd 是进程全局状态，chdir 期间必须用共享锁挡住其他 chdir 测试
        //（`#[serial]` 只互斥 serial 测试，挡不住非 serial 的 chdir）。
        let _cwd_guard = crate::util::cwd_lock();
        let _g = CwdGuard(std::env::current_dir().unwrap());
        std::env::set_current_dir(tmp.path()).unwrap();
        let report = pin_dtcloud_at(&local, "test-remote", "HEAD").unwrap();

        assert!(report.pinned);
        assert!(tmp.path().join(".dtcloud.lock").exists());
    }

    /// `check_dtcloud_at` 是 fetch-only：不动本地 HEAD，不写 meta，报告
    /// `remote_ahead = rev-list --count HEAD..@{u}`。
    #[test]
    fn test_check_dtcloud_at_is_fetch_only() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 推进 remote 一个 commit（与本地共同祖先之后又多 1 个）。
        add_commit(&remote, "v2");

        let before_head = read_head(&local);
        let report = check_dtcloud_at(&local, "test-remote", false).unwrap();
        let after_head = read_head(&local);

        assert_eq!(before_head, after_head, "check 不应改动本地 HEAD");
        assert_eq!(report.status, UpdateStatus::UpToDate);
        assert_eq!(report.local_before, short_sha(&before_head));
        assert_eq!(
            report.local_after, "",
            "check 不写 local_after（本地无变化）"
        );
        assert_eq!(report.remote_ahead, 1, "远端领先 1 个 commit");
        assert!(!report.pinned);
        // check 不写 meta —— 区别于 update。
        assert!(
            !local.join(".dtcloud-meta.json").exists(),
            "check 不应落盘 meta"
        );
    }

    /// `--strict` 在 check 路径应一致 fail：fetch 不可达时返回
    /// `UpdateError::Git(msg)`，让 CI 能用同一 flag 拒绝 check 失败。
    /// 反向断言：`strict=false` 路径下同样 fixture 应 warn + 返 Ok。
    #[test]
    fn test_check_dtcloud_at_strict_fetch_failure_returns_git_error() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 把 origin 指向一个不存在的路径：fetch 会以「非 git 仓库」失败（exit 128/1）。
        let bad_remote = tmp.path().join("nonexistent_remote_xyz");
        let set_url = Command::new("git")
            .args([
                "-C",
                &local.to_string_lossy(),
                "remote",
                "set-url",
                "origin",
                &bad_remote.to_string_lossy(),
            ])
            .status()
            .expect("spawn git remote set-url");
        assert!(
            set_url.success(),
            "set-url must succeed to set up the fixture"
        );

        // strict=true → Err(UpdateError::Git(...))
        let result = check_dtcloud_at(&local, "test-remote", true);
        match result {
            Err(UpdateError::Git(msg)) => {
                assert!(msg.contains("git fetch"), "msg 应提及 fetch 失败: {msg}");
            }
            other => panic!("strict + fetch 失败应返回 UpdateError::Git，实际: {other:?}"),
        }

        // 反向：strict=false → Ok(UpToDate/0)（网络抖动降级为查询）。
        let report = check_dtcloud_at(&local, "test-remote", false).unwrap();
        assert_eq!(report.status, UpdateStatus::UpToDate);
        assert_eq!(report.remote_ahead, 0);
    }

    /// dt_frame 参考源码复用同一套受管组件逻辑：组件名与“未安装”提示指向 dtframe 自己。
    #[test]
    fn test_dtframe_managed_component_reports_its_own_init_command() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("dtframe");
        for err in [
            update_dtframe_at(&missing, "test-remote", true).unwrap_err(),
            check_dtframe_at(&missing, "test-remote", true).unwrap_err(),
            pin_dtframe_at(&missing, "test-remote", "HEAD").unwrap_err(),
        ] {
            let msg = err.to_string();
            assert!(msg.contains("dtframe 未安装"), "{msg}");
            assert!(msg.contains("dtcode init dtframe"), "{msg}");
            assert!(!msg.contains("init dtcloud"), "{msg}");
        }
    }

    #[test]
    fn test_update_dtframe_at_pulls_and_reports_component_name() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtf");
        let local = tmp.path().join("dtframe");
        clone_at(&local, &remote);
        add_commit(&remote, "v2");

        let report = update_dtframe_at(&local, "test-remote", false).unwrap();
        assert_eq!(report.component, "dtframe");
        assert_eq!(report.status, UpdateStatus::Updated);
        let check = check_dtframe_at(&local, "test-remote", false).unwrap();
        assert_eq!(check.component, "dtframe");
        assert_eq!(check.status, UpdateStatus::UpToDate);
    }

    #[test]
    fn test_short_sha_truncates_to_seven_chars() {
        assert_eq!(short_sha("abcdef1234567890"), "abcdef1");
        assert_eq!(short_sha("abc"), "abc");
        assert_eq!(short_sha(""), "");
    }

    #[test]
    fn test_update_status_serde_roundtrip() {
        let r = UpdateStatus::Failed("boom".to_string());
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains("failed"));
        let back: UpdateStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(back, UpdateStatus::Failed("boom".to_string()));
        assert_eq!(
            serde_json::to_string(&UpdateStatus::UpToDate).unwrap(),
            "\"up_to_date\""
        );
        assert_eq!(
            serde_json::to_string(&UpdateStatus::Updated).unwrap(),
            "\"updated\""
        );
        assert_eq!(
            serde_json::to_string(&UpdateStatus::Diverged).unwrap(),
            "\"diverged\""
        );
    }

    #[test]
    fn test_meta_roundtrip_preserves_fields() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let report = UpdateReport {
            component: "dtcloud".to_string(),
            path: root.to_path_buf(),
            source: "https://example/repo.git".to_string(),
            local_before: "aaaaaaa".to_string(),
            local_after: "bbbbbbb".to_string(),
            remote_ahead: 3,
            tags: vec!["v1.0".to_string(), "stable".to_string()],
            status: UpdateStatus::Updated,
            pinned: true,
        };
        write_meta(root, &report).unwrap();
        let back = read_meta(root).unwrap();
        assert_eq!(back.component, report.component);
        assert_eq!(back.source, report.source);
        assert_eq!(back.tags, report.tags);
        assert_eq!(back.status, report.status);
        assert_eq!(back.remote_ahead, 3);
        assert!(back.pinned);
    }

    /// 老 meta 文件（没有 `remote_ahead` 字段）应能被新代码读取（`#[serde(default)]`）。
    #[test]
    fn test_concurrent_meta_writes_remain_valid_json() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let report_a = UpdateReport {
            component: "dtcloud".to_string(),
            path: root.to_path_buf(),
            source: "source-a".to_string(),
            local_before: "aaaaaaa".to_string(),
            local_after: "bbbbbbb".to_string(),
            remote_ahead: 1,
            tags: vec!["a".to_string()],
            status: UpdateStatus::Updated,
            pinned: false,
        };
        let report_b = UpdateReport {
            source: "source-b".to_string(),
            local_before: "ccccccc".to_string(),
            local_after: "ddddddd".to_string(),
            remote_ahead: 2,
            tags: vec!["b".to_string()],
            status: UpdateStatus::UpToDate,
            ..report_a.clone()
        };

        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..8 {
                    write_meta(root, &report_a).unwrap();
                }
            });
            scope.spawn(|| {
                for _ in 0..8 {
                    write_meta(root, &report_b).unwrap();
                }
            });
        });

        for _ in 0..2 {
            let data = std::fs::read_to_string(meta_path_for(root)).unwrap();
            serde_json::from_str::<serde_json::Value>(&data).unwrap();
            assert!(read_meta(root).is_some());
        }
    }

    #[test]
    fn test_concurrent_pin_lock_writes_remain_valid_json() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local_a = tmp.path().join("dtcloud-a");
        let local_b = tmp.path().join("dtcloud-b");
        clone_at(&local_a, &remote);
        clone_at(&local_b, &remote);
        let head = read_head(&local_a);

        let results = std::thread::scope(|scope| {
            let first =
                scope.spawn(|| pin_at_impl(&local_a, "dtcloud", "test-remote", &head, tmp.path()));
            let second =
                scope.spawn(|| pin_at_impl(&local_b, "dtcloud", "test-remote", &head, tmp.path()));
            [first.join().unwrap(), second.join().unwrap()]
        });
        assert!(results.iter().all(|result| result.is_ok()));

        let lock_path = tmp.path().join(".dtcloud.lock");
        for _ in 0..2 {
            let data = std::fs::read_to_string(&lock_path).unwrap();
            let lock: serde_json::Value = serde_json::from_str(&data).unwrap();
            assert!(lock.get("commit").is_some());
        }
    }

    #[test]
    fn test_meta_backward_compat_missing_remote_ahead() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        // 手工写一个没有 remote_ahead 字段的 JSON，模拟升级前的 meta。
        let legacy = r#"{
            "component": "dtcloud",
            "path": "/tmp/legacy",
            "source": "https://example/legacy.git",
            "local_before": "1111111",
            "local_after": "2222222",
            "tags": ["legacy"],
            "status": "updated",
            "pinned": false
        }"#;
        std::fs::write(root.join(".dtcloud-meta.json"), legacy).unwrap();
        let back = read_meta(root).unwrap();
        assert_eq!(back.component, "dtcloud");
        assert_eq!(back.remote_ahead, 0, "缺失字段应默认 0");
        assert_eq!(back.tags, vec!["legacy"]);
        assert_eq!(back.status, UpdateStatus::Updated);
    }

    #[test]
    fn test_dtcloud_code_dir() {
        let dir = dtcloud_code_dir().expect("HOME must be set in test env");
        assert!(dir.ends_with(".dtcloud-code"));
    }

    #[test]
    fn test_dtcloud_base_path() {
        let path = dtcloud_base_path();
        assert!(path.ends_with("dtcloud"));
    }

    #[test]
    fn test_company_ai_rules_path() {
        let path = company_ai_rules_path();
        assert!(path.ends_with("company-ai-rules"));
    }

    #[test]
    fn test_detect_dtcloud_no_dir() {
        // 如果 DTCloud 已经安装，这个测试跳过
        // （测试环境可能已有 DTCloud 仓库）
        if crate::dtcloud::dtcloud_base_path().join(".git").exists()
            || crate::dtcloud::dtcloud_base_path()
                .join("__manifest__.py")
                .exists()
        {
            // DTCloud 已安装，跳过此测试
            return;
        }
        assert!(!detect_dtcloud());
    }

    #[test]
    fn test_is_dtcloud_project_by_manifest() {
        let dir = std::env::temp_dir().join("__dtcloud_test_manifest");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("__manifest__.py"), "{}").ok();
        assert!(is_dtcloud_project(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_is_dtcloud_project_by_subdir_manifest() {
        let dir = std::env::temp_dir().join("__dtcloud_test_subdir");
        let addon = dir.join("my_addon");
        let _ = std::fs::create_dir_all(&addon);
        std::fs::write(addon.join("__manifest__.py"), "{}").ok();
        assert!(is_dtcloud_project(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_is_dtcloud_project_not() {
        let dir = std::env::temp_dir().join("__dtcloud_test_not");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("README.md"), "# Not a DTCloud project").ok();
        assert!(!is_dtcloud_project(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_generate_dtcloud_agents_md_contains_key_sections() {
        let content = generate_dtcloud_agents_md();
        assert!(content.contains("DTCloud 项目约定"));
        assert!(content.contains("技术栈"));
        assert!(content.contains("Python 3"));
        assert!(content.contains("PostgreSQL"));
        assert!(content.contains("常用命令"));
        assert!(content.contains("代码风格"));
        assert!(content.contains("受保护文件"));
        assert!(content.contains("__manifest__.py"));
    }

    #[test]
    fn test_trim_to_first_section() {
        let content = "header line\nmore header\n## Section 2\ncontent";
        let result = trim_to_first_section(content);
        assert_eq!(result, "header line\nmore header");
    }

    #[test]
    fn test_trim_to_first_section_no_section() {
        let content = "just some text\nwith multiple lines";
        let result = trim_to_first_section(content);
        assert_eq!(result, content);
    }
}
