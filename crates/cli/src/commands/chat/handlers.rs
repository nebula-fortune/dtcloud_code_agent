pub enum SlashCommandResult {
    Continue,
    Quit,
}

enum Slash {
    Quit,
    Help,
    Clear,
    Image(String),
    Plugin(String),
    Skill(String),
    Bg(String),
    Undo,
    Diff,
    Changes,
    Discard(String),
    Cost,
    Usage,
    Status,
    Context,
    Distill(String),
    Compact,
    Sessions,
    Resume(String),
    Loop(String),
    App,
    Empty,
    Unknown(String),
}

struct SlashCtx<'a> {
    bg_manager: &'a mut dtcloud_code_core::bg_session::BgManager,
    state: &'a super::ReplState,
    bg_tx: &'a tokio::sync::mpsc::UnboundedSender<(usize, dtcloud_code_core::bg_session::BgStatus)>,
}

fn command_args(input: &str, command: &str) -> String {
    input.strip_prefix(command).unwrap_or("").trim().to_string()
}

fn parse_slash(input: &str) -> Option<Slash> {
    let slash = match input {
        "/quit" | "/exit" | "/q" => Slash::Quit,
        "/help" | "/h" => Slash::Help,
        "/clear" => Slash::Clear,
        s if s.starts_with("/image") => Slash::Image(command_args(s, "/image")),
        s if s.starts_with("/plugin") => Slash::Plugin(command_args(s, "/plugin")),
        s if s == "/skill" || s.starts_with("/skill ") => Slash::Skill(command_args(s, "/skill")),
        s if s.starts_with("/bg") => Slash::Bg(command_args(s, "/bg")),
        "/undo" => Slash::Undo,
        "/diff" => Slash::Diff,
        "/changes" => Slash::Changes,
        s if s == "/discard" || s.starts_with("/discard ") => {
            Slash::Discard(command_args(s, "/discard"))
        }
        "/cost" => Slash::Cost,
        "/usage" => Slash::Usage,
        "/status" => Slash::Status,
        "/context" => Slash::Context,
        s if s == "/distill" || s.starts_with("/distill ") => {
            Slash::Distill(command_args(s, "/distill"))
        }
        "/compact" => Slash::Compact,
        "/sessions" => Slash::Sessions,
        s if s.starts_with("/resume ") => Slash::Resume(command_args(s, "/resume")),
        s if s == "/loop" || s.starts_with("/loop ") => Slash::Loop(command_args(s, "/loop")),
        "/app" => Slash::App,
        "/" | "" => Slash::Empty,
        s if s.starts_with('/') => Slash::Unknown(s.to_string()),
        _ => return None,
    };
    Some(slash)
}

pub async fn handle_slash_command(
    input: &str,
    bg_manager: &mut dtcloud_code_core::bg_session::BgManager,
    state: &std::sync::Arc<super::ReplState>,
    bg_tx: &tokio::sync::mpsc::UnboundedSender<(usize, dtcloud_code_core::bg_session::BgStatus)>,
) -> SlashCommandResult {
    let slash = match parse_slash(input) {
        Some(slash) => slash,
        None => return SlashCommandResult::Continue,
    };
    let mut ctx = SlashCtx {
        bg_manager,
        state: state.as_ref(),
        bg_tx,
    };
    run_slash(slash, &mut ctx).await
}

