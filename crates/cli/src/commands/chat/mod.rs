//! Chat command: interactive multi-turn conversation.

use crate::commands::editor::edit_with_external_editor;
use std::io::{self, BufRead, Write};

mod handlers;

pub use handlers::{handle_slash_command, SlashCommandResult};

/// 校验要恢复的会话 id 是否存在；不存在则给出友好错误。
fn ensure_session_exists(id: &str) -> anyhow::Result<()> {
    let exists = dtcloud_code_core::session_store::list_sessions()
        .iter()
        .any(|s| s.id == id);
    if !exists {
        anyhow::bail!(
            "找不到会话 \x1b[33m{id}\x1b[0m。会话 id 可在启动横幅或 TUI 的 /sessions 中查看。"
        );
    }
    Ok(())
}

/// Run an interactive chat loop.
pub async fn chat(
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
    auto: bool,
    resume: Option<&str>,
) -> anyhow::Result<()> {
    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    // Register the "openai" provider factory.
    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

    // Instantiate the default provider.
    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| anyhow::anyhow!("no provider found"))?;

    let provider_cfg = dtcloud_code_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key: provider_entry.api_key.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {e}"))?;
    let provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> =
        std::sync::Arc::from(provider);

    // Build tool registry with all built-ins + codegraph tools.
    let mut registry = dtcloud_code_core::tool::Registry::new();
    // 档A remote workspace: attach active --remote target to Bash (SSH routing).
    let remote = dtcloud_code_core::remote::active_target();
    for tool in dtcloud_code_tool_builtin::all_builtins(remote) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = std::sync::Arc::new(registry);

    // Build permission gate. Chat is interactive, so an `ask` policy prompts
    // (with session-grant memoization). Defaults to Codex-style workspace-write
    // + untrusted; --yolo still shortcuts to no gate.
    let sandbox_mode = dtcloud_code_permission::SandboxMode::default();
    let approval_policy = dtcloud_code_permission::ApprovalPolicy::default();
    let permission_gate = build_permission_gate(&config, yolo, approval_policy, sandbox_mode);

    // Build agent config with session persistence and project instructions.
    let session_id = match resume {
        Some(id) => {
            ensure_session_exists(id)?;
            id.to_string()
        }
        None => dtcloud_code_core::session_store::new_session_id(),
    };
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    // Inject the vision-capability notice (mimo `system.ts` parity).
    let vision_notice = super::build_vision_notice(&config, provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    // Inject DTCloud environment context (framework path, addons_ai dir,
    // module reuse index). Non-DTCloud projects: no-op.
    if let Some(ctx) = dtcloud_code_core::dtcloud::build_dtcloud_context() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: config.agent.context_window,
        auto_mode: auto || config.agent.auto_mode,
    };

    // Create agent (shared via Arc<Mutex> so BgManager can spawn tasks on it).
    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    if let Some(gate) = permission_gate {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    agent = agent.with_sandbox(super::build_sandbox(
        &config,
        dtcloud_code_permission::SandboxMode::default(),
    ));
    agent = agent.with_network_sandbox(super::build_network_sandbox(
        &config,
        dtcloud_code_permission::SandboxMode::default(),
    ));
    // Wire subagent capability.
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    // Wire git-centric workflow (auto-commit + /undo=git reset, /diff=git diff).
    {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        agent = agent.with_git_workflow(std::sync::Arc::new(
            dtcloud_code_core::git_workflow::GitWorkflow::open(&cwd),
        ));
    }
    // 恢复历史会话：把磁盘上的历史消息载入内存 session。
    // restore_session 只读取，不会重复持久化（仅新消息走 persist_message）。
    if resume.is_some() {
        if let Err(e) = agent.restore_session() {
            eprintln!("⚠ 恢复会话失败: {e}");
        }
    }
    let agent: std::sync::Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>> =
        std::sync::Arc::new(tokio::sync::Mutex::new(agent));

    // Wire up Ctrl-C (use a dedicated token; agent is behind the mutex now).
    // 同时取出 agent 的取消令牌：Ctrl-C 既要打断当前 turn（agent 运行循环），
    // 也要在下一轮 REPL 检查本地 cancel 跳出。此前仅置位本地 flag，agent
    // turn 仍会跑完 → 用户感觉 "Ctrl-C 没反应"。
    let agent_cancel = {
        let a = agent.lock().await;
        a.cancel_token()
    };
    let cancel = tokio_util::sync::CancellationToken::new();
    let cancel_clone = cancel.clone();
    ctrlc::set_handler(move || {
        cancel_clone.cancel();
        agent_cancel.cancel();
    })?;

    // Background session manager + completion notifications.
    let mut bg_manager = dtcloud_code_core::bg_session::BgManager::new();
    let (bg_tx, mut bg_rx) =
        tokio::sync::mpsc::unbounded_channel::<(usize, dtcloud_code_core::bg_session::BgStatus)>();

    // Print welcome.
    eprintln!("\x1b[1m你好！👋\x1b[0m");
    eprintln!("\x1b[1m很高兴见到你！\x1b[0m我是 \x1b[1;36mDTCloud 编程智能体\x1b[0m，一个专注于 \x1b[1;33mDTCloud 框架\x1b[0m 开发的智能体。");
    eprintln!();
    eprintln!("我可以帮你完成以下工作：");
    eprintln!("  \x1b[32m🚀\x1b[0m \x1b[1mDTCloud 模块开发\x1b[0m — 模型定义、视图创建、向导、报表等");
    eprintln!("  \x1b[32m🐍\x1b[0m \x1b[1mPython 编码\x1b[0m — 遵循 PEP8 和 DTCloud 开发规范");
    eprintln!("  \x1b[32m🎨\x1b[0m \x1b[1m前端开发\x1b[0m — OWL/JavaScript、QWeb/XML 模板、CSS");
    eprintln!("  \x1b[32m🔧\x1b[0m \x1b[1m代码审查与优化\x1b[0m — 确保代码质量和性能");
    eprintln!("  \x1b[32m📐\x1b[0m \x1b[1m架构设计\x1b[0m — 模块划分、继承关系、安全权限");
    eprintln!();
    eprintln!("请随时告诉我你的需求，我会全力协助！\x1b[1m有什么我可以帮你开始的吗？\x1b[0m\n");

    // Auto-distill trigger (对标 MiMo `auto-dream.ts` `shouldAutoDistill`).
    // One-shot check at session start: if `[distill].auto` is on AND the last
    // auto-distill run is older than `interval_days` ago AND the project has
    // enough history, spawn a background distill task silently. This is NOT a
    // cron scheduler — MiMo itself notes "no built-in scheduler"; the check
    // runs once here, never on a timer. Manual `/distill` is unaffected.
    if config.distill.auto {
        let now_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let secs_per_day: i64 = 86400;
        let last_run_age = dtcloud_code_core::session_store::last_session_epoch_for_prefix(
            dtcloud_code_core::distill::AUTO_DISTILL_ID_PREFIX,
        )
        .map(|ep| {
            let elapsed = now_epoch.saturating_sub(ep).max(0);
            (elapsed / secs_per_day) as u32
        });
        let earliest_age = dtcloud_code_core::session_store::earliest_session_epoch().map(|ep| {
            let elapsed = now_epoch.saturating_sub(ep).max(0);
            (elapsed / secs_per_day) as u32
        });
        match dtcloud_code_core::distill::auto_distill_should_run(
            config.distill.auto,
            config.distill.interval_days,
            last_run_age,
            earliest_age,
        ) {
            dtcloud_code_core::distill::AutoDistillDecision::Spawn => {
                if !bg_manager.is_full() {
                    let task = dtcloud_code_core::distill::auto_distill_task();
                    let id = bg_manager.spawn(task, agent.clone(), bg_tx.clone());
                    eprintln!(
                        "\x1b[1;36m[auto-distill bg #{id} spawned]\x1b[0m \x1b[2m(interval {}d, 后台回顾近期工作流并打包高置信度候选为 skill/command;用 /bg list 查进度,改 [distill].auto=false 可关)\x1b[0m",
                        config.distill.interval_days
                    );
                }
            }
            dtcloud_code_core::distill::AutoDistillDecision::Skip(reason) => {
                eprintln!("\x1b[2m[auto-distill skipped: {reason}]\x1b[0m");
            }
        }
    }

    // Runtime sandbox state: `/add-dir` appends writable roots, `/mode`
    // hot-switches the preset. The two interact: switching mode must rebuild
    // the sandbox with the current preset *and* the accumulated extras, so we
    // track both here and rebuild via `build_sandbox_with_extras`.
    let mut extra_dirs: Vec<std::path::PathBuf> = Vec::new();
    let mut current_sandbox_mode = dtcloud_code_permission::SandboxMode::default();

    // Load custom agent identities from `.dtcloud-code/agents/*.md` (对标
    // OpenCode `packages/core/src/config/plugin/agent.ts` 的 `.opencode/agent/*.md`
    // 加载)。用户在 `.dtcloud-code/agents/<name>.md` 放 YAML frontmatter
    // (mode/description/preset/model/provider/hidden) + markdown body 作 system
    // prompt,真「用户自定义 native agent」能力。加载来的 owned identity 与
    // 静态 `AgentIdentity::natives()` 互补:`/agent <name>` 先查静态 natives,
    // 未命中再查 owned 加载表。无目录或空 = 无自定义 agent,不影响 natives。
    let cwd_for_agents = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let custom_agents = dtcloud_code_permission::load_agents_from_dir(&cwd_for_agents);

    let stdin = io::stdin();
    let mut stdin_lock = stdin.lock();
    // Track whether we've auto-generated a session title for this session.
    // We do it once after the first exchange completes.
    let mut session_titled = false;

    loop {
        // Flush any completed background sessions before reading next input.
        while let Ok((id, status)) = bg_rx.try_recv() {
            bg_manager.update_status(id, status.clone());
            match status {
                dtcloud_code_core::bg_session::BgStatus::Done => {
                    eprintln!("\n\x1b[1;36m[bg #{id} 完成]\x1b[0m");
                }
                dtcloud_code_core::bg_session::BgStatus::Error(e) => {
                    eprintln!("\n\x1b[1;31m[bg #{id} 错误: {e}]\x1b[0m");
                }
                _ => {}
            }
        }

        // Check if cancelled.
        if cancel.is_cancelled() {
            eprintln!("\n已取消。");
            break;
        }

        // Print prompt.
        eprint!("\x1b[1;32m❯\x1b[0m ");
        io::stderr().flush()?;

        // Read input.
        let mut input = String::new();
        match stdin_lock.read_line(&mut input) {
            Ok(0) => {
                // EOF (Ctrl-D).
                eprintln!();
                break;
            }
            Ok(_) => {}
            Err(e) => {
                anyhow::bail!("read error: {e}");
            }
        }

        let input = input.trim();
        if input.is_empty() {
            continue;
        }

        // Handle `\e` — external editor for long messages.
        let input = if input == "\\e" || input.starts_with("\\e ") {
            let initial = input.strip_prefix("\\e").unwrap_or("").trim();
            match edit_with_external_editor(initial).await {
                Ok(text) => text,
                Err(e) => {
                    eprintln!("\x1b[31m编辑器错误: {e}\x1b[0m");
                    continue;
                }
            }
        } else {
            input.to_string()
        };

        // Handle `/mode` — runtime hot-switch of sandbox+approval (no restart).
        // Intercepted before the generic slash dispatcher because it needs the
        // `config` + `build_*` helpers that live in this module.
        if input == "/mode" || input.starts_with("/mode ") {
            let args = input.strip_prefix("/mode").unwrap_or("").trim();
            match dtcloud_code_permission::parse_mode_command(args) {
                Ok(Some(preset)) => {
                    current_sandbox_mode = preset.sandbox;
                    let gate =
                        build_permission_gate(&config, yolo, preset.approval, preset.sandbox);
                    let sb = super::build_sandbox_with_extras(&config, preset.sandbox, &extra_dirs);
                    let net = super::build_network_sandbox(&config, preset.sandbox);
                    let mut a = agent.lock().await;
                    a.set_permission_gate(gate);
                    a.set_sandbox(sb);
                    a.set_network_sandbox(net);
                    drop(a);
                    eprintln!("\x1b[1;36m模式已切换 → {}\x1b[0m", preset.label());
                }
                Ok(None) => {
                    eprintln!("{}", dtcloud_code_permission::ModePreset::help_text());
                }
                Err(msg) => eprintln!("\x1b[31m{msg}\x1b[0m"),
            }
            continue;
        }

        // Handle `/agent` — runtime hot-switch of agent identity (对标 OpenCode
        // per-agent Ruleset + prompt + model). 切整套 identity(ruleset + system
        // prompt + model override),而非 `/mode` 只切三轴。Intercepted here
        // (not in handlers.rs) like `/mode` because it needs the same `config`
        // + `build_*` helpers, and must mutate `current_sandbox_mode` so a
        // subsequent `/add-dir` or `/mode` rebuild preserves the new preset.
        //
        // 档B 重型第一档:plan/build 两 native identity 切换。general/explore/
        // compaction 是 hidden(system-invoked),不进 `/agent` 菜单。切 identity
        // 会覆盖当前 system prompt + model override + 三轴,切回 build 用 build
        // 的 default prompt(不保留原 prompt——简化取舍,档B 后续档做 prompt 层叠)。
        if input == "/agent" || input.starts_with("/agent ") {
            let args = input.strip_prefix("/agent").unwrap_or("").trim();
            match dtcloud_code_permission::parse_agent_command(args) {
                Ok(Some(identity)) => {
                    current_sandbox_mode = identity.preset.sandbox;
                    let gate = build_permission_gate(
                        &config,
                        yolo,
                        identity.preset.approval,
                        identity.preset.sandbox,
                    );
                    let sb = super::build_sandbox_with_extras(
                        &config,
                        identity.preset.sandbox,
                        &extra_dirs,
                    );
                    let net = super::build_network_sandbox(&config, identity.preset.sandbox);
                    let mut a = agent.lock().await;
                    a.set_permission_gate(gate);
                    a.set_sandbox(sb);
                    a.set_network_sandbox(net);
                    // Per-agent system prompt override (对标参仓 `Info.prompt`).
                    // None = 保留 caller 给的 prompt(不动),Some = 替换。
                    if let Some(prompt) = identity.system_prompt {
                        a.set_system_prompt(prompt);
                    }
                    // Per-agent model override (对标参仓 `Info.model`).
                    a.set_model_override(identity.model_override.map(String::from));
                    // Per-agent provider isolation (档B 后续档,对标参仓
                    // `Info.model.providerID`):切 identity 可能需换真 provider
                    // 实例(切 kind=切 crate 路由,如 DeepSeek→Claude 需真换
                    // provider-openai↔provider-claude)。`identity.provider` 命中
                    // config 的 provider entry 名才重建,未命中或为 None 跳过(用
                    // 当前 provider)。重建后 model_override 自动清(set_provider 已清)。
                    if let Some(prov_name) = identity.provider {
                        let new_cfg =
                            config
                                .providers
                                .iter()
                                .find(|p| p.name == prov_name)
                                .map(|p| dtcloud_code_core::provider::ProviderConfig {
                                    name: p.name.clone(),
                                    kind: p.kind.clone(),
                                    base_url: p.base_url.clone(),
                                    model: p.model.clone(),
                                    api_key: p.api_key.clone(),
                                    api_key_env: p.api_key_env.clone(),
                                    extra: p.extra.clone(),
                                });
                        match new_cfg {
                            Some(cfg) => {
                                match dtcloud_code_core::provider::new_provider(cfg) {
                                    Ok(new_prov) => {
                                        let new_prov: std::sync::Arc<
                                            dyn dtcloud_code_core::provider::Provider,
                                        > = std::sync::Arc::from(new_prov);
                                        a.set_provider(new_prov);
                                        // model_override 已被 set_provider 清,
                                        // 若 identity 同时给了 model_override
                                        // (同 provider 内的轻量切)需重设。
                                        a.set_model_override(
                                            identity.model_override.map(String::from),
                                        );
                                    }
                                    Err(e) => {
                                        eprintln!(
                                            "\x1b[31magent 切换失败: provider '{}' 初始化失败: {e}\x1b[0m",
                                            prov_name
                                        );
                                        continue;
                                    }
                                }
                            }
                            None => {
                                eprintln!(
                                    "\x1b[33m警告: identity '{}' 的 provider '{}' 未在 config 中找到,保留当前 provider\x1b[0m",
                                    identity.name, prov_name
                                );
                            }
                        }
                    }
                    drop(a);
                    eprintln!(
                        "\x1b[1;36magent 已切换 → {}\x1b[0m  ({})",
                        identity.name, identity.description
                    );
                }
                Ok(None) => {
                    // 空 args = 印帮助(含 natives + 自定义 agent)。
                    eprintln!("{}", build_agent_help(&custom_agents));
                }
                Err(_) => {
                    // 静态 natives 未命中:查 owned 加载表(`.dtcloud-code/agents/*.md`)。
                    // 对标参仓 documents.info.agents 查 id 后 draft.update。
                    match dtcloud_code_permission::find_owned(&custom_agents, args) {
                        Some(ident) if !ident.hidden => {
                            apply_owned_identity(
                                ident,
                                &config,
                                yolo,
                                &extra_dirs,
                                &agent,
                                &mut current_sandbox_mode,
                            )
                            .await;
                        }
                        Some(ident) => {
                            // hidden 自定义 agent = system-only,不可 `/agent` 切。
                            eprintln!(
                                "\x1b[31magent '{}' is system-only (hidden), not switchable\x1b[0m",
                                ident.name
                            );
                        }
                        None => {
                            // 静态 + owned 都未命中:印可用清单 + 错误。
                            let mut available =
                                dtcloud_code_permission::AgentIdentity::natives_visible()
                                    .iter()
                                    .map(|a| a.name.to_string())
                                    .collect::<Vec<_>>();
                            for a in dtcloud_code_permission::visible_owned(&custom_agents) {
                                available.push(a.name.clone());
                            }
                            eprintln!(
                                "\x1b[31munknown agent '{}': available agents are {}\x1b[0m",
                                args,
                                available.join(", ")
                            );
                        }
                    }
                }
            }
            continue;
        }

        // Handle `/plan [task]` — Plan/Build dual-agent (对标 OpenCode
        // Plan/Build dual primary agents). `/plan <task>` 切到 plan mode
        // (ReadOnly sandbox + plans-dir exception) 并把 plan_prompt 作系统
        // 前缀注入该轮,agent 落盘 plan 到 `.dtcloud-code/plans/`;`/plan exit`
        // 切到 build mode 开始执行。Intercepted here (not in handlers.rs) because
        // it needs the same `config` + `build_*` helpers as `/mode`, and must
        // mutate `current_sandbox_mode` so a subsequent `/add-dir` or `/mode`
        // rebuild preserves the new preset.
        if input == "/plan" || input.starts_with("/plan ") {
            let args = input.strip_prefix("/plan").unwrap_or("").trim();
            if args.is_empty() {
                eprintln!("\x1b[1;36m/plan:\x1b[0m Plan/Build 双主代理 (对标 OpenCode)");
                eprintln!("  /plan <task>    — 切到 plan mode,探查代码并落盘 plan 到 .dtcloud-code/plans/");
                eprintln!("  /plan exit      — 切到 build mode (workspace-write + Auto Edit) 开始执行 plan");
                eprintln!("  \x1b[2m(plan mode 下:只读探查 + 拒子代理 spawn + 只能写 .dtcloud-code/plans/*.md)\x1b[0m");
                continue;
            }
            if args.eq_ignore_ascii_case("exit") || args.eq_ignore_ascii_case("done") {
                // Switch to build mode (对标 OpenCode plan_exit tool's "switch
                // to build agent" — here a slash, since ReadOnly can't call tools).
                let preset = dtcloud_code_permission::ModePreset::by_name("build")
                    .expect("build preset always exists");
                current_sandbox_mode = preset.sandbox;
                let gate = build_permission_gate(&config, yolo, preset.approval, preset.sandbox);
                let sb = super::build_sandbox_with_extras(&config, preset.sandbox, &extra_dirs);
                let net = super::build_network_sandbox(&config, preset.sandbox);
                let mut a = agent.lock().await;
                a.set_permission_gate(gate);
                a.set_sandbox(sb);
                a.set_network_sandbox(net);
                drop(a);
                eprintln!(
                    "\x1b[1;36m已切到 build mode → {}  开始执行 plan。用 /mode plan 回切。\x1b[0m",
                    preset.label()
                );
                continue;
            }
            // `/plan <task>` — enter plan mode, then run the agent with the
            // plan system prompt prepended so it surveys + 落盘 the plan file.
            let preset = dtcloud_code_permission::ModePreset::by_name("plan")
                .expect("plan preset always exists");
            current_sandbox_mode = preset.sandbox;
            let gate = build_permission_gate(&config, yolo, preset.approval, preset.sandbox);
            let sb = super::build_sandbox_with_extras(&config, preset.sandbox, &extra_dirs);
            let net = super::build_network_sandbox(&config, preset.sandbox);
            {
                let mut a = agent.lock().await;
                a.set_permission_gate(gate);
                a.set_sandbox(sb);
                a.set_network_sandbox(net);
            }
            eprintln!(
                "\x1b[1;36m已切到 plan mode → {}  探查 + 落盘 plan...\x1b[0m",
                preset.label()
            );
            // Compose the run: plan_prompt as the system-level instruction
            // prefix, then the user's task. The agent runs one turn under the
            // ReadOnly sandbox (+ plans-dir write exception), 落盘 the plan,
            // and tells the user to `/plan exit` when done.
            let now_epoch = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
            let plan_file = dtcloud_code_core::plan::plan_path(&cwd, args, now_epoch);
            let plan_hint = format!(
                "把最终 plan 写到这个文件(用 write_file 工具;plan mode 下该路径可写):\n  {}\n\
                 plan 文件格式见 system 指令。写完 plan 后告诉用户用 `/plan exit` 切到 build mode 开始执行。\n\n\
                 ## 用户任务\n{}",
                plan_file.display(),
                args,
            );
            let run_input = format!(
                "{}\n\n---\n\n{}",
                dtcloud_code_core::plan::plan_prompt(),
                plan_hint,
            );
            let mut a = agent.lock().await;
            let result = a.run(&run_input).await;
            drop(a);
            match result {
                Ok(()) => {
                    eprintln!("{}", dtcloud_code_core::plan::plan_exit_notice(&plan_file));
                }
                Err(dtcloud_code_core::error::CoreError::Cancelled) => {
                    eprintln!("\n\x1b[33m已取消。\x1b[0m");
                }
                Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => {
                    eprintln!("\n\x1b[33m超过最大步数。plan 可能未完整落盘。\x1b[0m");
                }
                Err(e) => {
                    eprintln!("\n\x1b[31mplan 错误:\x1b[0m {e}");
                }
            }
            continue;
        }

        // Handle `/add-dir <path>` — runtime add of a writable directory to
        // the sandbox (multi-root workflow). The path is canonicalised; the
        // access preset is unchanged, so the existing mode is reused.
        if input == "/add-dir" || input.starts_with("/add-dir ") {
            let args = input.strip_prefix("/add-dir").unwrap_or("").trim();
            if args.is_empty() {
                eprintln!("\x1b[1;36m额外可写目录:\x1b[0m");
                if extra_dirs.is_empty() {
                    eprintln!("  (无)");
                } else {
                    for p in &extra_dirs {
                        eprintln!("  - {}", p.display());
                    }
                }
                eprintln!("  用法: /add-dir <path>  (canonicalise 后加入沙箱 allow_write)");
            } else {
                let candidate = std::path::PathBuf::from(args);
                if !candidate.exists() {
                    eprintln!("\x1b[31m路径不存在: {args}\x1b[0m");
                } else if !candidate.is_dir() {
                    eprintln!("\x1b[31m不是目录: {args}\x1b[0m");
                } else {
                    match candidate.canonicalize() {
                        Ok(canonical) => {
                            if extra_dirs.contains(&canonical) {
                                eprintln!(
                                    "\x1b[33m已在额外目录列表中: {}\x1b[0m",
                                    canonical.display()
                                );
                            } else {
                                extra_dirs.push(canonical.clone());
                                let sb = super::build_sandbox_with_extras(
                                    &config,
                                    current_sandbox_mode,
                                    &extra_dirs,
                                );
                                agent.lock().await.set_sandbox(sb);
                                eprintln!(
                                    "\x1b[1;36m已添加额外可写目录 → {}\x1b[0m  ({} 个额外目录)",
                                    canonical.display(),
                                    extra_dirs.len()
                                );
                            }
                        }
                        Err(e) => {
                            eprintln!("\x1b[31mcanonicalize 失败: {e}\x1b[0m");
                        }
                    }
                }
            }
            continue;
        }

        // Handle `/model` — runtime per-request model override (no restart,
        // no provider rebuild). The chosen model must be served by the same
        // endpoint as the active provider; we list `provider_entry.models`
        // as the menu of known siblings.
        if input == "/model" || input.starts_with("/model ") {
            let args = input.strip_prefix("/model").unwrap_or("").trim();
            if args.is_empty() {
                // No arg: show current + available models.
                let current = agent.lock().await.model_override().map(str::to_string);
                let default = provider.name();
                eprintln!("\x1b[1;36m/models:\x1b[0m");
                if let Some(m) = current {
                    eprintln!("  当前: \x1b[33m{m}\x1b[0m  (provider 默认: {default})");
                } else {
                    eprintln!("  当前: \x1b[33m{default}\x1b[0m  (provider 默认)");
                }
                if provider_entry.models.is_empty() {
                    eprintln!("  可选: (provider 未声明 models 列表;可手动 /model <name>)");
                } else {
                    eprintln!("  可选:");
                    for m in &provider_entry.models {
                        eprintln!("    - {m}");
                    }
                }
                eprintln!("  用法: /model <name>  |  /model default  (恢复默认)");
            } else if args == "default" || args == "reset" {
                agent.lock().await.set_model_override(None);
                eprintln!(
                    "\x1b[1;36m模型已恢复为 provider 默认: {}\x1b[0m",
                    provider.name()
                );
            } else {
                agent
                    .lock()
                    .await
                    .set_model_override(Some(args.to_string()));
                eprintln!(
                    "\x1b[1;36m模型已切换 → \x1b[33m{args}\x1b[0m  (provider: {})",
                    provider.name()
                );
            }
            continue;
        }

        // Handle `/effort` — runtime per-request reasoning-effort hint (no
        // restart). Translated per provider: OpenAI-compatible →
        // `reasoning_effort` field; Anthropic → `thinking.budget_tokens`.
        if input == "/effort" || input.starts_with("/effort ") {
            let args = input.strip_prefix("/effort").unwrap_or("").trim();
            if args.is_empty() {
                let current = agent.lock().await.reasoning_effort();
                eprintln!("\x1b[1;36m/effort (reasoning 强度):\x1b[0m");
                match current {
                    Some(e) => eprintln!("  当前: \x1b[33m{}\x1b[0m", e.as_str()),
                    None => eprintln!("  当前: \x1b[33m(provider 默认)\x1b[0m"),
                }
                eprintln!("  可选: low / medium / high");
                eprintln!("  用法: /effort <level>  |  /effort default  (恢复默认)");
            } else if args == "default" || args == "reset" {
                agent.lock().await.set_reasoning_effort(None);
                eprintln!("\x1b[1;36mreasoning effort 已恢复为 provider 默认\x1b[0m");
            } else if let Some(e) = dtcloud_code_core::provider::ReasoningEffort::parse(args) {
                agent.lock().await.set_reasoning_effort(Some(e));
                eprintln!("\x1b[1;36mreasoning effort → \x1b[33m{}\x1b[0m", e.as_str());
            } else {
                eprintln!("\x1b[31m未知 effort: {args}\x1b[0m  可选: low / medium / high");
            }
            continue;
        }

        // Handle `/skill` — list and invoke skills (对标参仓 skill 菜单 UI).
        // Loaded on-the-fly from ~/.dtcloud-code/skills/ and ./.dtcloud-code/skills/.
        if input == "/skill" || input.starts_with("/skill ") {
            let args = input.strip_prefix("/skill").unwrap_or("").trim();
            let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
            registry.load_all();
            if args.is_empty() {
                // List all user-invocable skills.
                let skills = registry.user_invocable();
                if skills.is_empty() {
                    eprintln!("\x1b[33mNo skills installed.\x1b[0m");
                    eprintln!("\x1b[90m  Install skills in ~/.dtcloud-code/skills/<name>/SKILL.md or ./.dtcloud-code/skills/<name>/SKILL.md\x1b[0m");
                } else {
                    eprintln!("\x1b[1;36mAvailable skills:\x1b[0m");
                    for s in &skills {
                        let hint = s.argument_hint.as_deref().unwrap_or("");
                        let hint_fmt = if hint.is_empty() {
                            String::new()
                        } else {
                            format!(" \x1b[33m[{hint}]\x1b[0m")
                        };
                        eprintln!(
                            "  \x1b[1;33m/skill {}\x1b[0m{}  —  {}",
                            s.name, hint_fmt, s.description
                        );
                    }
                    eprintln!("\x1b[90m  Usage: /skill <name> [arguments]\x1b[0m");
                }
                continue;
            }
            // Parse name and optional arguments.
            let (name, skill_args) = match args.find(' ') {
                Some(pos) => (&args[..pos], args[pos + 1..].trim()),
                None => (args, ""),
            };
            match registry.resolve(name, skill_args) {
                Some(resolved) => {
                    let desc = registry
                        .get(name)
                        .map(|s| s.description.as_str())
                        .unwrap_or("");
                    eprintln!("\x1b[1;36mRunning skill: {}\x1b[0m  {}", name, desc);
                    // The resolved template becomes the user's prompt — run it
                    // through the agent as if the user typed it directly.
                    let mut a = agent.lock().await;
                    let result = a.run(&resolved).await;
                    drop(a);
                    match result {
                        Ok(()) => {}
                        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
                            eprintln!("\n\x1b[33m已取消。\x1b[0m");
                            break;
                        }
                        Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => {
                            eprintln!("\n\x1b[33m超过最大步数。\x1b[0m");
                        }
                        Err(e) => {
                            eprintln!("\n\x1b[31m错误:\x1b[0m {e}");
                        }
                    }
                }
                None => {
                    let available: Vec<String> = registry
                        .list()
                        .iter()
                        .map(|s| format!("  {} — {}", s.name, s.description))
                        .collect();
                    if available.is_empty() {
                        eprintln!(
                            "\x1b[31mskill '{}' not found. No skills loaded.\x1b[0m",
                            name
                        );
                    } else {
                        eprintln!(
                            "\x1b[31mskill '{}' not found. Available:\x1b[0m\n{}",
                            name,
                            available.join("\n")
                        );
                    }
                }
            }
            continue;
        }

        // Handle `!cmd` — local shell (对标参仓 `services.rs` `handle_local_shell`).
        // Execute the shell command locally and print output, WITHOUT going through
        // the agent. The output is NOT injected into the conversation — it's a
        // convenience for quick shell checks (like `!ls` or `!cargo check --version`).
        if let Some(cmd) = input.strip_prefix('!') {
            let cmd = cmd.trim();
            if !cmd.is_empty() {
                eprintln!("\x1b[90m$ {cmd}\x1b[0m");
                match tokio::process::Command::new("sh")
                    .arg("-c")
                    .arg(cmd)
                    .output()
                    .await
                {
                    Ok(output) => {
                        if !output.stdout.is_empty() {
                            let s = String::from_utf8_lossy(&output.stdout);
                            eprintln!("{}", s.trim_end());
                        }
                        if !output.stderr.is_empty() {
                            let s = String::from_utf8_lossy(&output.stderr);
                            eprintln!("\x1b[31m{}\x1b[0m", s.trim_end());
                        }
                        if !output.status.success() {
                            eprintln!("\x1b[31mexit code: {}\x1b[0m", output.status);
                        }
                    }
                    Err(e) => {
                        eprintln!("\x1b[31m命令错误: {e}\x1b[0m");
                    }
                }
            }
            continue;
        }

        // Handle slash commands.
        if input.starts_with('/') {
            match handle_slash_command(&input, &mut bg_manager, &agent, &bg_tx).await {
                SlashCommandResult::Continue => continue,
                SlashCommandResult::Quit => break,
            }
        }

        // Run agent.
        let (sid_for_title, _run_errored, run_cancelled) = {
            let mut agent = agent.lock().await;
            let start = std::time::Instant::now();
            let spinner = {
                use std::io::Write;
                let start = start;
                tokio::task::spawn_blocking(move || {
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        let elapsed = start.elapsed();
                        let secs = elapsed.as_secs();
                        let m = secs / 60;
                        let s = secs % 60;
                        let mut stderr = std::io::stderr().lock();
                        let _ = write!(stderr, "\r\x1b[K⏱ 思考中 {:02}:{:02}", m, s);
                        let _ = stderr.flush();
                    }
                })
            };
            let result = agent.run(&input).await;
            spinner.abort();
            let _ = spinner.await;
            let elapsed = start.elapsed();
            let secs = elapsed.as_secs();
            if secs >= 1 {
                let m = secs / 60;
                let s = secs % 60;
                eprintln!("\r\x1b[K✅ 完成（{:02}:{:02}）", m, s);
            } else {
                eprintln!("\r\x1b[K✅ 完成");
            }

            // Collect session_id for title generation before dropping the lock.
            let sid = agent.session_id().to_string();
            let has_exchange = agent.session().messages().len() >= 3
                && !session_titled
                && dtcloud_code_core::session_title::first_exchange_text(
                    agent.session().messages(),
                )
                .is_some();
            drop(agent);

            match result {
                Ok(()) => {
                    let title_sid = if has_exchange { Some(sid) } else { None };
                    (title_sid, false, false)
                }
                Err(dtcloud_code_core::error::CoreError::Cancelled) => (None, false, true),
                Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => {
                    eprintln!("\n\x1b[33m超过最大步数。\x1b[0m");
                    (None, false, false)
                }
                Err(e) => {
                    eprintln!("\n\x1b[31m错误:\x1b[0m {e}");
                    (None, true, false)
                }
            }
        };
        if run_cancelled {
            eprintln!("\n\x1b[33m已取消。\x1b[0m");
            break;
        }
        // Auto-generate session title after the first successful exchange.
        if let Some(sid) = sid_for_title {
            let msgs = agent.lock().await.session().messages().to_vec();
            let convo = dtcloud_code_core::session_title::first_exchange_text(&msgs);
            if let Some(convo) = convo {
                let prompt = dtcloud_code_core::session_title::session_title_prompt(&convo);
                let title_req = dtcloud_code_core::provider::Request {
                    messages: vec![dtcloud_code_core::message::Message::user(&prompt)],
                    tools: std::sync::Arc::new(Vec::new()),
                    model: None,
                    reasoning_effort: None,
                };
                let (tx, mut rx) = tokio::sync::mpsc::channel(4);
                let provider = provider.clone();
                tokio::spawn(async move {
                    match provider.stream(title_req).await {
                        Ok(mut stream) => {
                            while let Some(chunk) = stream.recv().await {
                                if let Ok(dtcloud_code_core::provider::Chunk::TextDelta(t)) = chunk
                                {
                                    let _ = tx.send(t).await;
                                }
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(format!("[title error: {e}]")).await;
                        }
                    }
                });
                let mut title_text = String::new();
                while let Some(delta) = rx.recv().await {
                    title_text.push_str(&delta);
                }
                if let Some(title) =
                    dtcloud_code_core::session_title::sanitize_generated_title(&title_text)
                {
                    let _ = dtcloud_code_core::session_store::set_session_title(&sid, &title);
                }
                session_titled = true;
            }
        }
    }

    Ok(())
}

