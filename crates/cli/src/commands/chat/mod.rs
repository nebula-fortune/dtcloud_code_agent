//! Chat command: interactive multi-turn conversation.

use crate::commands::editor::edit_with_external_editor;
use std::io::{self, BufRead, Write};
use std::sync::Arc;

mod handlers;

pub use handlers::{handle_slash_command, SlashCommandResult};

use dtcloud_code_core::error::Result as CoreResult;
use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};

/// Builds a fully-configured REPL agent per session_id (replicates today's
/// `chat()` assembly, incl. git_workflow which serve/feishu factories omit).
pub struct ChatAgentFactory {
    pub provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
    pub system_prompt: String,
    pub yolo: bool,
    pub max_steps: u32,
    pub max_subagent_depth: u32,
    pub context_window: u32,
    pub auto_mode: bool,
    /// Shared usage log handle. Attached via `with_quota_log` so every
    /// `Chunk::Usage` from the provider is appended to
    /// `~/.dtcloud-code/usage.jsonl`. The same handle is also passed to the
    /// `CheckQuota` tool in `setup_provider_and_registry`; sharing keeps the
    /// tool reads and the agent writes hitting the same file.
    pub quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
}

impl AgentFactory for ChatAgentFactory {
    fn build(&self, session_id: &str) -> CoreResult<dtcloud_code_core::agent::Agent> {
        let agent_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: self.max_steps,
            system_prompt: self.system_prompt.clone(),
            session_id: session_id.to_string(),
            max_subagent_depth: self.max_subagent_depth,
            context_window: self.context_window,
            auto_mode: self.auto_mode,
            quota: self.config.quota.clone(),
        };
        let sandbox_mode = dtcloud_code_permission::SandboxMode::default();
        let approval_policy = dtcloud_code_permission::ApprovalPolicy::default();
        let mut agent = dtcloud_code_core::agent::Agent::new(
            self.provider.clone(),
            self.registry.clone(),
            agent_config,
        );
        if let Some(gate) =
            super::build_permission_gate(&self.config, self.yolo, approval_policy, sandbox_mode)
        {
            agent = agent.with_permission_gate_arc(Some(gate));
        }
        agent = agent.with_sandbox(super::build_sandbox(&self.config, sandbox_mode));
        agent =
            agent.with_network_sandbox(super::build_network_sandbox(&self.config, sandbox_mode));
        agent = agent.with_subagent_capability(self.provider.clone(), self.registry.clone());
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        agent = agent.with_git_workflow(std::sync::Arc::new(
            dtcloud_code_core::git_workflow::GitWorkflow::open(&cwd),
        ));
        // Attach the shared usage log so `Chunk::Usage` is appended on every
        // stream. `setup_provider_and_registry` builds the same handle, so
        // `/dev/null` fallback is already applied if HOME is unset.
        agent = agent.with_quota_log(Arc::clone(&self.quota_log));
        Ok(agent)
    }
}

/// REPL state: a per-session pool + the current foreground session id.
pub struct ReplState {
    pub manager: Arc<SessionManager>,
    pub current_sid: Arc<tokio::sync::Mutex<String>>,
    /// Cheap-cloned config; used by `/usage` to read `[quota.*]`.
    pub config: Arc<dtcloud_code_config::Config>,
}

impl ReplState {
    /// The foreground agent (routed by current_sid; built+revived on first use).
    pub async fn fg_agent(
        &self,
    ) -> CoreResult<Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>> {
        let sid = self.current_sid.lock().await.clone();
        self.manager.get_or_create(&sid).await
    }
    /// Switch foreground to an existing session id (/resume).
    pub async fn set_foreground(&self, id: &str) {
        *self.current_sid.lock().await = id.to_string();
    }
}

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

struct SessionManagerConfig {
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    registry: Arc<dtcloud_code_core::tool::Registry>,
    config: Arc<dtcloud_code_config::Config>,
    system_prompt: String,
    yolo: bool,
    max_steps: Option<u32>,
    auto: bool,
    quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
}

fn build_session_manager(options: SessionManagerConfig) -> SessionManager {
    let SessionManagerConfig {
        provider,
        registry,
        config,
        system_prompt,
        yolo,
        max_steps,
        auto,
        quota_log,
    } = options;
    let factory = Arc::new(ChatAgentFactory {
        provider,
        registry,
        config: Arc::clone(&config),
        system_prompt,
        yolo,
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: config.agent.context_window,
        auto_mode: auto || config.agent.auto_mode,
        quota_log,
    });
    SessionManager::with_max_sessions(factory, 32)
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

    // Shared agent prelude (see `commands::setup_provider_and_registry`).
    let setup =
        super::setup_provider_and_registry(&config, dtcloud_code_core::remote::active_target())
            .await?;
    let provider = setup.provider;
    let registry = setup.registry;
    let provider_entry = setup.provider_entry;
    let quota_log = setup.quota_log;
    let config = Arc::new(config);

    // System prompt (vision notice + DTCloud context) — built once, shared by
    // every session's agent via the factory.
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    let vision_notice = super::build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    if let Some(ctx) =
        tokio::task::spawn_blocking(dtcloud_code_core::dtcloud::build_dtcloud_context)
            .await
            .ok()
            .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }

    let manager = build_session_manager(SessionManagerConfig {
        provider: provider.clone(),
        registry: registry.clone(),
        config: Arc::clone(&config),
        system_prompt,
        yolo,
        max_steps,
        auto,
        quota_log: Arc::clone(&quota_log),
    });

    // Initial foreground session: resume id, else fresh.
    let initial_sid = match resume {
        Some(id) => {
            ensure_session_exists(id)?;
            id.to_string()
        }
        None => dtcloud_code_core::session_store::new_session_id(),
    };
    run_repl(manager, initial_sid, config, provider, provider_entry, yolo).await
}