async fn run_slash(slash: Slash, ctx: &mut SlashCtx<'_>) -> SlashCommandResult {
    match slash {
        Slash::Quit => handle_quit(),
        Slash::Help => handle_help(),
        Slash::Clear => handle_clear(ctx).await,
        Slash::Image(path) => {
            handle_image_args(&path).await;
            SlashCommandResult::Continue
        }
        Slash::Plugin(args) => {
            handle_plugin_args(&args).await;
            SlashCommandResult::Continue
        }
        Slash::Skill(args) => {
            let sid = ctx.state.current_sid.lock().await.clone();
            handle_skill_args(&args, sid).await;
            SlashCommandResult::Continue
        }
        Slash::Bg(args) => {
            handle_bg_args(&args, ctx).await;
            SlashCommandResult::Continue
        }
        Slash::Undo => handle_undo(ctx).await,
        Slash::Diff => handle_diff(ctx).await,
        Slash::Changes => handle_changes(ctx).await,
        Slash::Discard(path) => handle_discard(&path, ctx).await,
        Slash::Cost => handle_cost(ctx).await,
        Slash::Usage => handle_usage(ctx).await,
        Slash::Status => handle_status(ctx).await,
        Slash::Context => handle_context(ctx).await,
        Slash::Distill(focus) => handle_distill(&focus, ctx).await,
        Slash::Compact => handle_compact(ctx).await,
        Slash::Sessions => handle_sessions().await,
        Slash::Resume(id) => handle_resume(&id, ctx).await,
        Slash::Loop(args) => {
            handle_loop(&args, ctx).await;
            SlashCommandResult::Continue
        }
        Slash::App => {
            handle_app();
            SlashCommandResult::Continue
        }
        Slash::Empty => {
            print_slash_help();
            SlashCommandResult::Continue
        }
        Slash::Unknown(input) => {
            eprintln!("\x1b[33m未知命令: {input}\x1b[0m  输入 /help 查看可用命令。");
            SlashCommandResult::Continue
        }
    }
}

fn handle_quit() -> SlashCommandResult {
    eprintln!("再见！");
    SlashCommandResult::Quit
}

fn handle_help() -> SlashCommandResult {
    eprintln!("\x1b[1m斜杠命令:\x1b[0m");
    eprintln!("  /help, /h                    — 显示帮助");
    eprintln!("  /quit, /q                    — 退出");
    eprintln!("  /clear                       — 清空对话历史（保留当前会话 ID）");
    eprintln!(
        "  /new                         — 开启新会话（生成新 SID，之前会话用 /resume <id> 恢复）"
    );
    eprintln!("  /undo                        — 撤销上一次自动提交 (git reset)");
    eprintln!("  /diff                        — 查看当前工作区与 HEAD 的差异 (git diff)");
    eprintln!("  /changes                     — 查看最近的自动提交历史 (git log)");
    eprintln!("  /discard [path]              — 逐文件裁决 (Edit History):无参列出与 HEAD 有差异的文件; /discard <path> 回滚单文件到 HEAD (git checkout)");
    eprintln!("  /mode [name]                 — 查看/切换执行模式 (plan/build/auto/yolo)，热切换无需重启 (REPL 专用，TUI 中由 Shift+Tab 切换)");
    eprintln!("  /agent [name]                — 查看/切换 agent identity (对标 OpenCode per-agent Ruleset:build 全权限 / plan 只读+落盘,热切换切整套 ruleset+prompt+model) (REPL 专用)");
    eprintln!("  /plan [task]                — Plan/Build 双主代理 (对标 OpenCode)：/plan <task> 落盘 plan；/plan exit 切 build 执行 (REPL 专用)");
    eprintln!("  /model [name]                — 查看/切换模型 (同 provider 端点的 sibling 模型，热切换无需重启) (REPL 专用)");
    eprintln!("  /add-dir [path]              — 查看/添加额外可写目录到沙箱 (多 root 工作流，热生效) (REPL 专用)");
    eprintln!("  /effort [level]              — 查看/切换 reasoning 强度 (low/medium/high，DeepSeek-R1/o-series/GLM/Anthropic 热生效) (REPL 专用)");
    eprintln!("  /webui                        — 启动进程内 webui 本地服务器（浏览器打开嵌入 SPA，对标参仓 AtomCode /webui）(TUI 专用，命令行请直接跑 dtcode webui)");
    eprintln!(
        "  /add-dir [path]              — 查看/添加额外可写目录到沙箱 (多 root 工作流，热生效)"
    );
    eprintln!("  /cost                        — 显示累计 token 使用统计");
    eprintln!("  /usage                       — 显示当前 + 所有已配置模型的剩余 token 额度（小时窗口 + 周窗口）");
    eprintln!(
        "  /status                      — 能力体系运行时面板（开关/候选池/会话统计/降级计数）"
    );
    eprintln!("  /compact                     — 手动触发上下文压缩");
    eprintln!("  /distill [focus]             — 回顾近期工作流并打包高置信度候选为 skill/command（对标 MiMo，后台跑）");
    eprintln!("  /skill [name] [args]         — 列出/调用 skill 模板（从 ~/.dtcloud-code/skills/ 和 ./.dtcloud-code/skills/ 加载，对标参仓 skill 菜单 UI）");
    eprintln!("  /context                     — 显示当前上下文占用");
    eprintln!("  /image <路径>                — 读取图片文件（base64 + 元数据）");
    eprintln!("  /sessions                    — 列出已保存的会话（含 AI 标题）");
    eprintln!("  /resume <id>                 — 恢复指定会话继续对话（用 /sessions 列出 id）");
    eprintln!("  /bg <prompt>                 — 后台执行一个任务");
    eprintln!("  /bg list                     — 列出后台会话");
    eprintln!("  /bg drop <N>                 — 删除后台会话 N");
    eprintln!("  /loop <prompt>               — 循环执行任务（重复运行直到上限）");
    eprintln!("  /loop max <N> <prompt>       — 循环执行（指定最大迭代次数）");
    eprintln!("  /loop stop                   — 停止当前循环任务");
    eprintln!("  /loop status                 — 查看循环状态");
    eprintln!("  /app                         — 生成移动端同步 QR 码");
    eprintln!("  /plugin install <git-url>    — 安装插件");
    eprintln!("  /plugin list                 — 列出已安装插件");
    eprintln!("  /plugin remove <名称>        — 移除插件");
    eprintln!();
    SlashCommandResult::Continue
}