pub async fn chat_tui(
    model_override: Option<&str>,
    max_steps: Option<u32>,
    _yolo: bool,
    auto: bool,
    resume: Option<&str>,
) -> anyhow::Result<()> {
    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| anyhow::anyhow!("no provider found"))?;

    let provider_cfg = dtcloud_code_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key: provider_entry.api_key.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {e}"))?;
    let provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> =
        std::sync::Arc::from(provider);

    let mut registry = dtcloud_code_core::tool::Registry::new();
    // 档A remote workspace: attach active --remote target to Bash (SSH routing).
    let remote = dtcloud_code_core::remote::active_target();
    for tool in dtcloud_code_tool_builtin::all_builtins(remote) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = std::sync::Arc::new(registry);

    // Session resume: look up the most recent session for this project. If a
    // pointer exists, reuse that id so the agent restores the prior
    // conversation; otherwise mint a fresh one. The TUI loads the message
    // history into the UI after `Agent::new` (see `run_tui`).
    let project_key = std::env::current_dir()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| ".".to_string());
    let session_id = match resume {
        Some(id) => {
            ensure_session_exists(id)?;
            id.to_string()
        }
        None => dtcloud_code_core::session_store::load_last_session(&project_key)
            .unwrap_or_else(dtcloud_code_core::session_store::new_session_id),
    };
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    // Inject the vision-capability notice (mimo `system.ts` parity).
    let vision_notice = super::build_vision_notice(&config, provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    // Inject DTCloud environment context (framework path, addons_ai dir,
    // module reuse index). Non-DTCloud projects: no-op.
    if let Some(ctx) = dtcloud_code_core::dtcloud::build_dtcloud_context() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: config.agent.context_window,
        auto_mode: auto || config.agent.auto_mode,
    };

    crate::tui::app::run_tui(crate::tui::app::TuiConfig {
        provider,
        registry,
        agent_config,
        sandbox: super::build_sandbox(&config, dtcloud_code_permission::SandboxMode::default()),
        network_sandbox: super::build_network_sandbox(&config, dtcloud_code_permission::SandboxMode::default()),
        config,
        yolo: _yolo,
    })
    .await
}

