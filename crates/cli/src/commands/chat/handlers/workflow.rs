use super::*;

pub(super) async fn handle_clear(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    match ctx.state.fg_agent().await {
        Ok(agent) => {
            agent.lock().await.clear_session();
            eprintln!("\x1b[36m对话已清除。\x1b[0m");
        }
        Err(e) => eprintln!("\x1b[31m清除失败: {e}\x1b[0m"),
    }
    SlashCommandResult::Continue
}

pub(super) async fn foreground_workflow(
    ctx: &SlashCtx<'_>,
) -> std::result::Result<Option<std::sync::Arc<dtcloud_code_core::git_workflow::GitWorkflow>>, String>
{
    let agent = ctx.state.fg_agent().await.map_err(|e| e.to_string())?;
    let workflow = agent.lock().await.git_workflow.clone();
    Ok(workflow)
}

pub(super) async fn handle_undo(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    let workflow = match foreground_workflow(ctx).await {
        Ok(workflow) => workflow,
        Err(e) => {
            eprintln!("\x1b[31m{e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let result = match workflow {
        Some(workflow) => tokio::task::spawn_blocking(move || workflow.undo())
            .await
            .ok()
            .flatten(),
        None => None,
    };
    match result {
        Some(message) => eprintln!("\x1b[36m{message}\x1b[0m"),
        None => eprintln!("\x1b[33m没有可撤销的提交（已到仓库根）。\x1b[0m"),
    }
    SlashCommandResult::Continue
}

pub(super) async fn handle_diff(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    let workflow = match foreground_workflow(ctx).await {
        Ok(workflow) => workflow,
        Err(e) => {
            eprintln!("\x1b[31m{e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let diff = match workflow {
        Some(workflow) => tokio::task::spawn_blocking(move || workflow.diff())
            .await
            .unwrap_or_default(),
        None => String::new(),
    };
    if diff.trim().is_empty() {
        eprintln!("\x1b[33m工作区与 HEAD 一致（无未提交差异）。\x1b[0m");
    } else {
        eprintln!("{diff}");
    }
    SlashCommandResult::Continue
}

/// `/checkpoint [new <摘要>|list|restore <id>]`：任务级恢复点。
///
/// 依赖 git_workflow 的自动提交：checkpoint 只打轻量 tag + 记元数据，
/// restore 即 `git reset --hard <tag>`（跨多步回滚；`/undo` 只回一步）。
pub(super) async fn handle_checkpoint(_ctx: &SlashCtx<'_>, args: &str) -> SlashCommandResult {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => {
            eprintln!("\x1b[31m无法获取当前目录：{e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let args = args.trim();
    let cwd2 = cwd.clone();
    if args.is_empty() || args == "list" {
        let entries = tokio::task::spawn_blocking(move || {
            dtcloud_code_core::checkpoint::list_checkpoints(&cwd2)
        })
        .await
        .unwrap_or_default();
        if entries.is_empty() {
            eprintln!(
                "\x1b[33m没有恢复点。用法：/checkpoint new <摘要>、/checkpoint restore <id>\x1b[0m"
            );
        } else {
            eprintln!("\x1b[36m恢复点（新→旧）：\x1b[0m");
            for (i, e) in entries.iter().enumerate() {
                eprintln!(
                    "  {}. [{:?}] {} @ {}\x1b[2m {}\x1b[0m",
                    i + 1,
                    e.id,
                    e.ts,
                    e.head,
                    e.summary
                );
            }
            eprintln!("\x1b[2m恢复：/checkpoint restore <id>（丢弃该点之后的提交）\x1b[0m");
        }
        return SlashCommandResult::Continue;
    }
    if let Some(rest) = args.strip_prefix("restore ") {
        let id = rest.trim().to_string();
        let cwd2 = cwd.clone();
        match tokio::task::spawn_blocking(move || {
            dtcloud_code_core::checkpoint::restore_checkpoint(&cwd2, &id)
        })
        .await
        {
            Ok(Ok(entry)) => eprintln!(
                "\x1b[36m已回滚到恢复点 {}（{}）——之后的所有提交已丢弃。\x1b[0m",
                entry.id, entry.summary
            ),
            Ok(Err(e)) => eprintln!("\x1b[31m{e}\x1b[0m"),
            Err(_) => eprintln!("\x1b[31m回滚任务异常终止。\x1b[0m"),
        }
        return SlashCommandResult::Continue;
    }
    // 其余参数视为"新建恢复点"的摘要（兼容 `new ` 前缀）。
    let summary = args.strip_prefix("new ").unwrap_or(args).to_string();
    let cwd2 = cwd.clone();
    match tokio::task::spawn_blocking(move || {
        dtcloud_code_core::checkpoint::create_checkpoint(&cwd2, &summary)
    })
    .await
    {
        Ok(Ok(entry)) => eprintln!(
            "\x1b[36m已创建恢复点 {}：{}（当前 HEAD {}）\x1b[0m",
            entry.id, entry.summary, entry.head
        ),
        Ok(Err(e)) => eprintln!("\x1b[31m{e}\x1b[0m"),
        Err(_) => eprintln!("\x1b[31m创建恢复点任务异常终止。\x1b[0m"),
    }
    SlashCommandResult::Continue
}

pub(super) async fn handle_changes(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    let workflow = match foreground_workflow(ctx).await {
        Ok(workflow) => workflow,
        Err(e) => {
            eprintln!("\x1b[31m{e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let log = match workflow {
        Some(workflow) => tokio::task::spawn_blocking(move || workflow.log(10))
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    if log.is_empty() {
        eprintln!("\x1b[33m暂无自动提交历史。\x1b[0m");
    } else {
        eprintln!("\x1b[1m最近自动提交:\x1b[0m");
        for entry in &log {
            eprintln!("  \x1b[33m{}\x1b[0m {}", entry.sha, entry.subject);
        }
    }
    SlashCommandResult::Continue
}

pub(super) async fn handle_discard(path: &str, ctx: &SlashCtx<'_>) -> SlashCommandResult {
    let workflow = match foreground_workflow(ctx).await {
        Ok(workflow) => workflow,
        Err(e) => {
            eprintln!("\x1b[31m{e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    if path.is_empty() {
        let list = match workflow {
            Some(workflow) => tokio::task::spawn_blocking(move || workflow.changed_files())
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        if list.is_empty() {
            eprintln!("\x1b[33m工作区与 HEAD 一致（无文件可 discard）。\x1b[0m");
        } else {
            eprintln!("\x1b[1m当前与 HEAD 有差异的文件:\x1b[0m");
            for path in &list {
                eprintln!("  \x1b[36m{path}\x1b[0m");
            }
            eprintln!("\x1b[90m用法: /discard <path> 回滚单文件到 HEAD\x1b[0m");
        }
        return SlashCommandResult::Continue;
    }
    let path = std::path::PathBuf::from(path);
    match workflow {
        Some(workflow) => {
            let result = tokio::task::spawn_blocking(move || workflow.discard_file(&path))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            match result {
                Ok(message) => eprintln!("\x1b[36m{message}\x1b[0m"),
                Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
            }
        }
        None => eprintln!("\x1b[31mgit workflow 未配置。\x1b[0m"),
    }
    SlashCommandResult::Continue
}

pub(super) async fn handle_cost(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    let agent = match ctx.state.fg_agent().await {
        Ok(agent) => agent,
        Err(e) => {
            eprintln!("\x1b[31m{e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let agent = agent.lock().await;
    let (prompt, completion) = agent.token_usage();
    let total = prompt + completion;
    eprintln!("\x1b[1;36m累计 Token 使用:\x1b[0m");
    eprintln!("  输入 (prompt):     \x1b[33m{prompt}\x1b[0m");
    eprintln!("  输出 (completion): \x1b[33m{completion}\x1b[0m");
    eprintln!("  总计:              \x1b[1;33m{total}\x1b[0m");
    SlashCommandResult::Continue
}

pub(super) async fn current_model(ctx: &SlashCtx<'_>) -> String {
    match ctx.state.fg_agent().await {
        Ok(agent) => {
            let agent = agent.lock().await;
            agent.provider().model().to_string()
        }
        Err(_) => String::new(),
    }
}

pub(super) async fn handle_usage(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    let current_model = current_model(ctx).await;
    let config = ctx.state.config.quota.clone();
    // Resolve the dtcloud data dir via the shared helper used by all the other
    // HOME-dependent sites (session_store / memory / dtcloud_code_dir). The
    // helper emits a single `tracing::warn!` when `$HOME` is unset — exactly
    // the warning `setup_provider_and_registry` already produces, so the two
    // paths now surface the same diagnostic. `/usage` then refuses to read
    // (no path to read from), while `setup_provider_and_registry` falls back
    // to `/dev/null` so quota tracking is silently disabled instead of
    // hard-failing the agent.
    let data_dir = match dtcloud_code_core::util::dtcloud_data_dir() {
        Some(dir) => dir,
        None => {
            eprintln!("\x1b[33m$HOME 未设置或为空，无法定位 usage.jsonl。\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let log_path = data_dir.join("usage.jsonl");
    let log = dtcloud_code_core::quota_log::UsageLog::open(log_path);
    if config.models.is_empty() {
        eprintln!("\x1b[33m未在 dtcloud-code.toml 配置 [quota.*]。\x1b[0m");
        eprintln!("  示例:");
        eprintln!("    [quota.claude-3-5-sonnet]");
        eprintln!("    window = \"rolling\"");
        eprintln!("    window_hours = 5");
        eprintln!("    tokens_per_window = 200_000");
        eprintln!("    weekly_tokens = 750_000");
        return SlashCommandResult::Continue;
    }
    let entries = match log.read_all() {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("\x1b[31m读取 usage.jsonl 失败: {e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let now = chrono::Utc::now();
    eprintln!("\x1b[1;36mToken 额度（UTC 窗口）:\x1b[0m");
    let mut sorted: Vec<(&String, &dtcloud_code_config::quota::ModelQuota)> =
        config.models.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    for (model, quota) in sorted {
        print_usage_model(ctx, &entries, model, quota, &current_model, now).await;
    }
    SlashCommandResult::Continue
}

/// 阶段 47：`/status` —— 运行时能力体系面板。
///
/// 展示：开关状态（路由/降级/校准）、当前模型、候选池（能力卡摘要）、
/// 本会话统计（rounds/tokens/降级计数）、熔断状态。
/// 让用户随时查看能力体系的运行时状态，不用退出 REPL 跑 `dtcode doctor`。
pub(super) async fn handle_status(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    let config = ctx.state.config.clone();
    let current_model = current_model(ctx).await;

    eprintln!("\x1b[1;36m🧠 能力体系状态\x1b[0m");
    eprintln!("\x1b[2m──────────────────────────────────────\x1b[0m");

    // 1. 开关状态
    let router_on = config.capabilities.router_enabled;
    let fallback_on = config.fallback.enabled;
    let calibration_on = config.capabilities.calibration_enabled;
    eprintln!(
        "路由: {}  降级: {}  校准: {}",
        if router_on { "✅开" } else { "❌关" },
        if fallback_on { "✅开" } else { "❌关" },
        if calibration_on { "✅开" } else { "❌关" },
    );
    eprintln!("当前模型: \x1b[1m{current_model}\x1b[0m");

    // 2. 候选池（能力卡摘要）
    eprintln!("\x1b[2m──────────────────────────────────────\x1b[0m");
    eprintln!("候选池（能力漏斗）:");
    for p in &config.providers {
        match dtcloud_code_core::capabilities::preset_capabilities(&p.model) {
            Some(c) => {
                let strengths: Vec<String> = c.strengths.iter().map(|s| s.to_string()).collect();
                eprintln!(
                    "  {:<18} {:<6} vision={} tool={} ctx={}K  cost={}  [{}]",
                    p.name,
                    c.max_tier,
                    if c.hard.vision { "✓" } else { "—" },
                    if c.hard.tool_use { "✓" } else { "—" },
                    c.context_window / 1000,
                    c.cost_tier,
                    strengths.join(","),
                );
            }
            None => {
                eprintln!(
                    "  {:<18} \x1b[33m（无 preset 能力卡，漏斗退化默认）\x1b[0m",
                    p.name
                );
            }
        }
    }

    // 3. 本会话统计 + 降级计数
    eprintln!("\x1b[2m──────────────────────────────────────\x1b[0m");
    match ctx.state.fg_agent().await {
        Ok(agent) => {
            let agent = agent.lock().await;
            let (rounds, tool_calls, prompt_tokens, completion_tokens, _cached) =
                agent.session_stats();
            let failover_count = agent.provider().failed_over_count();
            eprintln!("本会话统计:");
            eprintln!(
                "  turns/rounds: {rounds}  工具调用: {tool_calls}  token: {}",
                prompt_tokens + completion_tokens
            );
            eprintln!("  降级计数: {failover_count} 次");
        }
        Err(_) => {
            eprintln!("\x1b[33m（无法访问当前会话 agent）\x1b[0m");
        }
    }

    SlashCommandResult::Continue
}

pub(super) async fn print_usage_model(
    ctx: &SlashCtx<'_>,
    entries: &[dtcloud_code_core::quota_log::UsageEntry],
    model: &str,
    quota: &dtcloud_code_config::quota::ModelQuota,
    current_model: &str,
    now: chrono::DateTime<chrono::Utc>,
) {
    let (used_window, used_week, max_window, max_week) =
        dtcloud_code_core::quota_log::UsageLog::aggregate_from(entries, model, quota, now);
    let label = if model == current_model {
        format!("\x1b[1;36m{model}\x1b[0m  \x1b[36m(current)\x1b[0m")
    } else {
        model.to_string()
    };
    eprintln!("  {label}");
    let window_label = format!(
        "窗口（{}）",
        match quota.window {
            dtcloud_code_config::quota::WindowType::Rolling => {
                format!("滚动 {}h", quota.window_hours)
            }
            dtcloud_code_config::quota::WindowType::NaturalHour => "自然小时".to_string(),
            dtcloud_code_config::quota::WindowType::NaturalWeek => "自然周".to_string(),
        }
    );
    print_window(&window_label, used_window, max_window);
    if max_week > 0 {
        print_window("周", used_week, max_week);
    }
    if model == current_model {
        if let Ok(agent) = ctx.state.fg_agent().await {
            let (prompt, completion) = {
                let agent = agent.lock().await;
                agent.token_usage()
            };
            eprintln!("    本会话:   prompt {prompt} + completion {completion}");
        }
    }
    eprintln!();
}
pub(super) fn print_window(label: &str, used: u64, max: u64) {
    let rem = max.saturating_sub(used);
    let pct = if max > 0 {
        (rem as f64) / (max as f64) * 100.0
    } else {
        100.0
    };
    let bar_len = 12;
    let filled = if max > 0 {
        (bar_len as f64) * (1.0 - pct / 100.0)
    } else {
        0.0
    } as usize;
    let bar: String = "█".repeat(filled) + &"░".repeat(bar_len - filled);
    let low = pct < 20.0;
    let color = if low { "\x1b[33m" } else { "\x1b[32m" };
    let warn = if low { " ⚠" } else { "" };
    eprintln!("    {label}: {color}{bar}\x1b[0m  {used} / {max}  (剩 {pct:.1}%{warn})",);
}