async fn handle_clear(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    match ctx.state.fg_agent().await {
        Ok(agent) => {
            agent.lock().await.clear_session();
            eprintln!("\x1b[36m对话已清除。\x1b[0m");
        }
        Err(e) => eprintln!("\x1b[31m清除失败: {e}\x1b[0m"),
    }
    SlashCommandResult::Continue
}

async fn foreground_workflow(
    ctx: &SlashCtx<'_>,
) -> std::result::Result<Option<std::sync::Arc<dtcloud_code_core::git_workflow::GitWorkflow>>, String>
{
    let agent = ctx.state.fg_agent().await.map_err(|e| e.to_string())?;
    let workflow = agent.lock().await.git_workflow.clone();
    Ok(workflow)
}

async fn handle_undo(ctx: &SlashCtx<'_>) -> SlashCommandResult {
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

async fn handle_diff(ctx: &SlashCtx<'_>) -> SlashCommandResult {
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

async fn handle_changes(ctx: &SlashCtx<'_>) -> SlashCommandResult {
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

async fn handle_discard(path: &str, ctx: &SlashCtx<'_>) -> SlashCommandResult {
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

async fn handle_cost(ctx: &SlashCtx<'_>) -> SlashCommandResult {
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

async fn current_model(ctx: &SlashCtx<'_>) -> String {
    match ctx.state.fg_agent().await {
        Ok(agent) => {
            let agent = agent.lock().await;
            agent.provider().model().to_string()
        }
        Err(_) => String::new(),
    }
}

async fn handle_usage(ctx: &SlashCtx<'_>) -> SlashCommandResult {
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
async fn handle_status(ctx: &SlashCtx<'_>) -> SlashCommandResult {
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

async fn print_usage_model(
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

async fn handle_context(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    let agent = match ctx.state.fg_agent().await {
        Ok(agent) => agent,
        Err(e) => {
            eprintln!("\x1b[31m{e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let agent = agent.lock().await;
    let (messages, tokens) = agent.context_stats();
    eprintln!("\x1b[1;36m上下文占用:\x1b[0m");
    eprintln!("  消息数:   \x1b[33m{messages}\x1b[0m");
    eprintln!("  估算 token: \x1b[33m{tokens}\x1b[0m (按 ~4 字符/token 粗估)");
    SlashCommandResult::Continue
}

async fn handle_distill(focus: &str, ctx: &mut SlashCtx<'_>) -> SlashCommandResult {
    if ctx.bg_manager.is_full() {
        eprintln!("\x1b[31m后台会话已满（最多16个）。请先删除一个。\x1b[0m");
        return SlashCommandResult::Continue;
    }
    // 空 session 守卫：sessions.db 没有任何会话就 spawn 是浪费 LLM 调
    // 用——bg agent 跑到 prompt 阶段 0 自己也会停，但那时已烧一次
    // 模型往返 + 占一个 bg 槽。先查并直接拒绝。
    let has_sessions = tokio::task::spawn_blocking(dtcloud_code_core::session_store::list_sessions)
        .await
        .ok()
        .map(|v| !v.is_empty())
        .unwrap_or(true);
    if !has_sessions {
        eprintln!(
            "\x1b[33m没有可回顾的会话（sessions.db 为空）。\n\
             先跑几次正常对话再用 /distill，或显式给一个聚焦：/distill <scope>\x1b[0m"
        );
        return SlashCommandResult::Continue;
    }
    let task = format!(
        "{}\n\n---\n\n{}",
        dtcloud_code_core::distill::distill_prompt(),
        dtcloud_code_core::distill::distill_task(focus),
    );
    let bg_agent = match ctx.state.manager.create_new().await {
        Ok((_id, agent)) => agent,
        Err(e) => {
            eprintln!("\x1b[31mdistill 创建会话失败: {e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let id = ctx.bg_manager.spawn(task, bg_agent, ctx.bg_tx.clone());
    eprintln!("\x1b[1;36m[distill bg #{id} spawned]\x1b[0m 回顾近期工作流并打包高置信度候选为 skill/command。用 /bg list 查进度。");
    SlashCommandResult::Continue
}

async fn handle_compact(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    eprintln!("\x1b[90m正在压缩上下文...\x1b[0m");
    let agent = match ctx.state.fg_agent().await {
        Ok(agent) => agent,
        Err(e) => {
            eprintln!("\x1b[31m压缩失败: {e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let (plan, provider) = {
        let agent = agent.lock().await;
        match agent.compact_plan().await {
            Ok(Some(plan)) => (plan, agent.provider().clone()),
            Ok(None) => {
                eprintln!("\x1b[33m没有可压缩的消息（消息太少或已是摘要）。\x1b[0m");
                return SlashCommandResult::Continue;
            }
            Err(e) => {
                eprintln!("\x1b[31m压缩失败: {e}\x1b[0m");
                return SlashCommandResult::Continue;
            }
        }
    };
    let summary = match dtcloud_code_core::compaction::summarize_folded(&plan, &*provider).await {
        Ok(summary) => summary,
        Err(e) => {
            eprintln!("\x1b[31m压缩失败: {e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let (folded, messages, tokens) = {
        let mut agent = agent.lock().await;
        let folded = agent.compact_apply(&plan, summary);
        let (messages, tokens) = agent.context_stats();
        (folded, messages, tokens)
    };
    eprintln!("\x1b[1;36m已压缩 {folded} 条消息。当前: {messages} 消息 / ~{tokens} tokens\x1b[0m");
    SlashCommandResult::Continue
}

async fn handle_sessions() -> SlashCommandResult {
    let sessions = tokio::task::spawn_blocking(dtcloud_code_core::session_store::list_sessions)
        .await
        .unwrap_or_default();
    if sessions.is_empty() {
        eprintln!("\x1b[33m没有保存的会话。\x1b[0m");
    } else {
        eprintln!("\x1b[1m已保存的会话 ({}):\x1b[0m", sessions.len());
        for session in &sessions {
            let title = if session.title.is_empty() {
                &session.preview
            } else {
                &session.title
            };
            eprintln!(
                "  \x1b[36m{}\x1b[0m  [{} msg]  {}",
                session.id.chars().take(16).collect::<String>(),
                session.message_count,
                title.chars().take(60).collect::<String>(),
            );
        }
        eprintln!("\x1b[90m用法: /resume <id> 恢复会话\x1b[0m");
    }
    SlashCommandResult::Continue
}

async fn handle_resume(id: &str, ctx: &SlashCtx<'_>) -> SlashCommandResult {
    if id.is_empty() {
        eprintln!("\x1b[33m用法:\x1b[0m /resume <session-id>   (用 /sessions 列出)");
        return SlashCommandResult::Continue;
    }
    let id_owned = id.to_string();
    let messages = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::session_store::load_session(&id_owned)
    })
    .await
    .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
    match messages {
        Ok(messages) if messages.is_empty() => {
            eprintln!("\x1b[33m会话 {id} 不存在或为空。\x1b[0m");
        }
        Ok(_) => {
            ctx.state.set_foreground(id).await;
            eprintln!(
                "\x1b[36m已切换到会话 {}（历史将按需载入）。\x1b[0m",
                id.chars().take(16).collect::<String>()
            );
        }
        Err(e) => eprintln!("\x1b[31m恢复会话失败: {e}\x1b[0m"),
    }
    SlashCommandResult::Continue
}

fn print_slash_help() {
    eprintln!("\x1b[1;36m可用斜杠命令:\x1b[0m");
    eprintln!("  \x1b[1m/help\x1b[0m, /h        — 显示完整帮助");
    eprintln!("  \x1b[1m/quit\x1b[0m, /q        — 退出");
    eprintln!("  \x1b[1m/clear\x1b[0m           — 清空对话历史");
    eprintln!("  \x1b[1m/undo\x1b[0m            — 撤销上一次自动提交");
    eprintln!("  \x1b[1m/diff\x1b[0m            — 查看工作区差异");
    eprintln!("  \x1b[1m/changes\x1b[0m         — 查看自动提交历史");
    eprintln!("  \x1b[1m/discard\x1b[0m [path]  — 回滚单文件");
    eprintln!("  \x1b[1m/mode\x1b[0m [name]     — 切换执行模式");
    eprintln!("  \x1b[1m/agent\x1b[0m [name]    — 切换 agent 身份");
    eprintln!("  \x1b[1m/plan\x1b[0m [task]     — Plan/Build 双主代理");
    eprintln!("  \x1b[1m/model\x1b[0m [name]    — 切换模型");
    eprintln!("  \x1b[1m/effort\x1b[0m [level]  — 调整 reasoning 强度");
    eprintln!("  \x1b[1m/add-dir\x1b[0m [path]  — 添加可写目录");
    eprintln!("  \x1b[1m/skill\x1b[0m [name]    — 列出/调用 skill");
    eprintln!("  \x1b[1m/sessions\x1b[0m        — 列出会话");
    eprintln!("  \x1b[1m/resume\x1b[0m <id>     — 恢复会话");
    eprintln!("  \x1b[1m/distill\x1b[0m [focus] — 提炼 skill");
    eprintln!("  \x1b[1m/compact\x1b[0m         — 压缩上下文");
    eprintln!("  \x1b[1m/bg\x1b[0m <prompt>     — 后台执行任务");
    eprintln!("  \x1b[1m/plugin\x1b[0m <action> — 管理插件");
    eprintln!("  \x1b[1m/image\x1b[0m <path>    — 读取图片");
    eprintln!();
    eprintln!("  输入 \x1b[1m!<cmd>\x1b[0m 直接执行 shell 命令");
    eprintln!("  输入 \x1b[1m/help\x1b[0m 查看完整帮助");
}

async fn handle_bg_args(rest: &str, ctx: &mut SlashCtx<'_>) {
    if rest.is_empty() {
        eprintln!("\x1b[33m用法:\x1b[0m /bg <prompt> | /bg list | /bg drop <N>");
        return;
    }
    if rest == "list" {
        let sessions = ctx.bg_manager.list();
        if sessions.is_empty() {
            eprintln!("没有后台会话。");
        } else {
            eprintln!("\n\x1b[1m后台会话 ({}):\x1b[0m", sessions.len());
            for session in sessions {
                let status = match &session.status {
                    dtcloud_code_core::bg_session::BgStatus::Running => "\x1b[33m运行中\x1b[0m",
                    dtcloud_code_core::bg_session::BgStatus::Done => "\x1b[32m已完成\x1b[0m",
                    dtcloud_code_core::bg_session::BgStatus::Error(_) => "\x1b[31m错误\x1b[0m",
                };
                eprintln!("  #{} [{}] {}", session.id, status, session.prompt);
            }
            eprintln!();
        }
        return;
    }
    if let Some(drop_arg) = rest.strip_prefix("drop ") {
        match drop_arg.trim().parse::<usize>() {
            Ok(id) => {
                if ctx.bg_manager.drop(id) {
                    eprintln!("\x1b[32m✓ Dropped bg #{id}\x1b[0m");
                } else {
                    eprintln!("\x1b[33mNo bg session #{id}\x1b[0m");
                }
            }
            Err(_) => eprintln!("\x1b[33m用法:\x1b[0m /bg drop <N>"),
        }
        return;
    }
    if ctx.bg_manager.is_full() {
        eprintln!("\x1b[31m后台会话已满（最多16个）。请先删除一个。\x1b[0m");
        return;
    }
    let bg_agent = match ctx.state.manager.create_new().await {
        Ok((_id, agent)) => agent,
        Err(e) => {
            eprintln!("\x1b[31mbg 创建会话失败: {e}\x1b[0m");
            return;
        }
    };
    let id = ctx
        .bg_manager
        .spawn(rest.to_string(), bg_agent, ctx.bg_tx.clone());
    eprintln!("\x1b[1;36m[bg #{id} spawned]\x1b[0m {rest}");
}

async fn handle_plugin_args(rest: &str) {
    let mut parts = rest.split_whitespace();
    let sub = parts.next().unwrap_or("");
    match sub {
        "" => eprintln!(
            "\x1b[33m用法:\x1b[0m /plugin install <git-url> | /plugin list | /plugin remove <name>"
        ),
        "install" => match parts.next() {
            Some(url) => handle_plugin_install(url).await,
            None => eprintln!("\x1b[33m用法:\x1b[0m /plugin install <git-url>"),
        },
        "list" => handle_plugin_list(),
        "remove" => match parts.next() {
            Some(name) => handle_plugin_remove(name),
            None => eprintln!("\x1b[33m用法:\x1b[0m /plugin remove <name>"),
        },
        other => {
            eprintln!("\x1b[33mUnknown /plugin subcommand:\x1b[0m {other}  (install|list|remove)")
        }
    }
}

async fn handle_plugin_install(url: &str) {
    match dtcloud_code_core::plugin_install::install(url) {
        Ok(_) => {
            eprintln!("技能和命令已加载到 ~/.dtcloud-code/，下次会话生效。");
            let _ = tokio::fs::read_to_string(
                std::env::var("HOME").unwrap_or_default() + "/.dtcloud-code/plugins",
            )
            .await;
            eprintln!(
                "\x1b[90mNote: restart `dtcode chat` for new MCP servers to register.\x1b[0m"
            );
        }
        Err(e) => eprintln!("\x1b[31mInstall failed:\x1b[0m {e}"),
    }
}

fn handle_plugin_list() {
    match dtcloud_code_core::plugin_install::list_installed() {
        Ok(plugins) if plugins.is_empty() => {
            eprintln!("没有已安装的插件。试试: /plugin install <git-url>");
        }
        Ok(plugins) => {
            eprintln!("\n\x1b[1mInstalled plugins ({}):\x1b[0m", plugins.len());
            for (name, path) in &plugins {
                let skill_marker = if path.join("SKILL.md").exists()
                    || path.join(".dtcloud-code").join("skills").is_dir()
                    || path.join("skills").is_dir()
                {
                    "skills"
                } else {
                    ""
                };
                let cmd_marker = if path.join(".dtcloud-code").join("commands").is_dir()
                    || path.join("commands").is_dir()
                {
                    "cmds"
                } else {
                    ""
                };
                let mcp_marker = if path.join("plugin.toml").exists() {
                    "mcp"
                } else {
                    ""
                };
                let markers = [skill_marker, cmd_marker, mcp_marker]
                    .iter()
                    .filter(|marker| !marker.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(",");
                let markers = if markers.is_empty() {
                    "-".to_string()
                } else {
                    markers
                };
                eprintln!("  \x1b[36m{}\x1b[0m [{}] {}", name, markers, path.display());
            }
            eprintln!();
        }
        Err(e) => eprintln!("\x1b[31mList failed:\x1b[0m {e}"),
    }
}

fn handle_plugin_remove(name: &str) {
    match dtcloud_code_core::plugin_install::remove(name) {
        Ok(true) => {}
        Ok(false) => eprintln!("\x1b[33mNo plugin named '{name}' is installed.\x1b[0m"),
        Err(e) => eprintln!("\x1b[31mRemove failed:\x1b[0m {e}"),
    }
}

async fn handle_skill_args(rest: &str, session_id: String) {
    if rest.is_empty() {
        let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
        registry.load_all();
        let skills = registry.list();
        if skills.is_empty() {
            eprintln!("\x1b[33m没有可用的技能。\x1b[0m");
            eprintln!("技能目录: ~/.dtcloud-code/skills/ 或 .dtcloud-code/skills/");
        } else {
            eprintln!("\n\x1b[1m可用技能 ({}):\x1b[0m", skills.len());
            for skill in &skills {
                let invocable = if skill.user_invocable {
                    ""
                } else {
                    " [仅 LLM]"
                };
                eprintln!(
                    "  \x1b[1;36m{}\x1b[0m — {}{}",
                    skill.name, skill.description, invocable
                );
            }
            eprintln!();
            eprintln!("用法: /skill <name> [args]");
        }
        return;
    }
    let mut parts = rest.splitn(2, ' ');
    let name = parts.next().unwrap_or("");
    let args = parts.next().unwrap_or("");
    let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
    registry.load_all();
    // /skill 在 run() 之外执行，需手动纳入 SESSION_ID task_local 作用域。
    match dtcloud_code_core::SESSION_ID
        .scope(session_id, registry.resolve_async(name, args))
        .await
    {
        Some(expanded) => {
            eprintln!("\x1b[90m--- 技能 {name} 展开 ---\x1b[0m");
            eprintln!("{expanded}");
            eprintln!("\x1b[90m--- 结束 ---\x1b[0m");
        }
        None => {
            eprintln!("\x1b[31m未找到技能: {name}\x1b[0m");
            eprintln!("用 /skill 查看可用技能列表。");
        }
    }
}

async fn handle_image_args(path: &str) {
    if path.is_empty() {
        eprintln!("\x1b[33m用法:\x1b[0m /image <图片路径>");
        return;
    }
    let tool = dtcloud_code_tool_builtin::read_image::ReadImage;
    let args = serde_json::json!({ "path": path, "metadata_only": false });
    match dtcloud_code_core::tool::Tool::execute(&tool, args).await {
        Ok(output) => {
            let lines: Vec<&str> = output.lines().collect();
            let meta_lines = lines
                .iter()
                .take_while(|line| !line.starts_with("base64:"))
                .count();
            for line in &lines[..meta_lines] {
                eprintln!("  {line}");
            }
            if meta_lines < lines.len() {
                if let Some(length) = lines.iter().find(|line| line.starts_with("base64_length:")) {
                    eprintln!("  {length}");
                }
                eprintln!(
                    "  \x1b[90m(base64 payload omitted for display — tool has full data)\x1b[0m"
                );
            }
        }
        Err(e) => eprintln!("\x1b[31mError:\x1b[0m {e}"),
    }
}

fn print_window(label: &str, used: u64, max: u64) {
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
    eprintln!(
        "    {label}: {color}{bar}\x1b[0m  {used} / {max}  (剩 {pct:.1}%{warn})",
        color = color,
        bar = bar,
        label = label,
        used = used,
        max = max,
        pct = pct,
        warn = warn,
    );
}

async fn handle_loop(args: &str, ctx: &mut SlashCtx<'_>) {
    let args = args.trim();
    if args.is_empty() || args == "help" {
        eprintln!("\x1b[1m/loop — 重复执行任务\x1b[0m");
        eprintln!("  /loop <prompt>      启动循环任务（最大 100 轮）");
        eprintln!("  /loop stop          停止当前循环");
        eprintln!("  /loop status        查看循环状态");
        eprintln!("  /loop max <N> <p>   设置最大迭代次数后启动");
        return;
    }
    if args == "stop" {
        ctx.state.loop_state.request_stop();
        eprintln!("\x1b[33m循环已停止\x1b[0m");
        return;
    }
    if args == "status" || args == "s" {
        let status = ctx.state.loop_state.status_line();
        eprintln!("  {status}");
        return;
    }

    // Parse optional max: /loop max 5 do the thing
    let (max_iterations, prompt) = if let Some(rest) = args.strip_prefix("max ") {
        let mut parts = rest.splitn(2, ' ');
        let max_str = parts.next().unwrap_or("0");
        let prompt = parts.next().unwrap_or("").to_string();
        let max: u32 = max_str.parse().unwrap_or(10);
        (max, prompt)
    } else {
        (0, args.to_string())
    };

    if prompt.is_empty() {
        eprintln!("\x1b[33m/loop 需要提供任务描述\x1b[0m");
        return;
    }

    // Create fresh loop state and share it.
    let loop_state = ctx
        .state
        .loop_state
        .set_active(prompt.clone(), max_iterations);

    // Spawn a background task that runs the agent in a loop.
    let manager = ctx.state.manager.clone();
    let prompt_clone = prompt.clone();

    tokio::spawn(async move {
        let mut iteration = 0u32;
        eprintln!(
            "\x1b[36m♻ 循环启动: \"{prompt_clone}\" (最多 {max} 轮)\x1b[0m",
            max = loop_state.max_iterations
        );
        while loop_state.should_continue() {
            iteration = loop_state.next_iteration();
            eprintln!(
                "\n\x1b[1;36m⟳ 第 {iteration}/{max} 轮\x1b[0m",
                max = loop_state.max_iterations
            );

            let agent_arc = match manager.get_or_create("loop_session").await {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("\x1b[31m循环错误: 无法创建 agent — {e}\x1b[0m");
                    break;
                }
            };

            let result = {
                let mut agent = agent_arc.lock().await;
                agent.run(&prompt_clone).await
            };

            match result {
                Ok(()) => {}
                Err(e) => {
                    eprintln!("\x1b[31m第 {iteration} 轮错误: {e}\x1b[0m");
                }
            }
        }
        eprintln!(
            "\x1b[32m✓ 循环完成: {iteration}/{max} 轮\x1b[0m",
            max = loop_state.max_iterations
        );
    });
}

fn handle_app() {
    let local_ip = detect_local_ip();
    let default_port = 18787u16;

    let url = format!("http://{local_ip}:{default_port}");
    eprintln!("\x1b[1;36m♻ DTCloud Code Agent 移动端访问\x1b[0m");
    eprintln!("  \x1b[90m在手机浏览器中打开以下地址，即可实时查看当前 session:\x1b[0m");
    eprintln!("\n  \x1b[1;32m{url}\x1b[0m\n");

    match render_qr_terminal(&url) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("  \x1b[33mQR 码生成失败: {e}\x1b[0m");
            eprintln!("  \x1b[90m请手动在手机浏览器中打开上面的地址。\x1b[0m");
        }
    }

    eprintln!("\n  \x1b[90m提示: 确保手机和电脑在同一局域网内。\x1b[0m");
    eprintln!("  \x1b[90m如果 serve 未启动，请先运行 dtcode webui 启动本地 webui。\x1b[0m");
}

/// Detect the local network IP address (not loopback).
fn detect_local_ip() -> String {
    // Try UDP connect to a public address to find our local IP.
    // We don't actually send data — just resolve the route.
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() && ip.is_ipv4() {
                    return ip.to_string();
                }
            }
        }
    }
    "localhost".to_string()
}

/// Render a QR code in the terminal using Unicode block characters.
fn render_qr_terminal(data: &str) -> Result<(), String> {
    use qrcode::render::unicode;
    use qrcode::QrCode;

    let code = QrCode::new(data).map_err(|e| format!("{e}"))?;
    let image = code
        .render::<unicode::Dense1x2>()
        .dark_color(unicode::Dense1x2::Dark)
        .light_color(unicode::Dense1x2::Light)
        .quiet_zone(false)
        .module_dimensions(1, 1)
        .build();

    for line in image.lines() {
        eprintln!("    {line}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_window_renders_low_pct_in_yellow() {
        print_window("test", 95_000, 100_000);
        print_window("test2", 0, 0);
        print_window("test3", 50_000, 100_000);
    }
}