/// Build the `/agent` help text listing both static natives and custom agents
/// loaded from `.dtcloud-code/agents/*.md` (对标 OpenCode `discover` + `draft.list`).
/// Static natives first (build/plan),then custom visible agents(用户扩展)。
fn build_agent_help(custom: &[dtcloud_code_permission::OwnedAgentIdentity]) -> String {
    let mut s = String::from("Available agents (name → mode + sandbox + approval):\n");
    for a in dtcloud_code_permission::AgentIdentity::natives_visible() {
        s.push_str("  /agent ");
        s.push_str(a.name);
        s.push_str("  →  ");
        s.push_str(a.mode.as_str());
        s.push_str(" + ");
        s.push_str(a.preset.sandbox.as_str());
        s.push_str(" + ");
        s.push_str(a.preset.approval.as_str());
        s.push_str("   ");
        s.push_str(a.description);
        s.push('\n');
    }
    // Custom agents from `.dtcloud-code/agents/*.md`(hidden 不进菜单)。
    for a in dtcloud_code_permission::visible_owned(custom) {
        s.push_str("  /agent ");
        s.push_str(&a.name);
        s.push_str("  →  ");
        s.push_str(a.mode.as_str());
        s.push_str(" + ");
        s.push_str(a.preset.sandbox.as_str());
        s.push_str(" + ");
        s.push_str(a.preset.approval.as_str());
        s.push_str("   ");
        if a.description.is_empty() {
            s.push_str("(custom agent)");
        } else {
            s.push_str(&a.description);
        }
        s.push_str("  \x1b[2m(custom)\x1b[0m\n");
    }
    s.push_str("\nSwitch with: /agent <name>   (example: /agent plan)");
    s
}

