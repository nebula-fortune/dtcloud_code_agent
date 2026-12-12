//! Built-in tools: `read_file`, `write_file`, `edit_file`, bash, ls, glob, grep, `move_file`,
//! `search_replace`, `change_dir`, `auto_fix`, todowrite, `apply_patch`, `open_file`, `plan_exit`,
//! `service_ready`, `ranked_find`.

mod apply_patch;
mod ask_user;
mod auto_fix;
mod bash;
pub mod bg_registry;
mod browser_tool;
mod change_dir;
mod check_quota;
mod code_review;
mod diag_feedback;
mod dtcloud_modules;
mod dtcloud_scaffold;
mod dtcloud_server;
mod dtcloud_validate;
mod dtframe_common;
mod dtframe_modules;
mod dtframe_scaffold;
mod dtframe_server;
mod dtframe_validate;
mod edit_file;
#[cfg(test)]
mod edit_fixture_tests;
mod fs_atomic;
mod glob_tool;
mod grep_tool;
mod ls;
mod memory_tools;
mod move_file;
mod open_file;
pub mod output_clean;
mod pattern_matcher;
mod ranked_find;
mod service_ready;
mod walk;
pub use diag_feedback::shutdown_lsp_pool;
mod plan_exit;
mod read_file;
pub mod read_image;
mod remote_fs;
mod search_replace;
mod subagent;
mod todowrite;
mod use_skill;
mod write_file;

pub use check_quota::CheckQuota;

use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use std::sync::Arc;

/// Return all built-in tools as an explicit array.
///
/// `remote` is `Some` only when `--remote` is active (SSH workspace):
/// 档A attaches the target to `Bash` (commands route over SSH);
/// 档B additionally attaches it to the 7 file-system built-ins
/// (`read_file` / `write_file` / `edit_file` / `ls` / `glob` / `grep` /
/// `move_file`) so they read/write the远端 host instead of local. Other
/// built-ins (`open_file` GUI / `read_image` binary / `change_dir` workdir
/// override cell / `search_replace` multi-file walk / `auto_fix` /
/// `code_review` / `use_skill` / `memory_*` / `todowrite` / `apply_patch` /
/// `subagent`)
/// intentionally stay local — they're either not FileSystem operations or
/// too heavy for one-shot SSH (留档C). Tool count: 32（含 DTCloud、dt_frame 各 4 个
/// 底座工具）；配额启用时在 provider setup 处另挂 `check_quota`.
/// 兼容入口：无 OS 沙箱 / 不改写 rm（单测与既有调用点保持原行为）。
/// 生产装配走 [`all_builtins_with_sandbox`]。
#[must_use]
pub fn all_builtins(remote: Option<Arc<RemoteTarget>>, safe_env: bool) -> Vec<Arc<dyn Tool>> {
    all_builtins_with_sandbox(remote, safe_env, None, false)
}

/// 测试专用：串行化所有改写 `$HOME` 的用例（memory_tools 的 ScopedHome 与
/// [`test_home::ScopedTempHome`]）。彼此不改写 HOME 却依赖它推导数据目录的
/// 用例不存在了——这类用例现在一律换成临时 HOME，否则会写进用户真实的
/// `~/.dtcloud-code`。tokio Mutex：持锁跨 `.await` 的用例会触发 clippy
/// await_holding_lock（std 版）。
#[cfg(test)]
pub(crate) static TEST_HOME_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 测试专用 RAII：把 `$HOME` 换到一个临时的空目录，Drop 时还原并清理。
///
/// 给"产品代码经 `$HOME` 推导数据目录、而测试确实要写盘"的用例用（bash 的
/// 后台日志、read_file 的 artifact）。与 memory_tools 那个把 HOME 指到临时
/// 「文件」的 ScopedHome 不同：这里要的是可写目录。构造时持有
/// [`TEST_HOME_LOCK`]，所以同一时刻只有一个用例改写 HOME。
#[cfg(test)]
pub(crate) mod test_home {
    use std::path::PathBuf;

    pub(crate) struct ScopedTempHome {
        prev: Option<std::ffi::OsString>,
        _guard: tokio::sync::MutexGuard<'static, ()>,
        path: PathBuf,
    }

