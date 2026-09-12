//! Chat REPL: read-eval-print loop for `dtcode chat`.
//!
//! Extracted from `commands/chat/mod.rs` (round-5 split).

use super::*;

pub(super) async fn run_repl(
    manager: SessionManager,
    initial_sid: String,
    config: Arc<dtcloud_code_config::Config>,
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    provider_entry: dtcloud_code_config::ProviderEntry,
    yolo: bool,
) -> anyhow::Result<()> {
    let manager = Arc::new(manager);

    let state = Arc::new(ReplState {
        manager: manager.clone(),
        current_sid: Arc::new(tokio::sync::Mutex::new(initial_sid.clone())),
        config: Arc::clone(&config),
        loop_state: Arc::new(dtcloud_code_core::loop_mode::LoopHandle::default()),
    });
    // Prime the foreground agent (build + revive history) so the welcome/title
    // path has it ready; errors here are non-fatal.
    let _ = state.fg_agent().await;

    // Cancel: a shared mutable slot holding the current foreground agent's
    // token, refreshed each loop iteration so Ctrl-C works across /clear
    // switches. `cancel_token()` lives on `Agent`, so we lock to read it.
    let initial_cancel = match state.fg_agent().await {
        Ok(a) => a.lock().await.cancel_token(),
        Err(_) => tokio_util::sync::CancellationToken::new(),
    };
    let current_cancel: Arc<std::sync::Mutex<tokio_util::sync::CancellationToken>> =
        Arc::new(std::sync::Mutex::new(initial_cancel));
    let cancel = tokio_util::sync::CancellationToken::new();
    let cancel_clone = cancel.clone();
    let cc_for_handler = current_cancel.clone();
    ctrlc::set_handler(move || {
        cancel_clone.cancel();
        if let Ok(t) = cc_for_handler.lock() {
            t.cancel();
        }
    })?;

    // Background session manager + completion notifications.
    let mut bg_manager = dtcloud_code_core::bg_session::BgManager::new();
    let (bg_tx, mut bg_rx) =
        tokio::sync::mpsc::unbounded_channel::<(usize, dtcloud_code_core::bg_session::BgStatus)>();

    // Print welcome.
    eprintln!("\x1b[1m你好！👋\x1b[0m");
    eprintln!("\x1b[1m很高兴见到你！\x1b[0m我是 \x1b[1;36mDTCode\x1b[0m，一个专注于 \x1b[1;33mDTCloud 框架\x1b[0m 开发的智能体。");
    eprintln!();
    eprintln!("我可以帮你完成以下工作：");
    eprintln!(
        "  \x1b[32m🚀\x1b[0m \x1b[1mDTCloud 模块开发\x1b[0m — 模型定义、视图创建、向导、报表等"
    );
    eprintln!("  \x1b[32m🐍\x1b[0m \x1b[1mPython 编码\x1b[0m — 遵循 PEP8 和 DTCloud 开发规范");
    eprintln!("  \x1b[32m🎨\x1b[0m \x1b[1m前端开发\x1b[0m — OWL/JavaScript、QWeb/XML 模板、CSS");
    eprintln!("  \x1b[32m🔧\x1b[0m \x1b[1m代码审查与优化\x1b[0m — 确保代码质量和性能");
    eprintln!("  \x1b[32m📐\x1b[0m \x1b[1m架构设计\x1b[0m — 模块划分、继承关系、安全权限");
    eprintln!();
    eprintln!("请随时告诉我你的需求，我会全力协助！\x1b[1m有什么我可以帮你开始的吗？\x1b[0m\n");

    // ── 阶段 48：启动横幅显示能力体系状态 ──
    // 让用户启动就知道：能力路由/降级链/校准是否启用、候选模型池。
    // 全部关闭或单 provider 时显示简洁提示（不刷屏）。
    let config = &state.config;
    let router_on = config.capabilities.router_enabled;
    let fallback_on = config.fallback.enabled;
    let calibration_on = config.capabilities.calibration_enabled;
    let n_models = config.providers.len();
    let any_feature = router_on || fallback_on || calibration_on;
    if any_feature && n_models > 0 {
        eprintln!(
            "\x1b[2m🧠 能力体系: 路由={} 降级={} 校准={}  候选 {n_models} 个模型\x1b[0m",
            if router_on { "✅" } else { "❌" },
            if fallback_on { "✅" } else { "❌" },
            if calibration_on { "✅" } else { "❌" },
        );
        // 列出候选池（仅 router_enabled 时有意义，一行内紧凑展示）
        if router_on {
            let mut tags: Vec<String> = Vec::new();
            for p in &config.providers {
                let tag = match dtcloud_code_core::capabilities::preset_capabilities(&p.model) {
                    Some(c) => format!("{}:{}", p.name, c.max_tier),
                    None => format!("{}:?", p.name),
                };
                tags.push(tag);
            }
            eprintln!("\x1b[2m    候选: {}\x1b[0m", tags.join(" · "));
        }
        eprintln!();
    }

    // Auto-distill trigger (对标 MiMo `auto-dream.ts` `shouldAutoDistill`).
    // One-shot check at session start: shared between chat REPL and the
    // TUI via `commands::auto_distill::check_and_record_auto_distill`.
    // The helper stamps the metadata file BEFORE handing off, so a
    // session crash mid-spawn can't double-fire next launch.
    let now_secs: i64 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let outcome = crate::commands::auto_distill::check_and_record_auto_distill(now_secs).await;
    match outcome {
        crate::commands::auto_distill::AutoDistillOutcome::Spawn {
            interval_days,
            task,
            ..
        } => {
            if !bg_manager.is_full() {
                // Fresh session so the background distill runs decoupled
                // from the foreground (doesn't block the REPL, doesn't
                // pollute the main conversation).
                match state.manager.create_new().await {
                    Ok((_id, bg_agent)) => {
                        let id = bg_manager.spawn(task, bg_agent, bg_tx.clone());
                        eprintln!(
                            "\x1b[1;36m[auto-distill bg #{id} spawned]\x1b[0m \x1b[2m(interval {interval_days}d, 后台回顾近期工作流并打包高置信度候选为 skill/command;用 /bg list 查进度,改 [distill].auto=false 可关)\x1b[0m"
                        );
                    }
                    Err(e) => eprintln!("\x1b[31mauto-distill 创建会话失败: {e}\x1b[0m"),
                }
            }
        }
        crate::commands::auto_distill::AutoDistillOutcome::Skip(reason) => {
            // Only print skip messages when the user explicitly turned
            // auto on — silently skipping a "default off" path would
            // be noise. The `auto disabled` reason here usually means
            // `config.distill.auto = false`, so we don't print.
            if !reason.contains("auto disabled") {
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

        // Handle `/new` — 切换到一个全新的前台会话 ID（创建空会话，不像
        // `/resume` 是载入历史）。`/clear` 只清消息不改 SID，所以用户在不
        // 退出程序的情况下没法换 SID——`/new` 补这个 UX 缺口。
        if input == "/new" || input.starts_with("/new ") {
            // 先记下旧 SID（被覆盖前），方便提示用户用 /resume 恢复。
            let prev_sid = state.current_sid.lock().await.clone();
            let new_sid = dtcloud_code_core::session_store::new_session_id();
            *state.current_sid.lock().await = new_sid.clone();
            // 预热空 Agent，让下一条消息直接拿到（与启动时的 prime 行为一致）。
            if let Err(e) = state.fg_agent().await {
                eprintln!("\x1b[31m{e}\x1b[0m");
                continue;
            }
            eprintln!(
                "\x1b[36m已切换到新会话 {}\x1b[0m（之前的会话用 /resume {} 恢复）",
                new_sid.chars().take(16).collect::<String>(),
                prev_sid.chars().take(16).collect::<String>()
            );
            continue;
        }

        // Handle `/mode` — runtime hot-switch of sandbox+approval (no restart).
        // Intercepted before the generic slash dispatcher because it needs the
        // `config` + `build_*` helpers that live in this module.
        if input == "/mode" || input.starts_with("/mode ") {
            let args = input.strip_prefix("/mode").unwrap_or("").trim();
            match dtcloud_code_permission::parse_mode_command(args) {
                Ok(Some(preset)) => {
                    current_sandbox_mode = preset.sandbox;
                    let gate = build_permission_gate(config, yolo, preset.approval, preset.sandbox);
                    let sb = super::super::build_sandbox_with_extras(
                        config,
                        preset.sandbox,
                        &extra_dirs,
                    );
                    let net = super::super::build_network_sandbox(config, preset.sandbox);
                    {
                        let fg = match state.fg_agent().await {
                            Ok(a) => a,
                            Err(e) => {
                                eprintln!("\x1b[31m{e}\x1b[0m");
                                continue;
                            }
                        };
                        let mut a = fg.lock().await;
                        a.set_permission_gate(gate);
                        a.set_sandbox(sb);
                        a.set_network_sandbox(net);
                    }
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
                        config,
                        yolo,
                        identity.preset.approval,
                        identity.preset.sandbox,
                    );
                    let sb = super::super::build_sandbox_with_extras(
                        config,
                        identity.preset.sandbox,
                        &extra_dirs,
                    );
                    let net = super::super::build_network_sandbox(config, identity.preset.sandbox);
                    let fg = match state.fg_agent().await {
                        Ok(a) => a,
                        Err(e) => {
                            eprintln!("\x1b[31m{e}\x1b[0m");
                            continue;
                        }
                    };
                    let mut a = fg.lock().await;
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
                                    model_alias: p.model_alias.clone(),
                                    compat: p.compat.clone(),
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
                                        "\x1b[31magent 切换失败: provider '{prov_name}' 初始化失败: {e}\x1b[0m"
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
                        Some(ident) if !ident.hidden => match state.fg_agent().await {
                            Ok(fg) => {
                                apply_owned_identity(
                                    ident,
                                    config,
                                    yolo,
                                    &extra_dirs,
                                    &fg,
                                    &mut current_sandbox_mode,
                                )
                                .await;
                            }
                            Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
                        },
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
                let gate = build_permission_gate(config, yolo, preset.approval, preset.sandbox);
                let sb =
                    super::super::build_sandbox_with_extras(config, preset.sandbox, &extra_dirs);
                let net = super::super::build_network_sandbox(config, preset.sandbox);
                let fg = match state.fg_agent().await {
                    Ok(a) => a,
                    Err(e) => {
                        eprintln!("\x1b[31m{e}\x1b[0m");
                        continue;
                    }
                };
                let mut a = fg.lock().await;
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
            let gate = build_permission_gate(config, yolo, preset.approval, preset.sandbox);
            let sb = super::super::build_sandbox_with_extras(config, preset.sandbox, &extra_dirs);
            let net = super::super::build_network_sandbox(config, preset.sandbox);
            {
                let fg = match state.fg_agent().await {
                    Ok(a) => a,
                    Err(e) => {
                        eprintln!("\x1b[31m{e}\x1b[0m");
                        continue;
                    }
                };
                let mut a = fg.lock().await;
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
            let fg = match state.fg_agent().await {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("\n\x1b[31m错误:\x1b[0m {e}");
                    continue;
                }
            };
            let mut a = fg.lock().await;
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
                                let sb = super::super::build_sandbox_with_extras(
                                    config,
                                    current_sandbox_mode,
                                    &extra_dirs,
                                );
                                let fg = match state.fg_agent().await {
                                    Ok(a) => a,
                                    Err(e) => {
                                        eprintln!("\x1b[31m{e}\x1b[0m");
                                        continue;
                                    }
                                };
                                fg.lock().await.set_sandbox(sb);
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
            let fg = match state.fg_agent().await {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("\x1b[31m{e}\x1b[0m");
                    continue;
                }
            };
            if args.is_empty() {
                // No arg: show current + available models.
                let current = fg.lock().await.model_override().map(str::to_string);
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
                fg.lock().await.set_model_override(None);
                eprintln!(
                    "\x1b[1;36m模型已恢复为 provider 默认: {}\x1b[0m",
                    provider.name()
                );
            } else {
                fg.lock().await.set_model_override(Some(args.to_string()));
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
            let fg = match state.fg_agent().await {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("\x1b[31m{e}\x1b[0m");
                    continue;
                }
            };
            if args.is_empty() {
                let current = fg.lock().await.reasoning_effort();
                eprintln!("\x1b[1;36m/effort (reasoning 强度):\x1b[0m");
                match current {
                    Some(e) => eprintln!("  当前: \x1b[33m{}\x1b[0m", e.as_str()),
                    None => eprintln!("  当前: \x1b[33m(provider 默认)\x1b[0m"),
                }
                eprintln!("  可选: low / medium / high");
                eprintln!("  用法: /effort <level>  |  /effort default  (恢复默认)");
            } else if args == "default" || args == "reset" {
                fg.lock().await.set_reasoning_effort(None);
                eprintln!("\x1b[1;36mreasoning effort 已恢复为 provider 默认\x1b[0m");
            } else if let Some(e) = dtcloud_code_core::provider::ReasoningEffort::parse(args) {
                fg.lock().await.set_reasoning_effort(Some(e));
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
            // /skill 在 run() 之外执行，需手动纳入 SESSION_ID task_local
            // 作用域，使 `${CLAUDE_SESSION_ID}` 替换读到当前前台会话。
            let sid = state.current_sid.lock().await.clone();
            match dtcloud_code_core::SESSION_ID
                .scope(sid, registry.resolve_async(name, skill_args))
                .await
            {
                Some(resolved) => {
                    let desc = registry
                        .get(name)
                        .map(|s| s.description.as_str())
                        .unwrap_or("");
                    eprintln!("\x1b[1;36mRunning skill: {name}\x1b[0m  {desc}");
                    // The resolved template becomes the user's prompt — run it
                    // through the agent as if the user typed it directly.
                    let fg = match state.fg_agent().await {
                        Ok(a) => a,
                        Err(e) => {
                            eprintln!("\n\x1b[31m错误:\x1b[0m {e}");
                            continue;
                        }
                    };
                    let mut a = fg.lock().await;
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
                        eprintln!("\x1b[31mskill '{name}' not found. No skills loaded.\x1b[0m");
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
            match handle_slash_command(&input, &mut bg_manager, &state, &bg_tx).await {
                SlashCommandResult::Continue => continue,
                SlashCommandResult::Quit => break,
            }
        }

        // Run agent.
        let (sid_for_title, _run_errored, run_cancelled) = {
            let fg = match state.fg_agent().await {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("\n\x1b[31m错误:\x1b[0m {e}");
                    continue;
                }
            };
            let mut agent = fg.lock().await;
            // Refresh the Ctrl-C slot to this turn's agent token so Ctrl-C
            // always targets the live foreground (correct across /clear switches).
            if let Ok(mut slot) = current_cancel.lock() {
                *slot = agent.cancel_token();
            }
            let start = std::time::Instant::now();
            let spinner = {
                use std::io::Write;
                tokio::task::spawn_blocking(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let elapsed = start.elapsed();
                    let secs = elapsed.as_secs();
                    let m = secs / 60;
                    let s = secs % 60;
                    let mut stderr = std::io::stderr().lock();
                    let _ = write!(stderr, "\r\x1b[K⏱ 思考中 {m:02}:{s:02}");
                    let _ = stderr.flush();
                })
            };
            // 阶段 38：识别用户输入里的图片路径，自动带 Attachment 走 vision 路径。
            // 策略：扫描 input 里的空白分隔 token，若某 token 是存在的本地图片
            // 文件（扩展名 png/jpg/jpeg/gif/webp），把它从纯文本 input 里剔除，
            // 构造带 Attachment 的 user 消息 push 进 session，改用 run_with_attachments。
            let image_exts = ["png", "jpg", "jpeg", "gif", "webp"];
            let (clean_input, image_paths) = extract_image_paths(&input, &image_exts);
            let text_input = if image_paths.is_empty() {
                input.as_str()
            } else {
                clean_input.as_str()
            };
            let workspace =
                std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
            let expanded_input =
                dtcloud_code_core::file_context::expand_file_references(text_input, &workspace);
            let result = if image_paths.is_empty() {
                // 无图片附件——走原有 run 路径（零开销透传）
                agent.run(&expanded_input).await
            } else {
                // 有图片附件——push 带附件消息后走 run_with_attachments
                eprintln!(
                    "\x1b[2m  📎 检测到 {} 张图片，切换 vision 路径\x1b[0m",
                    image_paths.len()
                );
                let msg = dtcloud_code_core::message::Message::user_with_images(
                    &expanded_input,
                    image_paths,
                );
                agent.push_user_message(msg);
                agent.run_with_attachments(&expanded_input).await
            };
            spinner.abort();
            let _ = spinner.await;
            let elapsed = start.elapsed();
            let secs = elapsed.as_secs();
            if secs >= 1 {
                let m = secs / 60;
                let s = secs % 60;
                eprintln!("\r\x1b[K✅ 完成（{m:02}:{s:02}）");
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
            let fg = match state.fg_agent().await {
                Ok(a) => a,
                Err(_) => continue,
            };
            let msgs = fg.lock().await.session().messages().to_vec();
            let convo = dtcloud_code_core::session_title::first_exchange_text(&msgs);
            if let Some(convo) = convo {
                let prompt = dtcloud_code_core::session_title::session_title_prompt(&convo);
                let title_req = dtcloud_code_core::provider::Request {
                    messages: std::sync::Arc::new(vec![dtcloud_code_core::message::Message::user(
                        &prompt,
                    )]),
                    tools: std::sync::Arc::new(Vec::new()),
                    model: None,
                    reasoning_effort: None,
                };
                let (tx, rx) = tokio::sync::mpsc::channel(4);
                let provider = provider.clone();
                // Title-generation runs alongside the main TUI loop and is
                // fire-and-forget — pass a fresh CancellationToken so the
                // title stream doesn't share cancellation semantics with the
                // main agent's user-driven Ctrl-C token.
                let title_cancel = tokio_util::sync::CancellationToken::default();
                tokio::spawn(async move {
                    match provider.stream(title_req, title_cancel).await {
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
                let title_text = drain_title_with_timeout(
                    rx,
                    std::time::Duration::from_secs(15),
                    "session_title",
                )
                .await;
                if let Some(title) =
                    dtcloud_code_core::session_title::sanitize_generated_title(&title_text)
                {
                    let _ = tokio::task::spawn_blocking(move || {
                        dtcloud_code_core::session_store::set_session_title(&sid, &title)
                    })
                    .await;
                }
                session_titled = true;
            }
        }
    }

    // LSP 池收口：REPL 退出前优雅关全部 server 子进程（防孤儿泄漏）。
    dtcloud_code_tool_builtin::shutdown_lsp_pool().await;
    Ok(())
}

/// 阶段 38：从用户输入里提取图片文件路径。
///
/// 扫描空白分隔的 token，若某 token 是存在的本地文件且扩展名匹配图片格式，
/// 把它从 input 里剔除并收集到 image_paths。
///
/// 策略权衡：
/// - 只识别"存在的本地文件"——避免把 "code.png" 这种代码引用误判成图片
/// - 扩展名白名单：png/jpg/jpeg/gif/webp（主流图片格式）
/// - 剔除后 clean_input 保留剩余文本（用户可能同时问了问题 + 贴了路径）
fn extract_image_paths(input: &str, exts: &[&str]) -> (String, Vec<String>) {
    let mut image_paths = Vec::new();
    let mut remaining: Vec<&str> = Vec::new();
    for token in input.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        let is_image = exts.iter().any(|e| lower.ends_with(&format!(".{e}")))
            && std::path::Path::new(token).exists();
        if is_image {
            image_paths.push(token.to_string());
        } else {
            remaining.push(token);
        }
    }
    let clean_input = remaining.join(" ");
    (clean_input, image_paths)
}