/// Apply an owned custom agent identity to the running agent — hot-switch
/// the three axes + system prompt + model override + provider isolation.
/// 对标静态 `AgentIdentity` 的 apply 路径但走 owned 字段(String 非 &'static)。
/// 对标参仓 `draft.update(agentID, (agent) => { ... })` 的热替换。
async fn apply_owned_identity(
    ident: &dtcloud_code_permission::OwnedAgentIdentity,
    config: &dtcloud_code_config::Config,
    yolo: bool,
    extra_dirs: &[std::path::PathBuf],
    agent: &std::sync::Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>,
    current_sandbox_mode: &mut dtcloud_code_permission::SandboxMode,
) {
    *current_sandbox_mode = ident.preset.sandbox;
    let gate = build_permission_gate(config, yolo, ident.preset.approval, ident.preset.sandbox);
    let sb = super::build_sandbox_with_extras(config, ident.preset.sandbox, extra_dirs);
    let net = super::build_network_sandbox(config, ident.preset.sandbox);
    let mut a = agent.lock().await;
    a.set_permission_gate(gate);
    a.set_sandbox(sb);
    a.set_network_sandbox(net);
    // Per-agent system prompt override = markdown body of the agent file.
    if let Some(prompt) = &ident.system_prompt {
        a.set_system_prompt(prompt);
    }
    // Per-agent model override.
    a.set_model_override(ident.model_override.clone());
    // Per-agent provider isolation(档B 后续档):按 ident.provider 名查 config
    // provider entry 重建真 provider 实例。未命中或 None 跳过(用当前 provider)。
    if let Some(prov_name) = &ident.provider {
        let new_cfg = config
            .providers
            .iter()
            .find(|p| p.name == *prov_name)
            .map(|p| dtcloud_code_core::provider::ProviderConfig {
                name: p.name.clone(),
                kind: p.kind.clone(),
                base_url: p.base_url.clone(),
                model: p.model.clone(),
                api_key: p.api_key.clone(),
                api_key_env: p.api_key_env.clone(),
                extra: p.extra.clone(),
            });
        match new_cfg {
            Some(cfg) => match dtcloud_code_core::provider::new_provider(cfg) {
                Ok(new_prov) => {
                    let new_prov: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> =
                        std::sync::Arc::from(new_prov);
                    a.set_provider(new_prov);
                    // set_provider 已清 model_override,需重设。
                    a.set_model_override(ident.model_override.clone());
                }
                Err(e) => {
                    eprintln!(
                        "\x1b[31magent 切换失败: provider '{}' 初始化失败: {e}\x1b[0m",
                        prov_name
                    );
                    return;
                }
            },
            None => {
                eprintln!(
                    "\x1b[33m警告: identity '{}' 的 provider '{}' 未在 config 中找到,保留当前 provider\x1b[0m",
                    ident.name, prov_name
                );
            }
        }
    }
    drop(a);
    let desc = if ident.description.is_empty() {
        "custom agent"
    } else {
        &ident.description
    };
    eprintln!("\x1b[1;36magent 已切换 → {}\x1b[0m  ({})", ident.name, desc);
}

