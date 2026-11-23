//! `dtcode update` subcommand: managed DTCloud / company-ai-rules / dtframe version lifecycle.

use std::path::Path;

use dtcloud_code_core::dtcloud::{
    check_company_ai_rules_update, check_dtcloud_update, check_dtframe_update,
    pin_company_ai_rules, pin_dtcloud, pin_dtframe, update_company_ai_rules, update_dtcloud,
    update_dtframe, UpdateError, UpdateReport,
};

pub async fn run(
    component: Option<&str>,
    check_only: bool,
    strict: bool,
    pin: Option<&str>,
    project_root: Option<&Path>,
) -> anyhow::Result<()> {
    let targets: Vec<&str> = match component {
        Some(c) => vec![c],
        None => vec!["dtcloud", "company-ai-rules"],
    };

    let mut all_ok = true;
    for c in &targets {
        // 匹配顺序：pin 优先（`Some(sha)`），其次 check_only 与 update。
        // 这样 `--check --pin X` 走 pin；想「只 check」→ 不带 `--pin`。
        // dtcloud 同步模块内部是 git 子进程链 + 同步 I/O（AGENTS.md：异步
        // 路径不得直接执行阻塞调用），统一经 run_blocking 移到阻塞线程——
        // 与 commands/mod.rs 对 build_dtcloud_context 的处理同一约定。
        let result: anyhow::Result<UpdateReport> = match (*c, check_only, &pin) {
            ("dtcloud", _, Some(sha)) => {
                let sha = sha.to_string();
                let root = project_root.map(Path::to_path_buf);
                run_blocking(move || pin_dtcloud(&sha, root.as_deref())).await
            }
            ("dtcloud", true, None) => run_blocking(move || check_dtcloud_update(strict)).await,
            ("dtcloud", false, None) => run_blocking(move || update_dtcloud(strict)).await,
            ("company-ai-rules", _, Some(sha)) => {
                let sha = sha.to_string();
                let root = project_root.map(Path::to_path_buf);
                run_blocking(move || pin_company_ai_rules(&sha, root.as_deref())).await
            }
            ("company-ai-rules", true, None) => {
                run_blocking(move || check_company_ai_rules_update(strict)).await
            }
            ("company-ai-rules", false, None) => {
                run_blocking(move || update_company_ai_rules(strict)).await
            }
            // dtframe 的参考源码不随默认目标更新：没装 dt_frame 的机器不该看到报错。
            ("dtframe", _, Some(sha)) => {
                let sha = sha.to_string();
                let root = project_root.map(Path::to_path_buf);
                run_blocking(move || pin_dtframe(&sha, root.as_deref())).await
            }
            ("dtframe", true, None) => run_blocking(move || check_dtframe_update(strict)).await,
            ("dtframe", false, None) => run_blocking(move || update_dtframe(strict)).await,
            (other, _, _) => {
                eprintln!("⚠ 未知组件: {other}（仅支持 dtcloud / company-ai-rules / dtframe）");
                all_ok = false;
                continue;
            }
        };
        match result {
            Ok(r) => print_report(&r),
            Err(e) => {
                match e.downcast_ref::<UpdateError>() {
                    Some(UpdateError::Diverged { .. }) => {
                        eprintln!("❌ {c}: {e}");
                        eprintln!("   提示: 本地与远端已分叉。先 commit 你的本地改动，或 `git pull` 解决冲突后，再重试 `dtcode update`。");
                    }
                    _ => {
                        eprintln!("❌ {c}: {e}");
                    }
                }
                all_ok = false;
            }
        }
    }
    if strict && !all_ok {
        std::process::exit(2);
    }
    Ok(())
}

/// 把同步的 dtcloud 子命令调用移到阻塞线程执行。
/// Join 失败（panic/取消）与业务错误统一折叠为 anyhow。
async fn run_blocking<F>(f: F) -> anyhow::Result<UpdateReport>
where
    F: FnOnce() -> Result<UpdateReport, UpdateError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| anyhow::anyhow!("background task join failed: {e}"))?
        .map_err(|e| anyhow::anyhow!("{e}"))
}

fn print_report(r: &UpdateReport) {
    let before = if r.local_before.is_empty() || r.local_before == "unknown" {
        "fresh".to_string()
    } else {
        r.local_before.clone()
    };
    // check 路径 `local_after` 留空（spec：不写代表「本地无变化」），显示时回退到 `local_before`。
    let after = if r.local_after.is_empty() {
        before.clone()
    } else {
        r.local_after.clone()
    };
    eprintln!(
        "📦 {}: {} → {} ({}{})",
        r.component,
        before,
        after,
        match r.status {
            dtcloud_code_core::dtcloud::UpdateStatus::UpToDate => "up-to-date",
            dtcloud_code_core::dtcloud::UpdateStatus::Updated => "updated",
            dtcloud_code_core::dtcloud::UpdateStatus::Diverged => "diverged",
            dtcloud_code_core::dtcloud::UpdateStatus::Failed(_) => "failed",
        },
        if r.remote_ahead > 0 {
            format!(", remote_ahead={}", r.remote_ahead)
        } else {
            String::new()
        },
    );
    if !r.tags.is_empty() {
        eprintln!("   tags: {}", r.tags.join(", "));
    }
    if r.pinned {
        eprintln!("   📌 pinned (.dtcloud.lock written)");
    }
}