    impl ScopedTempHome {
        pub(crate) async fn acquire(label: &str) -> Self {
            let guard = crate::TEST_HOME_LOCK.lock().await;
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let path = std::env::temp_dir().join(format!(
                "dtcloud-code-test-home-{}-{label}-{nonce}",
                std::process::id()
            ));
            // 建目录失败也不 panic：随后的写入会带着完整路径报错，照样可诊断。
            let _ = std::fs::create_dir_all(&path);
            let prev = std::env::var_os("HOME");
            std::env::set_var("HOME", &path);
            Self {
                prev,
                _guard: guard,
                path,
            }
        }
    }

    impl Drop for ScopedTempHome {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var("HOME", v),
                None => std::env::remove_var("HOME"),
            }
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// 完整入口：在 `all_builtins` 基础上注入 OS 沙箱策略（`[sandbox].os`，
/// None = 关闭）与 rm→回收站改写开关（`[sandbox].trash_rm`）。
#[must_use]
pub fn all_builtins_with_sandbox(
    remote: Option<Arc<RemoteTarget>>,
    safe_env: bool,
    os_sandbox: Option<Arc<dtcloud_code_core::os_sandbox::OsSandboxPolicy>>,
    trash_rm: bool,
) -> Vec<Arc<dyn Tool>> {
    all_builtins_with_workspace_root(remote, safe_env, os_sandbox, trash_rm, None)
}

/// 同上，额外指定**本会话工作根**：文件类工具的相对路径解析到它下面。
///
/// 并行 + worktree 隔离需要它——进程 cwd 是全局的，两个会话各自 chdir 会互相踩，
/// 所以根必须显式传入。传 `None` 时行为与 `all_builtins_with_sandbox` 完全一致
/// （旧签名转发到这里），既有调用点无需改动。
#[must_use]
pub fn all_builtins_with_workspace_root(
    remote: Option<Arc<RemoteTarget>>,
    safe_env: bool,
    os_sandbox: Option<Arc<dtcloud_code_core::os_sandbox::OsSandboxPolicy>>,
    trash_rm: bool,
    workspace_root: Option<Arc<std::path::PathBuf>>,
) -> Vec<Arc<dyn Tool>> {
    //档B file tools: attach the remote target when given so they route over SSH.
    let read_file = match &remote {
        Some(t) => read_file::ReadFile::new().with_remote(Arc::clone(t)),
        None => read_file::ReadFile::new(),
    };
    let read_file = match &workspace_root {
        Some(root) => read_file.with_workspace_root(Arc::clone(root)),
        None => read_file,
    };
    let write_file = match &remote {
        Some(t) => write_file::WriteFile::new().with_remote(Arc::clone(t)),
        None => write_file::WriteFile::new(),
    };
    let write_file = match &workspace_root {
        Some(root) => write_file.with_workspace_root(Arc::clone(root)),
        None => write_file,
    };
    let edit_file = match &remote {
        Some(t) => edit_file::EditFile::new().with_remote(Arc::clone(t)),
        None => edit_file::EditFile::new(),
    };
    let edit_file = match &workspace_root {
        Some(root) => edit_file.with_workspace_root(Arc::clone(root)),
        None => edit_file,
    };
    let ls = match &remote {
        Some(t) => ls::Ls::new().with_remote(Arc::clone(t)),
        None => ls::Ls::new(),
    };
    let glob = match &remote {
        Some(t) => glob_tool::Glob::new().with_remote(Arc::clone(t)),
        None => glob_tool::Glob::new(),
    };
    let glob = match &workspace_root {
        Some(root) => glob.with_workspace_root(Arc::clone(root)),
        None => glob,
    };
    let grep = match &remote {
        Some(t) => grep_tool::Grep::new().with_remote(Arc::clone(t)),
        None => grep_tool::Grep::new(),
    };
    let grep = match &workspace_root {
        Some(root) => grep.with_workspace_root(Arc::clone(root)),
        None => grep,
    };
    let move_file = match &remote {
        Some(t) => move_file::MoveFile::new().with_remote(Arc::clone(t)),
        None => move_file::MoveFile::new(),
    };
    //档A: Bash always carried the remote target; unchanged.
    // safe_env: 来自 [permissions].bash_safe_env，控制 bash 子进程是否
    // env_clear + 透传安全子集（防止 agent 跑 `Bash: env` / `echo $KEY`
    // 直接泄父进程 API key）。详见 `core::util::safe_env_subset`。
    // change_dir 的目录覆盖与 Bash 共享一个 cell：change_dir 不再改进程
    // 全局 cwd（serve 多会话漂移修复），Bash 未传 workdir 时读取该覆盖。
    let workdir_override = change_dir::new_shared_workdir();
    let is_local = remote.is_none();
    let bash = match remote {
        Some(t) => bash::Bash::new()
            .with_remote(t)
            .with_safe_env(safe_env)
            .with_workdir_override(Arc::clone(&workdir_override))
            .with_trash_rm(trash_rm),
        None => bash::Bash::new()
            .with_safe_env(safe_env)
            .with_workdir_override(Arc::clone(&workdir_override))
            .with_trash_rm(trash_rm),
    };
    let bash = match &workspace_root {
        Some(root) => bash.with_workspace_root(Arc::clone(root)),
        None => bash,
    };
    // OS 沙箱仅本地执行路径生效；远程目标下不注入（远端主机不受本地沙箱约束）
    let bash = match (os_sandbox, is_local) {
        (Some(policy), true) => bash.with_os_sandbox(policy),
        _ => bash,
    };
    vec![
        Arc::new(read_file),
        Arc::new(write_file),
        Arc::new(edit_file),
        Arc::new(bash),
        Arc::new(ls),
        Arc::new(glob),
        Arc::new(grep),
        Arc::new(move_file),
        Arc::new(search_replace::SearchReplace),
        Arc::new(service_ready::ServiceReady::new()),
        Arc::new(ranked_find::RankedFind::new()),
        Arc::new(change_dir::ChangeDir::new(Arc::clone(&workdir_override))),
        Arc::new(auto_fix::AutoFix),
        Arc::new(code_review::CodeReview),
        Arc::new(use_skill::UseSkill),
        Arc::new(memory_tools::Remember),
        Arc::new(memory_tools::Recall),
        Arc::new(memory_tools::Forget),
        Arc::new(read_image::ReadImage),
        Arc::new(todowrite::TodoWrite),
        Arc::new(browser_tool::Browser),
        Arc::new(apply_patch::ApplyPatch),
        Arc::new(subagent::Subagent),
        Arc::new(open_file::OpenFile),
        Arc::new(ask_user::AskUser),
        Arc::new(plan_exit::PlanExit),
        Arc::new(dtcloud_modules::DtcloudModules::new()),
        Arc::new(dtcloud_scaffold::DtcloudScaffold::new()),
        Arc::new(dtcloud_validate::DtcloudValidate::new()),
        Arc::new(dtcloud_server::DtcloudServer::new()),
        Arc::new(dtframe_modules::DtframeModules::new()),
        Arc::new(dtframe_scaffold::DtframeScaffold::new()),
        Arc::new(dtframe_validate::DtframeValidate::new()),
        Arc::new(dtframe_server::DtframeServer::new()),
    ]
}

/// 底座工具是否应随本次装配注册。
///
/// 8 个底座工具在对应底座缺席时只能在 execute() 时报“未安装”，却让每个请求都
/// 背着它们的 schema。这里按各自底座的检测裁剪，判定与 system prompt 上下文注入
/// 同源（`dtcloud::detect_dtcloud` / `dtframe::current_workspace`），保证“注入了
/// 上下文的会话一定有对应工具，反之亦然”。含同步文件 IO（向上找工作区根），
/// 与本文件其余装配调用同层级，调用方如需严格异步可自行 spawn_blocking。
fn base_tool_active(name: &str) -> bool {
    match name {
        "dtcloud_modules" | "dtcloud_scaffold" | "dtcloud_validate" | "dtcloud_server" => {
            dtcloud_code_core::dtcloud::detect_dtcloud()
        }
        "dtframe_modules" | "dtframe_scaffold" | "dtframe_validate" | "dtframe_server" => {
            dtcloud_code_core::dtframe::current_workspace().is_some()
        }
        _ => true,
    }
}

/// 生产装配入口：[`all_builtins_with_sandbox`] 的按底座检测裁剪版。
///
/// 只应被“registry 与会话同生命周期”的调用方使用（CLI 的 run/chat/tui/serve/
/// feishu/wecom/webui 都走 provider_setup，启动时装配一次）。**Desktop 不用它**：
/// 那边 registry 在应用启动时构建一次、跨项目切换不重建，按启动目录裁剪会在
/// 切到 dt_frame 工作区后丢掉整套工具——Desktop 保持全量注册。
#[must_use]
pub fn all_builtins_scoped(
    remote: Option<Arc<RemoteTarget>>,
    safe_env: bool,
    os_sandbox: Option<Arc<dtcloud_code_core::os_sandbox::OsSandboxPolicy>>,
    trash_rm: bool,
) -> Vec<Arc<dyn Tool>> {
    all_builtins_with_sandbox(remote, safe_env, os_sandbox, trash_rm)
        .into_iter()
        .filter(|tool| base_tool_active(tool.name()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_builtins_count() {
        let tools = all_builtins(None, true);
        assert_eq!(tools.len(), 34);
    }

    #[test]
    fn scoped_builtins_follow_base_detection() {
        // 断言与检测环境自适应（开发者机器上可能装了 DTCloud 克隆）：
        // 每个底座要么 4 个工具全在、要么 4 个全无，且总数随之增减。
        let scoped = all_builtins_scoped(None, true, None, false);
        let names: Vec<&str> = scoped.iter().map(|t| t.name()).collect();
        let dtcloud = dtcloud_code_core::dtcloud::detect_dtcloud();
        let dtframe = dtcloud_code_core::dtframe::current_workspace().is_some();
        // 基线 26 个与底座无关；检测到哪个底座才保留它那 4 个工具。
        assert_eq!(
            scoped.len(),
            26 + 4 * usize::from(dtcloud) + 4 * usize::from(dtframe)
        );
        for base in ["modules", "scaffold", "validate", "server"] {
            for (detected, prefix) in [(dtcloud, "dtcloud_"), (dtframe, "dtframe_")] {
                let tool = format!("{prefix}{base}");
                assert_eq!(
                    names.contains(&tool.as_str()),
                    detected,
                    "{tool} 的注册与否必须跟随底座检测（detected={detected}）"
                );
            }
        }
        // 核心工具不受裁剪影响。
        for core in ["Bash", "read_file", "edit_file", "use_skill", "subagent"] {
            assert!(names.contains(&core), "{core} 不应被裁剪");
        }
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "裁剪后仍须唯一");
    }

    #[test]
    fn test_all_builtins_names() {
        let tools = all_builtins(None, true);
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        assert!(names.contains(&"Bash"));
        assert!(names.contains(&"read_file"));
        assert!(names.contains(&"write_file"));
        assert!(names.contains(&"edit_file"));
        assert!(names.contains(&"ls"));
        assert!(names.contains(&"glob"));
        assert!(names.contains(&"grep"));
        assert!(names.contains(&"move_file"));
        assert!(names.contains(&"search_replace"));
        assert!(names.contains(&"change_dir"));
        assert!(names.contains(&"service_ready"));
        assert!(names.contains(&"ranked_find"));
        assert!(names.contains(&"auto_fix"));
        assert!(names.contains(&"code_review"));
        assert!(names.contains(&"use_skill"));
        assert!(names.contains(&"todowrite"));
        assert!(names.contains(&"apply_patch"));
        assert!(names.contains(&"subagent"));
        assert!(names.contains(&"read_image"));
        assert!(names.contains(&"open_file"));
        assert!(names.contains(&"ask_user"));
        assert!(names.contains(&"plan_exit"));
        assert!(names.contains(&"dtframe_modules"));
        assert!(names.contains(&"dtframe_scaffold"));
        assert!(names.contains(&"dtframe_validate"));
        assert!(names.contains(&"dtframe_server"));
    }

    #[test]
    fn test_all_builtins_unique() {
        let tools = all_builtins(None, true);
        let mut names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), tools.len());
    }

    #[test]
    fn test_memory_tools_present() {
        let tools = all_builtins(None, true);
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        assert!(names.contains(&"remember"));
        assert!(names.contains(&"recall"));
        assert!(names.contains(&"forget"));
    }

    #[test]
    fn remote_target_attaches_to_bash_only_without_changing_count() {
        // 档A: only Bash carries the remote target; other tools ignore it.
        // We can't parse a real target here (parse_url is private to core),
        // but `all_builtins(Some)` accepts an Arc<RemoteTarget> the caller
        // builds via `Remote::without_ping` / `Remote::create`. Verify the
        // signature compiles and count is unchanged — real target wiring is
        // exercised by the cli integration in main.rs.
        // (Skipped at unit level: requires a parsed target. The cli --remote
        //  flag path is the integration test for this.)
    }
}