/// Build a permission gate from config.
/// `chat` is interactive: an `ask` policy prompts the user (with session-grant
/// memoization). Previously Ask silently allowed, bypassing the policy entirely.
fn build_permission_gate(
    config: &dtcloud_code_config::Config,
    yolo: bool,
    approval_policy: dtcloud_code_permission::ApprovalPolicy,
    sandbox_mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::agent::PermissionGate>> {
    // --yolo / danger-full-access + never: allow everything (no gate).
    if yolo
        || (matches!(
            sandbox_mode,
            dtcloud_code_permission::SandboxMode::DangerFullAccess
        ) && matches!(
            approval_policy,
            dtcloud_code_permission::ApprovalPolicy::Never
        ))
    {
        return None;
    }
    // Dual-axis breakdown (Tier 5A): edit auto + command ask for OnRequest.
    let (mode, edit_mode, bash_mode) = dtcloud_code_permission::resolve_dual_modes(
        approval_policy,
        &config.permissions.edit_mode,
        &config.permissions.command_mode,
    );
    let policy = dtcloud_code_permission::policy_from_config_dual(
        mode,
        edit_mode,
        bash_mode,
        &config.permissions.deny,
        &config.permissions.allow,
        &config.permissions.ask,
    );
    // Interactive: StdinApprover wraps the blocking TTY prompt in
    // spawn_blocking so the tokio runtime is not stalled while we wait for
    // the user's keypress.
    Some(std::sync::Arc::new(
        dtcloud_code_permission::Gate::with_approver(
            policy,
            Some(std::sync::Arc::new(dtcloud_code_permission::StdinApprover)),
        ),
    ))
}