async fn run_repl(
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
    eprintln!("\x1b[1m很高兴见到你！\x1b[0m我是 \x1b[1;36mDTCloud 编程智能体\x1b[0m，一个专注于 \x1b[1;33mDTCloud 框架\x1b[0m 开发的智能体。");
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
        let last_run_age = tokio::task::spawn_blocking(move || {
            dtcloud_code_core::session_store::last_session_epoch_for_prefix(
                dtcloud_code_core::distill::AUTO_DISTILL_ID_PREFIX,
            )
        })
        .await
        .ok()
        .flatten()
        .map(|ep| {
            let elapsed = now_epoch.saturating_sub(ep).max(0);
            (elapsed / secs_per_day) as u32
        });
        let earliest_age =
            tokio::task::spawn_blocking(dtcloud_code_core::session_store::earliest_session_epoch)
                .await
                .ok()
                .flatten()
                .map(|ep| {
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
                    // Fresh session so the background distill runs decoupled
                    // from the foreground (doesn't block the REPL, doesn't
                    // pollute the main conversation).
                    match state.manager.create_new().await {
                        Ok((_id, bg_agent)) => {
                            let id = bg_manager.spawn(task, bg_agent, bg_tx.clone());
                            eprintln!(
                            "\x1b[1;36m[auto-distill bg #{id} spawned]\x1b[0m \x1b[2m(interval {}d, 后台回顾近期工作流并打包高置信度候选为 skill/command;用 /bg list 查进度,改 [distill].auto=false 可关)\x1b[0m",
                            config.distill.interval_days
                        );
                        }
                        Err(e) => eprintln!("\x1b[31mauto-distill 创建会话失败: {e}\x1b[0m"),
                    }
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
                        Some(ident) if !ident.hidden => match state.fg_agent().await {
                            Ok(fg) => {
                                apply_owned_identity(
                                    ident,
                                    &config,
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
                let gate = build_permission_gate(&config, yolo, preset.approval, preset.sandbox);
                let sb = super::build_sandbox_with_extras(&config, preset.sandbox, &extra_dirs);
                let net = super::build_network_sandbox(&config, preset.sandbox);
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
            let gate = build_permission_gate(&config, yolo, preset.approval, preset.sandbox);
            let sb = super::build_sandbox_with_extras(&config, preset.sandbox, &extra_dirs);
            let net = super::build_network_sandbox(&config, preset.sandbox);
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
                                let sb = super::build_sandbox_with_extras(
                                    &config,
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
            match registry.resolve_async(name, skill_args).await {
                Some(resolved) => {
                    let desc = registry
                        .get(name)
                        .map(|s| s.description.as_str())
                        .unwrap_or("");
                    eprintln!("\x1b[1;36mRunning skill: {}\x1b[0m  {}", name, desc);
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
                    let _ = write!(stderr, "\r\x1b[K⏱ 思考中 {:02}:{:02}", m, s);
                    let _ = stderr.flush();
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

    // Shared agent prelude (see `commands::setup_provider_and_registry`).
    let setup =
        super::setup_provider_and_registry(&config, dtcloud_code_core::remote::active_target())
            .await?;
    let provider = setup.provider;
    let registry = setup.registry;
    let provider_entry = setup.provider_entry;
    let quota_log = setup.quota_log;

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
    let vision_notice = super::build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    // Inject DTCloud environment context (framework path, addons_ai dir,
    // module reuse index). Non-DTCloud projects: no-op.
    if let Some(ctx) =
        tokio::task::spawn_blocking(dtcloud_code_core::dtcloud::build_dtcloud_context)
            .await
            .ok()
            .flatten()
    {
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
        quota: config.quota.clone(),
    };

    crate::tui::app::run_tui(crate::tui::app::TuiConfig {
        provider,
        registry,
        agent_config,
        sandbox: super::build_sandbox(&config, dtcloud_code_permission::SandboxMode::default()),
        network_sandbox: super::build_network_sandbox(
            &config,
            dtcloud_code_permission::SandboxMode::default(),
        ),
        config,
        yolo: _yolo,
        quota_log,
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
                model_alias: p.model_alias.clone(),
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

/// Drain an `mpsc::Receiver<String>` for accumulated text with a hard deadline.
///
/// Background-context: `chat()` spawns a fire-and-forget task that streams
/// LLM chunks into the receiver. If the provider hangs (network stall,
/// server keeps the connection open without sending), the original
/// `while let Some(delta) = rx.recv().await` loop would block the chat
/// path forever. Wrapping it in `tokio::time::timeout` lets us abandon
/// the wait and continue with whatever (possibly empty) prefix we have.
///
/// On timeout: returns the partial buffer and logs a `tracing::warn!`.
/// The chat loop tolerates an empty title — see
/// `session_title::sanitize_generated_title`, which already returns
/// `None` for short/empty input.
///
/// `context` is included in the warn log so multiple call-sites can be
/// disambiguated in production logs.
async fn drain_title_with_timeout(
    mut rx: tokio::sync::mpsc::Receiver<String>,
    timeout: std::time::Duration,
    context: &str,
) -> String {
    let mut buf = String::new();
    let drain = async {
        while let Some(delta) = rx.recv().await {
            buf.push_str(&delta);
        }
    };
    match tokio::time::timeout(timeout, drain).await {
        Ok(()) => buf,
        Err(_) => {
            tracing::warn!(
                context,
                timeout_secs = timeout.as_secs(),
                "title generation timed out"
            );
            buf
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::provider::MockProvider;
    use dtcloud_code_core::quota_log::UsageLog;
    use dtcloud_code_core::session_manager::AgentFactory;
    use dtcloud_code_core::tool::Registry;

    /// Bug C1 regression: `ChatAgentFactory::build` must attach the shared
    /// `quota_log` (no longer constructing a fresh one). Before the fix the
    /// factory opened a brand-new `UsageLog` from `default_path()` which
    /// happened to match what `setup_provider_and_registry` gave the
    /// `CheckQuota` tool, so chat happened to work — but the path is now
    /// shared, so any future divergence between the two can't silently
    /// disconnect the tool from the agent's writes.
    #[test]
    fn chat_factory_attaches_shared_quota_log() {
        let provider: Arc<dyn dtcloud_code_core::provider::Provider> =
            Arc::new(MockProvider::new("mock", "mock-model"));
        let registry = Arc::new(Registry::new());
        let config = Arc::new(dtcloud_code_config::Config::default());
        let quota_log = Arc::new(UsageLog::open(std::path::PathBuf::from("/dev/null")));
        let factory = ChatAgentFactory {
            provider: provider.clone(),
            registry,
            config,
            system_prompt: String::new(),
            yolo: true,
            max_steps: 1,
            max_subagent_depth: 0,
            context_window: 0,
            auto_mode: false,
            quota_log: Arc::clone(&quota_log),
        };
        let agent = factory.build("session-1").expect("build");
        let attached = agent
            .quota_log()
            .expect("ChatAgentFactory::build must attach quota_log");
        assert!(
            Arc::ptr_eq(attached, &quota_log),
            "factory must share the same Arc<UsageLog> handle (Bug C1)"
        );
    }

    /// I12 regression: `drain_title_with_timeout` must abandon the wait
    /// and return the partial buffer when the deadline fires — otherwise a
    /// hung provider stream would block the welcome-title path forever.
    #[tokio::test(start_paused = true)]
    async fn drain_title_returns_when_sender_closes_normally() {
        // Happy path: sender sends a few deltas, then drops tx → receiver
        // gets None → drain returns the concatenated buffer inside the
        // timeout window.
        let (tx, rx) = tokio::sync::mpsc::channel::<String>(4);
        tx.send("hello".into()).await.unwrap();
        tx.send(" world".into()).await.unwrap();
        drop(tx);

        let started = std::time::Instant::now();
        let text =
            drain_title_with_timeout(rx, std::time::Duration::from_secs(15), "test").await;
        let elapsed = started.elapsed();

        assert_eq!(text, "hello world");
        // Paused clock + normal close should return well before 15s of
        // simulated time.
        assert!(
            elapsed < std::time::Duration::from_secs(15),
            "normal close should return immediately, not wait for timeout"
        );
    }

    /// Hung-stream regression: the sender emits one chunk, then never
    /// closes the channel. The drain must time out (not loop forever)
    /// and return the partial buffer.
    #[tokio::test(start_paused = true)]
    async fn drain_title_aborts_on_hung_sender() {
        let (tx, rx) = tokio::sync::mpsc::channel::<String>(4);
        tx.send("partial".into()).await.unwrap();
        // Intentionally keep `tx` alive — recv() will block forever
        // without timeout wrapping.

        let started = std::time::Instant::now();
        let text =
            drain_title_with_timeout(rx, std::time::Duration::from_secs(1), "hung").await;
        let elapsed = started.elapsed();

        // Partial prefix preserved.
        assert_eq!(text, "partial");
        // Paused clock: the function only "elapses" real time after we
        // advance the runtime. We advanced it by sleeping 16s of virtual
        // time inside the helper (the 1s timeout fires after clock +
        // 1s). With paused clock this returns the moment the timeout
        // would fire, but the runtime still needs to be driven — so
        // elapsed should be at most a few ms of wall time.
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "hung drain must return quickly (wall time), got {elapsed:?}"
        );
        // Cleanup: drop the lingering tx so the test runtime can exit.
        drop(tx);
    }
}
