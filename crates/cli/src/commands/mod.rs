//! CLI subcommand implementations.

use std::path::Path;

pub mod acp_serve;
pub(crate) mod attach;
pub mod auto_distill;
pub(crate) mod automation_api;
pub(crate) mod bg_api;
mod builders;
pub mod chat;
pub mod config_cmd;
pub mod doctor;
pub mod editor;
pub mod feishu;
pub mod fs_cache;
pub mod init;
pub mod login;
pub mod mcp_cmd;
pub mod mcp_serve;
pub mod mcp_token_source;
pub mod memory_cmd;
pub mod model_api;
pub mod models_cmd;

/// 长期记忆注入块（G1 接线）：MEMORY 摘要 + 最近条目。
/// 无记忆返回 None；读失败静默 None（记忆是增强，不阻塞启动）。
pub fn memory_injection_block() -> Option<String> {
    let mem = dtcloud_code_memory::Memory::load();
    dtcloud_code_memory::consolidate::injection_summary(&mem)
}
pub mod daemon;
pub mod plugin;
pub mod plugin_tools;
mod prompts;
mod provider_setup;
pub mod run;
pub mod self_update;
pub mod serve;
pub mod serve_panels;
pub mod setup;
pub(crate) mod slash_catalog;
pub mod task_run;
pub mod trust_cmd;
pub mod turn_hub;
pub mod update;
pub mod webui_cmd;
pub mod wecom;
pub mod wizard;

// 拆出模块的条目按原路径 re-export，调用方无需改动。
pub use builders::*;
pub use prompts::*;
pub use provider_setup::*;

pub async fn setup() -> anyhow::Result<()> {
    // Prefer the new 3-step wizard (language + provider preset + confirm),
    // which supersedes the legacy single-question config::loader::setup_wizard.
    crate::commands::wizard::first_run_wizard()
        .map_err(|e| anyhow::anyhow!("setup failed: {e}"))?;
    Ok(())
}
/// Configuration for a non-interactive run.
pub struct RunConfig<'a> {
    pub prompt: &'a str,
    pub model_override: Option<&'a str>,
    pub max_steps: Option<u32>,
    pub yolo: bool,
    pub auto: bool,
    pub use_planner: bool,
    pub sandbox_mode: dtcloud_code_permission::SandboxMode,
    pub approval_policy: dtcloud_code_permission::ApprovalPolicy,
    /// Goal Mode selection. See [`GoalSelection`] for the create-vs-resume
    /// contract — replaces the old `Option<String>` sentinel where the
    /// literal `"new"` was overloaded to mean "create".
    pub goal: Option<GoalSelection>,
    /// 显式预算重算（`--budget-reset`，batch13 RFC D5）：resume 前清零该
    /// goal 的累计与 handoff note、回到 Active——预算耗尽拦截面只认这条
    /// 逃生门。对新建 goal 无意义（忽略）。
    pub budget_reset: bool,
    /// Headless 输出格式。`Json`/`StreamJson` 会给 agent 挂 StreamEvent 通道
    /// （挂上即抑制 turn 循环的 stdout 直印，见 `agent::swap_chunk_sender`）。
    pub output_format: OutputFormat,
    /// 续跑的既有会话 id（headless 会话链）；None = 新会话。
    pub resume_session: Option<&'a str>,
    /// 自动续跑本项目最近一次会话（`--continue`）。与 `resume_session`
    /// 互斥（run 内校验）。
    pub continue_session: bool,
    /// 最终回复正文写入该文件（`-o`，codex exec 惯例）。仅 headless 格式。
    pub output_file: Option<&'a str>,
    /// workspace-write 沙箱下额外可写目录（`--add-dir`，可重复）。
    pub add_dirs: &'a [String],
}

/// prompt 位置参数的 `-` 占位符：从 stdin 读入任务文本
/// （`echo "task" | dtcode run -`，对标 dsh headless 的 `-`）。
/// 空 stdin 报错防止"空任务的绿色构建"。
pub fn resolve_prompt_arg(p: &str) -> anyhow::Result<String> {
    if p != "-" {
        return Ok(p.to_string());
    }
    use std::io::Read;
    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| anyhow::anyhow!("stdin 读取失败: {e}"))?;
    let trimmed = buf.trim_end().to_string();
    if trimmed.is_empty() {
        anyhow::bail!("stdin 为空（`-` 占位符要求从管道读入任务文本）");
    }
    Ok(trimmed)
}

/// Headless 输出格式（对齐 `claude -p --output-format json` / `codex exec --json`
/// 生态惯例；见 README「Headless / CI 集成」）。
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutputFormat {
    /// 人类可读（默认，行为与既有完全一致）。
    #[default]
    Text,
    /// 结束后向 stdout 输出单个结果对象（result/session_id/usage/…）。
    Json,
    /// 事件逐行 JSONL live 输出（text/tool_call/tool_result/turn_summary/
    /// done…），最后追加 result 对象。
    StreamJson,
}

/// Goal Mode selection. Replaces the `Option<String>` shape where
/// `--goal "new"` was overloaded to mean "create" and every other string
/// was treated as a resume id (silently failing for anything that didn't
/// match an existing goal). The CLI surface is:
///   `--goal <description>`        → `Create { description }`
///   `--resume <id>` / `--goal-mode <id>` → `Resume { id }`
/// Combinations of `--goal` + `--resume` at the same level are rejected
/// at resolution time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalSelection {
    /// Create a new goal with this description.
    Create { description: String },
    /// Resume an existing goal by id.
    Resume { id: String },
}

impl GoalSelection {
    /// Resolve the subcommand's `--resume` / `--goal-mode` overrides on top
    /// of the global flags. Returns:
    ///   - `Ok(None)` if no goal flag was set anywhere (no-op for run loop)
    ///   - `Ok(Some(GoalSelection::Create | Resume))` for the resolved case
    ///   - `Err` for invalid combinations
    pub fn resolve(
        global_goal: Option<&str>,
        global_resume: Option<&str>,
        sub_resume: Option<&str>,
        sub_goal_mode: Option<&str>,
    ) -> anyhow::Result<Option<Self>> {
        // Subcommand-level resume / goal-mode override the global --goal.
        // This matches the old "first set wins" priority and keeps
        // backwards-compatible behavior for `run --resume X` when the user
        // also passed a global `--goal` by mistake (the subcommand value
        // wins; we don't error, since the use case is "I changed my mind").
        let sub = sub_resume.or(sub_goal_mode);
        if let Some(id) = sub {
            return Ok(Some(Self::Resume { id: id.to_string() }));
        }

        match (global_goal, global_resume) {
            (None, None) => Ok(None),
            (Some(_), Some(_)) => Err(anyhow::anyhow!(
                "--goal and --resume cannot be combined; pick one"
            )),
            (None, Some(id)) => Ok(Some(Self::Resume { id: id.to_string() })),
            (Some("list"), _) => Err(anyhow::anyhow!(
                "--goal list must be passed on its own (no other flags); \
                 it lists goals and exits"
            )),
            (Some(""), None) => Err(anyhow::anyhow!("--goal requires a non-empty description")),
            (Some(desc), None) => Ok(Some(Self::Create {
                description: desc.to_string(),
            })),
        }
    }
}

pub async fn run(cfg: RunConfig<'_>) -> anyhow::Result<()> {
    let RunConfig {
        prompt,
        model_override,
        max_steps,
        yolo,
        auto,
        use_planner,
        sandbox_mode,
        approval_policy,
        goal,
        budget_reset,
        output_format,
        resume_session,
        continue_session,
        output_file,
        add_dirs,
    } = cfg;
    // --continue / --session 互斥（都是"续既有会话"的入口，混用是笔误）。
    if continue_session && resume_session.is_some() {
        anyhow::bail!("--continue 与 --session 不能同时使用（--continue 自动取最近会话）");
    }
    // -o 依赖 headless 采集的正文；text 模式无采集，组合必是误解。
    if output_file.is_some() && output_format == OutputFormat::Text {
        anyhow::bail!("--output-file 需要搭配 --output-format json 或 stream-json");
    }
    // --add-dir 语义是"额外物理绝对目录"（dsh 同约束）——相对路径静默按
    // cwd 解析会造成隐蔽数据面，尽早 fail。
    for p in add_dirs {
        if !std::path::PathBuf::from(p).is_absolute() {
            anyhow::bail!("--add-dir 需要绝对路径，收到 '{p}'");
        }
    }
    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing. Non-interactive calls
    // (pipes/scripts) still get the original hard error.
    let config = ensure_providers_or_guide(model_override)?;

    // Shared agent prelude: register providers → resolve provider entry →
    // instantiate provider → build tool registry (built-ins + codegraph).
    let setup =
        setup_provider_and_registry(&config, dtcloud_code_core::remote::active_target()).await?;
    let provider = setup.provider;
    let registry = setup.registry;
    let provider_entry = setup.provider_entry;
    let quota_log = setup.quota_log;
    let schema_log = schema_metrics_log();
    let mcp_disclosure = setup.mcp_disclosure;
    let codemode = setup.codemode.clone();
    let effective_context_window = setup.effective_context_window;

    // Build agent config with session persistence and project instructions.
    // `--session <id>`（headless 会话链）：校验存在性后复用该会话——与
    // `dtcode chat --resume <id>` 共享同一 sessions.db，headless ↔ 交互可混用。
    // `--continue`：自动取本项目最近会话（claude --continue 惯例），免手查 id。
    let session_id = match resume_session {
        Some(id) => {
            if !dtcloud_code_core::session_store::session_exists(id)
                .map_err(|e| anyhow::anyhow!("session lookup failed: {e}"))?
            {
                anyhow::bail!("session '{id}' 不存在（检查 id，或去掉 --session 新建会话）");
            }
            id.to_string()
        }
        None => dtcloud_code_core::session_store::new_session_id(),
    };
    let session_id = if continue_session {
        // 互斥已校验（--continue 为真时 resume_session 必为 None），此处
        // session_id 是刚生成的新 id，直接被最近会话覆盖。
        let project_key = std::env::current_dir()
            .ok()
            .and_then(|p| p.canonicalize().ok())
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| ".".to_string());
        dtcloud_code_core::session_store::load_last_session(&project_key).ok_or_else(|| {
            anyhow::anyhow!("--continue：本项目没有历史会话（首次使用请去掉 --continue）")
        })?
    } else {
        session_id
    };
    let mut system_prompt =
        dtcloud_code_core::project_instructions::build_system_prompt(&default_system_prompt());
    // Inject the vision-capability notice (mimo `system.ts` parity): tells the
    // agent it cannot see images when the active model is text-only, and points
    // it at a vision subagent / OCR fallback when one resolves.
    let vision_notice = build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    // Inject DTCloud environment context (framework path, addons_ai dir,
    // module reuse index). When the framework is not installed but the user's
    // prompt mentions DTCloud, print a one-time hint to run `dtcode init`.
    if let Some(ctx) =
        tokio::task::spawn_blocking(dtcloud_code_core::dtcloud::build_dtcloud_context)
            .await
            .ok()
            .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    } else if dtcloud_code_core::dtcloud::is_dtcloud_intent(prompt) {
        eprintln!("⚠ 检测到 DTCloud 项目需求，但框架未安装。");
        eprintln!("  请先运行: dtcode init dtcloud");
    }
    // Inject dt_frame workspace context (conventions, tool entry points).
    // Keyed on the current workspace rather than a global install: dt_frame
    // business code lives inside a workspace checkout, so this is a no-op
    // everywhere else.
    if let Some(ctx) =
        tokio::task::spawn_blocking(dtcloud_code_core::dtframe::build_dtframe_context)
            .await
            .ok()
            .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    } else if dtcloud_code_core::dtframe::is_dtframe_intent(prompt) {
        eprintln!("⚠ 检测到 dt_frame 相关需求，但当前目录不是 dt_frame 工作区。");
        eprintln!("  请在 dt_frame 检出目录内运行，或用 `dtcode new dtframe <name>` 新建。");
    }
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        bg_concurrency: config.agent.bg_concurrency,
        allow_nested_bg: config.agent.allow_nested_bg,
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id: session_id.clone(),
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: effective_context_window,
        auto_mode: auto || config.agent.auto_mode,
        // run 是一次性执行,进程随任务退出,预热无意义。
        cache_warming: false,
        quota: config.quota.clone(),
        guardian: config.guardian.clone(),
        verify: config.verify.clone(),
    };

    // Create agent via the shared assembly entry. yolo skips the *permission*
    // gate but the sandbox still confines writes to the workspace. The shared
    // `Arc<UsageLog>` is attached so `Chunk::Usage` events are appended to
    // `~/.dtcloud-code/usage.jsonl` (the `/dev/null` fallback in
    // `setup_provider_and_registry` makes this side-effect-free when HOME is
    // unset).
    let mut agent = assemble_agent(
        provider.clone(),
        registry.clone(),
        agent_config,
        AgentAssembly {
            yolo,
            approval_policy,
            sandbox_mode,
            // --add-dir：workspace-write 下追加可写目录（对标 dsh headless
            // --add-dir）。webui 的 /add-dir 斜杠命令走同一 extras 管道。
            // 相对路径拒绝——该参数语义是"额外物理绝对目录"（dsh 同约束），
            // 静默按 cwd 解析会造成隐蔽数据面。
            sandbox_override: (!add_dirs.is_empty()).then(|| {
                // 绝对路径已在 run 入口校验；build_sandbox_with_extras 返回的
                // Option 层是模式判定（extras 路径化后必为 Some）。
                let dirs = add_dirs
                    .iter()
                    .map(std::path::PathBuf::from)
                    .collect::<Vec<_>>();
                // extras 版 None（理论不可达，Option 层是模式判定）时回退
                // config 基线沙箱——ratchet 禁止生产路径新增 expect。
                builders::build_sandbox_with_extras(&config, sandbox_mode, &dirs)
                    .or_else(|| builders::build_sandbox(&config, sandbox_mode))
            }),
            subagent_capability: true,
            webhooks: true,
            quota_log: Some(std::sync::Arc::clone(&quota_log)),
            schema_log: Some(std::sync::Arc::clone(&schema_log)),
            mcp_disclosure,
            codemode,
            ..AgentAssembly::new(&config)
        },
    );

    // Wire up Ctrl-C.
    let cancel = agent.cancel_token();
    let cancel_clone = cancel.clone();
    ctrlc::set_handler(move || {
        cancel_clone.cancel();
    })?;

    // headless 会话链：把既有会话历史灌进 agent（restore_session 会重注入
    // system prompt、保留 tool_calls 序列）。失败向上抛——用户显式指定了
    // --session/--continue，静默降级会导致上下文丢失的假成功。
    if resume_session.is_some() || continue_session {
        agent
            .restore_session()
            .map_err(|e| anyhow::anyhow!("session restore failed: {e}"))?;
    }

    // Run via coordinator if --planner is set OR a goal is active
    // (Goal Mode requires the planner→executor split to persist checkpoints).
    if use_planner || goal.is_some() {
        // 会话链（--session/--continue）语义（!161）：planner 与 executor
        // 顺序运行、**共享同一会话**（先恢复历史、后追加各自消息）——转录
        // 呈现"任务→计划→执行"的自然序列，与 `chat --resume` 的追加语义
        // 一致。--goal 保持报错：目标模式有自己的 checkpoint 持久化
        // （goals.db），会话链语义与之正交，混用未定义。
        if goal.is_some() && (resume_session.is_some() || continue_session) {
            anyhow::bail!(
                "--session/--continue 不适用于 --goal（目标模式使用 checkpoint 持久化续跑）"
            );
        }
        let headless_coord = output_format != OutputFormat::Text;
        let mut chunk_tx_for_coord: Option<
            tokio::sync::mpsc::UnboundedSender<dtcloud_code_core::agent::StreamEvent>,
        > = None;
        let coord_collector = if headless_coord {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            if output_format == OutputFormat::StreamJson {
                println!(
                    "{}",
                    serde_json::json!({"type": "system", "subtype": "init", "mode": "coordinator"})
                );
            }
            chunk_tx_for_coord = Some(tx.clone());
            Some(tokio::spawn(async move {
                fold_headless_events(&mut rx, output_format).await
            }))
        } else {
            None
        };
        let planner_config = dtcloud_code_core::agent::AgentConfig {
            bg_concurrency: config.agent.bg_concurrency,
            allow_nested_bg: config.agent.allow_nested_bg,
            max_steps: config.agent.planner_max_steps,
            system_prompt: default_system_prompt(),
            // 共享会话：见上方会话链语义注释。
            session_id: session_id.clone(),
            max_subagent_depth: config.agent.max_subagent_depth,
            context_window: effective_context_window,
            auto_mode: false,
            cache_warming: false,
            quota: config.quota.clone(),
            verify: config.verify.clone(),
            guardian: config.guardian.clone(),
        };
        let executor_config = dtcloud_code_core::agent::AgentConfig {
            bg_concurrency: config.agent.bg_concurrency,
            allow_nested_bg: config.agent.allow_nested_bg,
            max_steps: max_steps.unwrap_or(config.agent.max_steps),
            system_prompt: default_system_prompt(),
            session_id: session_id.clone(),
            max_subagent_depth: config.agent.max_subagent_depth,
            context_window: effective_context_window,
            auto_mode: false,
            cache_warming: false,
            verify: config.verify.clone(),
            quota: config.quota.clone(),
            guardian: config.guardian.clone(),
        };
        let coord_config = dtcloud_code_core::coordinator::CoordinatorConfig {
            planner_config,
            executor_config,
            // The coordinator must run under the SAME permission gate and sandbox
            // as the single-agent path. Previously it used the no-arg `new()`,
            // which dropped both — so `--planner` silently bypassed the entire
            // security layer (planner could read ~/.ssh, executor could write
            // /etc/passwd).
            permission_gate: build_permission_gate(&config, yolo, approval_policy, sandbox_mode),
            sandbox: build_sandbox(&config, sandbox_mode),
            network_sandbox: build_network_sandbox(&config, sandbox_mode),
            // Share the same usage log handle the single-agent path uses so
            // `Chunk::Usage` from both the planner and the executor are
            // appended. Without this, `--planner` would drop quota tracking
            // (Bug C1).
            quota_log: Some(std::sync::Arc::clone(&quota_log)),
            goal_budget_tokens: config.goal.budget_tokens,
        };
        // Goal/Stop judge (MiMo Goal/Stop Condition): if `[goal].judge_enabled`
        // is set, attach an independent judge model that verifies goal
        // completion before the coordinator marks a goal Done. The judge
        // reuses the executor's provider handle (single-provider arch); a
        // separate `judge_model` name is honoured when the provider supports
        // per-request model override. Failures are non-fatal (agent trusted).
        let judge_provider = if config.goal.judge_enabled {
            Some(provider.clone())
        } else {
            None
        };
        let mut coord = dtcloud_code_core::coordinator::Coordinator::new(
            provider.clone(),
            provider,
            registry.clone(),
            registry,
            coord_config,
        );
        if let Some(judge) = judge_provider {
            coord = coord.with_judge(judge);
        }
        if headless_coord {
            // 通道挂上即抑制 turn 循环 stdout 直印；Phase 事件由 coordinator
            // 在进入 plan/execute 阶段前发出（见 swap_chunk_senders 文档）。
            coord.swap_chunk_senders(chunk_tx_for_coord.clone());
        }
        if resume_session.is_some() || continue_session {
            // 历史灌进两个 agent（restore_session 对空会话 no-op）。失败
            // 上抛：显式指定 --session/--continue 时静默降级 = 上下文丢失
            // 的假成功（与单 agent 路径同一原则）。
            coord
                .restore_sessions()
                .map_err(|e| anyhow::anyhow!("session restore failed: {e}"))?;
        }
        // Goal Mode: if a goal selection was provided, run a goal turn instead of
        // a plain plan→exec. The typed `GoalSelection` enum distinguishes
        // "create a new goal" from "resume an existing goal id" — there is
        // no more `"new"` sentinel overloading a string field.
        if let Some(selection) = goal {
            let real_id = match selection {
                GoalSelection::Create { description } => {
                    let id = dtcloud_code_core::goal::create_goal(&description)
                        .map_err(|e| anyhow::anyhow!("failed to create goal: {e}"))?;
                    eprintln!("🎯 created goal {id}");
                    id
                }
                GoalSelection::Resume { id } => {
                    // 显式预算重算（RFC D5）——预算耗尽拦截面的唯一放行门。
                    if budget_reset {
                        dtcloud_code_core::goal::reset_budget(&id)
                            .map_err(|e| anyhow::anyhow!("budget reset failed: {e}"))?;
                        eprintln!("♻ budget reset for {id} (spent cleared, goal re-activated)");
                    }
                    id
                }
            };
            let run_result = coord.run_goal(&real_id).await;
            return finish_coordinator_headless(
                coord_collector,
                headless_coord,
                run_result,
                &session_id,
                output_file,
            )
            .await;
        }
        let run_result = coord.run(prompt).await;
        return finish_coordinator_headless(
            coord_collector,
            headless_coord,
            run_result,
            &session_id,
            output_file,
        )
        .await;
    }

    // Run the agent. Headless 结构化模式挂 StreamEvent 通道采集输出——挂上
    // 即抑制 turn 循环的 stdout 直印（见 `agent::swap_chunk_sender`），保证
    // stdout 只含 JSON。run 结束后释放发送端，采集循环自然退出。
    let started = std::time::Instant::now();
    let headless = output_format != OutputFormat::Text;
    let mut collector = None;
    if headless {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        if output_format == OutputFormat::StreamJson {
            // Claude Code 风格的 init 事件：脚本可从此取 session_id。
            println!(
                "{}",
                serde_json::json!({"type": "system", "subtype": "init", "session_id": session_id})
            );
        }
        collector = Some(tokio::spawn(async move {
            fold_headless_events(&mut rx, output_format).await
        }));
        agent.swap_chunk_sender(Some(tx));
    }
    let run_result = agent.run(prompt).await;
    if headless {
        // 释放发送端 → 采集循环 recv 到 None 自然退出（Cancelled 无 Done
        // 事件也不会挂起）。
        let _ = agent.swap_chunk_sender(None);
    }
    // 保存"本项目最近会话"指针（TUI 路径已有此行为，run 此前缺失导致
    // --continue 对 headless 会话失效）。best-effort：失败不影响本次结果。
    // 注意：保存指针前必须先 flush 持久化 batcher——run 进程随即退出，
    // 异步 tick flush 赶不上，消息会整批丢失（--session 恢复到空会话）。
    dtcloud_code_core::agent::batcher::flush_barrier().await;
    // 遥测同理：一次性进程退出赶不上周期导出间隔，强制刷一轮 OTLP。
    dtcloud_code_core::telemetry::flush();
    let project_key = std::env::current_dir()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| ".".to_string());
    let _ = dtcloud_code_core::session_store::save_last_session(&project_key, &session_id);
    let mut outcome = HeadlessOutcome::default();
    if headless {
        // JoinError 仅在采集任务 panic 时出现——降级为空结果（正文/摘要缺失
        // 优于进程崩溃），符合 ratchet 门禁的"生产路径零 unwrap/expect"。
        if let Some(handle) = collector {
            let (text, summary, error) = handle.await.unwrap_or_default();
            outcome = HeadlessOutcome {
                result_text: text,
                summary,
                error,
                is_error: false,
                subtype: None,
            };
        }
        if let Err(e) = &run_result {
            if !matches!(e, dtcloud_code_core::error::CoreError::Cancelled) {
                outcome.error.get_or_insert_with(|| e.to_string());
                outcome.is_error = true;
            }
        }
    }
    match run_result {
        Ok(()) => {
            if headless {
                print_headless_result(&outcome, &session_id, started);
                write_output_file(output_file, &outcome.result_text)?;
            }
            Ok(())
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            if headless {
                outcome.is_error = false;
                if outcome.error.is_none() {
                    outcome.error = Some("cancelled".to_string());
                }
                print_headless_result(&outcome, &session_id, started);
            } else {
                eprintln!("\nCancelled.");
            }
            Ok(())
        }
        // max_steps 耗尽（CoreError::MaxStepsExceeded）：结果对象如实输出
        // （subtype=max_turns），退出码 53 对齐 Gemini CLI 的"超过回合上限"
        // 惯例（README Headless 章节有契约表）。process::exit 跳过收尾——
        // 此路径无需要落盘的临时状态，与 main.rs 既有 exit(1) 先例一致。
        Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => {
            if headless {
                outcome.is_error = true;
                outcome.subtype = Some("max_turns".to_string());
                outcome
                    .error
                    .get_or_insert_with(|| "max steps exceeded".to_string());
                print_headless_result(&outcome, &session_id, started);
                write_output_file(output_file, &outcome.result_text)?;
                std::process::exit(53);
            }
            Err(anyhow::anyhow!("max steps exceeded"))
        }
        Err(e) => {
            if headless {
                outcome.is_error = true;
                outcome.error.get_or_insert_with(|| e.to_string());
                print_headless_result(&outcome, &session_id, started);
            }
            Err(anyhow::anyhow!("agent error: {e}"))
        }
    }
}

/// `-o <file>`：把最终回复正文写入文件（成功与失败都写——失败时的半截
/// 正文对调试有价值）。写失败向上抛（CI 语义下静默丢文件更糟）。
fn write_output_file(path: Option<&str>, content: &str) -> anyhow::Result<()> {
    if let Some(path) = path {
        std::fs::write(path, content)
            .map_err(|e| anyhow::anyhow!("写入 --output-file '{path}' 失败: {e}"))?;
    }
    Ok(())
}

/// 采集循环的返回三元组（正文 / 轮次摘要 / 错误）。独立别名兼顾
/// clippy::type_complexity 与两处签名复用。
type HeadlessFold = (
    String,
    Option<dtcloud_code_core::agent::TurnSummary>,
    Option<String>,
);

/// Headless 采集产物：累计正文 + 轮次摘要 + 错误信息。
#[derive(Default)]
struct HeadlessOutcome {
    result_text: String,
    summary: Option<dtcloud_code_core::agent::TurnSummary>,
    error: Option<String>,
    is_error: bool,
    /// 显式子类型（如 max_turns）；None 时按 is_error 推导 success/error。
    subtype: Option<String>,
}

/// 消费 StreamEvent 流：`StreamJson` 逐行 live 打印事件 JSONL；`Json` 只累计
/// 正文/摘要/错误。发送端释放后 recv 返回 None 退出。
async fn fold_headless_events(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<dtcloud_code_core::agent::StreamEvent>,
    format: OutputFormat,
) -> HeadlessFold {
    let mut text = String::new();
    let mut summary = None;
    let mut error = None;
    // 协调器路径：planner 与 executor 共用通道，靠 Phase 事件分段——result
    // 只取 execute 阶段的 TextDelta（planner 的计划正文不算最终回复）。
    // 单 agent 路径无 Phase 事件（current_phase 恒为 None）→ 全量累计。
    let mut current_phase: Option<String> = None;
    while let Some(event) = rx.recv().await {
        match &event {
            dtcloud_code_core::agent::StreamEvent::TextDelta(t) => {
                if current_phase.as_deref().is_none_or(|p| p == "execute") {
                    text.push_str(t);
                }
            }
            dtcloud_code_core::agent::StreamEvent::Phase { phase } => {
                current_phase = Some(phase.clone());
            }
            dtcloud_code_core::agent::StreamEvent::TurnSummary(s) => summary = Some(s.clone()),
            dtcloud_code_core::agent::StreamEvent::Error(e) => error = Some(e.clone()),
            _ => {}
        }
        if format == OutputFormat::StreamJson {
            if let Ok(line) = serde_json::to_string(&event) {
                println!("{line}");
            }
        }
    }
    (text, summary, error)
}

/// 输出最终结果对象（`Json` 模式的唯一 stdout 产物；`StreamJson` 的收尾行）。
fn print_headless_result(outcome: &HeadlessOutcome, session_id: &str, started: std::time::Instant) {
    println!("{}", headless_result_object(outcome, session_id, started));
}

/// 组装 result 对象（与 print 分离以便单测——stdout 产物即此 JSON）。
fn headless_result_object(
    outcome: &HeadlessOutcome,
    session_id: &str,
    started: std::time::Instant,
) -> serde_json::Value {
    let (input, output, cached, rounds, tool_calls) = outcome
        .summary
        .as_ref()
        .map(|s| {
            (
                s.prompt_tokens,
                s.completion_tokens,
                s.cached_tokens,
                s.rounds,
                s.tool_calls,
            )
        })
        .unwrap_or((0, 0, 0, 0, 0));
    serde_json::json!({
        "type": "result",
        "subtype": outcome
            .subtype
            .as_deref()
            .unwrap_or(if outcome.is_error { "error" } else { "success" }),
        "is_error": outcome.is_error,
        "result": outcome.result_text,
        "error": outcome.error,
        "session_id": session_id,
        "duration_ms": started.elapsed().as_millis() as u64,
        "rounds": rounds,
        "tool_calls": tool_calls,
        "usage": {
            "input_tokens": input,
            "output_tokens": output,
            "cached_tokens": cached,
        },
    })
}

/// 协调器路径（--planner / Goal Mode）的 headless 收尾：flush 持久化
/// batcher（planner/executor 消息同走一个 batcher，进程退出前必须落盘）、
/// 打印 result 对象、按错误类型决定退出码。与单 agent 路径同一套契约
/// （成功 0 / 错误非 0 / 取消 0 但 subtype=cancelled）。
async fn finish_coordinator_headless(
    collector: Option<tokio::task::JoinHandle<HeadlessFold>>,
    headless: bool,
    run_result: Result<(), dtcloud_code_core::error::CoreError>,
    session_id: &str,
    output_file: Option<&str>,
) -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    // 消息落盘：见单 agent 路径的 flush 说明（run 进程随即退出，tick 赶不上）。
    dtcloud_code_core::agent::batcher::flush_barrier().await;
    // 遥测同理：协调器 headless 收尾的退出屏障。
    dtcloud_code_core::telemetry::flush();
    let mut outcome = HeadlessOutcome::default();
    if headless {
        if let Some(handle) = collector {
            let (text, summary, error) = handle.await.unwrap_or_default();
            outcome = HeadlessOutcome {
                result_text: text,
                summary,
                error,
                is_error: false,
                subtype: None,
            };
        }
    }
    match run_result {
        Ok(()) => {
            if headless {
                print_headless_result(&outcome, session_id, started);
                write_output_file(output_file, &outcome.result_text)?;
            }
            Ok(())
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            if headless {
                if outcome.error.is_none() {
                    outcome.error = Some("cancelled".to_string());
                }
                print_headless_result(&outcome, session_id, started);
            } else {
                eprintln!("\nCancelled.");
            }
            Ok(())
        }
        // 与单 agent 路径同一契约：max_steps 耗尽 → subtype=max_turns + exit 53。
        Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => {
            if headless {
                outcome.is_error = true;
                outcome.subtype = Some("max_turns".to_string());
                outcome
                    .error
                    .get_or_insert_with(|| "max steps exceeded".to_string());
                print_headless_result(&outcome, session_id, started);
                write_output_file(output_file, &outcome.result_text)?;
                std::process::exit(53);
            }
            Err(anyhow::anyhow!("max steps exceeded"))
        }
        Err(e) => {
            if headless {
                outcome.is_error = true;
                outcome.error.get_or_insert_with(|| e.to_string());
                print_headless_result(&outcome, session_id, started);
            }
            Err(anyhow::anyhow!("coordinator error: {e}"))
        }
    }
}

// ---------------------------------------------------------------------------

/// Create a new project of the given type.
///
/// - `dtcloud` / `odoo`: clone the DTCloud framework to `~/.dtcloud-code/dtcloud/`,
///   clone the company-ai-rules, set up the Python environment, generate AGENTS.md
///   and create the project directory with a module skeleton.
/// - `dtframe`: clone the dt_frame workspace into a new directory (see
///   [`new_dtframe_project`]).
pub async fn new_project(project_type: &str, name: Option<&str>) -> anyhow::Result<()> {
    match project_type.to_lowercase().as_str() {
        "dtcloud" | "odoo" => {
            new_dtcloud_project(name).await?;
        }
        "dtframe" => {
            new_dtframe_project(name).await?;
        }
        other => {
            anyhow::bail!("不支持的项目类型: {other}。目前支持 'dtcloud' 与 'dtframe'。");
        }
    }
    Ok(())
}

/// Create a new dt_frame project: a fresh checkout of the dt_frame workspace.
///
/// dtadmin has no extension mechanism, so a product built on dt_frame *is* a
/// checkout of the workspace — business code lives in `crates/dtadmin`. There is
/// nothing to install beyond the Rust toolchain; the upstream reference clone
/// (when present) is borrowed with `--reference-if-able` to save the download.
async fn new_dtframe_project(name: Option<&str>) -> anyhow::Result<()> {
    use dtcloud_code_core::dtframe;

    let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
        anyhow::bail!("用法: dtcode new dtframe <项目目录名>");
    };
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.starts_with('-') {
        anyhow::bail!("项目目录名 '{name}' 不合法：只填目录名，不含路径分隔符");
    }
    let cwd = std::env::current_dir().map_err(|e| anyhow::anyhow!("无法获取当前目录: {e}"))?;
    let project_dir = cwd.join(name);
    if project_dir.exists() {
        anyhow::bail!(
            "目录已存在: {}（新项目需要一个尚不存在的目录名）",
            project_dir.display()
        );
    }

    eprintln!("\x1b[1m╔══════════════════════════════════════╗\x1b[0m");
    eprintln!("\x1b[1m║   dt_frame 项目初始化向导             ║\x1b[0m");
    eprintln!("\x1b[1m╚══════════════════════════════════════╝\x1b[0m\n");

    eprintln!("📦 [1/3] 克隆 dt_frame 工作区...");
    eprintln!("   来源: {}", dtframe::DTFRAME_REPO);
    eprintln!("   目标: {}", project_dir.display());
    let reference = dtframe::detect_dtframe().then(dtframe::dtframe_base_path);
    let clone_dir = project_dir.clone();
    let cloned = tokio::task::spawn_blocking(move || {
        let mut command = std::process::Command::new("git");
        command.arg("clone");
        if let Some(reference) = &reference {
            command.arg("--reference-if-able").arg(reference);
        }
        command.arg(dtframe::DTFRAME_REPO).arg(&clone_dir);
        command.status().map(|s| s.success())
    })
    .await
    .map_err(|e| anyhow::anyhow!("git clone 任务失败: {e}"))?
    .map_err(|e| anyhow::anyhow!("git clone 启动失败: {e}"))?;
    if !cloned {
        // 目录在调用前不存在，失败时清掉半截克隆，重试不会被“目录已存在”挡住。
        let _ = std::fs::remove_dir_all(&project_dir);
        anyhow::bail!(
            "克隆 dt_frame 失败。请检查网络连接与仓库访问权限后重试：{}",
            dtframe::DTFRAME_REPO
        );
    }

    eprintln!("\n🔍 [2/3] 工具链...");
    let toolchain = dtframe::toolchain_status();
    match (&toolchain.cargo, &toolchain.rustc) {
        (Some(cargo), Some(rustc)) => eprintln!("   ✅ {cargo} / {rustc}"),
        _ => {
            if let Some(hint) = toolchain.missing_hint() {
                eprintln!("   ⚠ {hint}");
            }
        }
    }

    eprintln!("\n🏗️  [3/3] 是否创建第一个业务模块骨架？");
    let module = init::prompt_line("   模块名（snake_case，如 purchase_order；回车跳过）: ");
    if !module.is_empty() {
        if let Some(workspace) = dtframe::detect_workspace(&project_dir) {
            if let Err(e) = init::scaffold_first_module(&workspace, &module) {
                eprintln!("   ⚠ 未创建模块骨架：{e}");
            }
        }
    }

    eprintln!("\n\x1b[1m✅ dt_frame 项目初始化完成！\x1b[0m\n");
    eprintln!("   项目目录:  {}", project_dir.display());
    eprintln!();
    eprintln!("   下一步: cd {} && dtcode", project_dir.display());
    eprintln!("   提示: origin 仍指向上游 dt_frame。开始业务开发前换成你自己的仓库地址：");
    eprintln!(
        "   git -C \"{}\" remote set-url origin <你的仓库地址>",
        project_dir.display()
    );

    Ok(())
}

async fn new_dtcloud_project(name: Option<&str>) -> anyhow::Result<()> {
    use std::io::{self, BufRead, Write};

    eprintln!("\x1b[1m╔══════════════════════════════════════╗\x1b[0m");
    eprintln!("\x1b[1m║   DTCloud 项目初始化向导              ║\x1b[0m");
    eprintln!("\x1b[1m╚══════════════════════════════════════╝\x1b[0m\n");

    // 确定项目目录
    let project_dir = if let Some(n) = name {
        let cwd = std::env::current_dir().map_err(|e| anyhow::anyhow!("无法获取当前目录: {e}"))?;
        let path = cwd.join(n);
        if path.exists() {
            eprintln!("📁 目录已存在: {}", path.display());
            eprint!("是否继续使用该目录？ [Y/n]: ");
            io::stderr()
                .flush()
                .map_err(|e| anyhow::anyhow!("flush 失败: {e}"))?;
            let mut input = String::new();
            io::stdin()
                .lock()
                .read_line(&mut input)
                .map_err(|e| anyhow::anyhow!("读输入失败: {e}"))?;
            if input.trim().eq_ignore_ascii_case("n") {
                eprintln!("已取消。");
                return Ok(());
            }
        } else {
            std::fs::create_dir_all(&path)
                .map_err(|e| anyhow::anyhow!("创建目录 {} 失败: {e}", path.display()))?;
            eprintln!("📁 创建项目目录: {}", path.display());
        }
        path
    } else {
        std::env::current_dir().map_err(|e| anyhow::anyhow!("无法获取当前目录: {e}"))?
    };

    // 1. 确保 DTCloud 环境
    eprintln!("\n🔧 [1/3] 准备 DTCloud 框架环境...");
    eprintln!("   将自动完成以下操作：");
    eprintln!("   • 检测/克隆 DTCloud 框架（https://gitee.com/dtcloud360/dtcloud.git）");
    eprintln!("   • 检测/克隆企业级 AI 开发规范");
    eprintln!("   • 设置 Python 虚拟环境并安装依赖");
    // 内含 git clone / 系统包安装（可能 30s+），放 spawn_blocking 避免阻塞 executor。
    let dtcloud_ready =
        tokio::task::spawn_blocking(dtcloud_code_core::dtcloud::ensure_dtcloud_environment)
            .await
            .map_err(|e| anyhow::anyhow!("DTCloud 环境准备任务失败: {e}"))?
            .map_err(|e| anyhow::anyhow!("DTCloud 环境准备失败: {e}"))?;

    if !dtcloud_ready {
        eprintln!("⚠ 用户选择跳过 DTCloud 环境设置。");
        eprintln!("   后续可运行 `dtcode init dtcloud` 重新设置。");
        return Ok(());
    }

    // 2. 生成项目约定文件
    eprintln!("\n📝 [2/3] 生成项目约定文件...");
    eprintln!("   将生成 AGENTS.md（含 DTCloud 技术栈、命令、代码规范）");
    let agents_content = dtcloud_code_core::dtcloud::generate_dtcloud_agents_md();
    let agents_path = project_dir.join("AGENTS.md");
    tokio::fs::write(&agents_path, &agents_content)
        .await
        .map_err(|e| anyhow::anyhow!("写入 AGENTS.md 失败: {e}"))?;
    eprintln!("   ✅ 已生成: {}", agents_path.display());

    // 3. 创建 DTCloud 模块骨架（如果指定了模块名）
    if let Some(n) = name {
        eprintln!("\n🏗️  [3/3] 创建 DTCloud 模块骨架...");
        eprintln!("   将在 addons/{n}/ 下创建：");
        eprintln!("   • __manifest__.py — 模块清单");
        eprintln!("   • models/ — 业务模型");
        eprintln!("   • views/ — 视图定义（菜单、表单、列表、搜索）");
        eprintln!("   • security/ — 权限配置");
        eprintln!("   • tests/ — 测试用例");
        let skeleton_dir = project_dir.clone();
        let skeleton_name = n.to_string();
        tokio::task::spawn_blocking(move || {
            create_dtcloud_module_skeleton(&skeleton_dir, &skeleton_name)
        })
        .await
        .map_err(|e| anyhow::anyhow!("模块骨架创建任务失败: {e}"))??;
    } else {
        eprintln!("\n🏗️  步骤 3/3: 跳过模块骨架创建（未指定项目名）");
        eprintln!("   如需创建模块骨架，请运行: dtcode new dtcloud <module_name>");
    }

    // 4. 总结
    let dtcloud_path = dtcloud_code_core::dtcloud::dtcloud_base_path();
    eprintln!("\n\x1b[1m✅ DTCloud 项目初始化完成！\x1b[0m\n");
    eprintln!("   项目目录:  {}", project_dir.display());
    eprintln!("   DTCloud 框架: {}", dtcloud_path.display());
    eprintln!("   项目约定:   {}", agents_path.display());

    if let Some(n) = name {
        let addons_dir = project_dir.join("addons").join(n);
        if addons_dir.exists() {
            eprintln!("   模块目录:   {}", addons_dir.display());
        }
    }

    eprintln!();
    // 检测 dtcode 是否在 PATH 上（spawn 子进程，放 spawn_blocking）
    let dtcode_on_path = tokio::task::spawn_blocking(|| {
        std::process::Command::new("which")
            .arg("dtcode")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false);
    let self_path = std::env::current_exe().ok();

    if dtcode_on_path {
        eprintln!("   下一步: cd {} && dtcode", project_dir.display());
    } else if let Some(exe) = &self_path {
        eprintln!(
            "   下一步: cd {} && {}",
            project_dir.display(),
            exe.display()
        );
        eprintln!();
        eprintln!("   💡 提示: dtcode 不在 PATH 中，已将完整路径显示在上方。");
        eprintln!(
            "   永久安装: sudo cp {} /usr/local/bin/dtcode",
            exe.display()
        );
        eprintln!(
            "   或: export PATH=\"$PATH:{}\" >> ~/.bashrc",
            exe.parent().unwrap_or(std::path::Path::new(".")).display()
        );
    } else {
        eprintln!(
            "   下一步: cd {} && /home/nebula-dell/codes/dtcloud_code_agent/target/release/dtcode",
            project_dir.display()
        );
    }

    Ok(())
}

/// 创建 DTCloud 模块骨架目录和文件。
fn create_dtcloud_module_skeleton(project_dir: &Path, module_name: &str) -> anyhow::Result<()> {
    let addons_dir = project_dir.join("addons").join(module_name);
    let dirs = [
        "models",
        "views",
        "security",
        "data",
        "wizards",
        "report",
        "static/description",
        "static/src/css",
        "static/src/js",
        "static/src/scss",
        "i18n",
        "tests",
    ];

    // 创建目录
    for dir in &dirs {
        let path = addons_dir.join(dir);
        std::fs::create_dir_all(&path)
            .map_err(|e| anyhow::anyhow!("创建目录 {} 失败: {e}", path.display()))?;
    }

    // 创建 __manifest__.py
    let manifest = format!(
        r#"# -*- coding: utf-8 -*-
{{
    'name': "{module_name}",
    'version': "1.0.0",
    'category': "Uncategorized",
    'summary': "模块简短描述",
    'description': """
模块详细描述
    """,
    'author': "DTCloud",
    'website': "https://www.dtcloud360.com",
    'depends': ['base'],
    'data': [
        'security/ir.model.access.csv',
        'views/menu.xml',
        'views/{module_name}_view.xml',
    ],
    'demo': [],
    'installable': True,
    'application': False,
    'auto_install': False,
    'license': 'LGPL-3',
}}
"#
    );
    std::fs::write(addons_dir.join("__manifest__.py"), &manifest)
        .map_err(|e| anyhow::anyhow!("写入 __manifest__.py 失败: {e}"))?;

    // 创建 __init__.py
    let init_content = r#"# -*- coding: utf-8 -*-

from . import models
"#;
    std::fs::write(addons_dir.join("__init__.py"), init_content)
        .map_err(|e| anyhow::anyhow!("写入 __init__.py 失败: {e}"))?;

    // 创建 models/__init__.py
    let models_init = format!(
        r#"# -*- coding: utf-8 -*-

from . import {module_name}
"#
    );
    std::fs::write(addons_dir.join("models").join("__init__.py"), &models_init)
        .map_err(|e| anyhow::anyhow!("写入 models/__init__.py 失败: {e}"))?;

    // 创建 models/{module_name}.py
    let dot_name = module_name.replace('_', ".");
    let model_file = format!(
        r#"# -*- coding: utf-8 -*-

from dtcloud import models, fields, api


class {module_name}(models.Model):
    _name = '{dot_name}'
    _description = '{module_name}'

    name = fields.Char(string='Name', required=True)
"#,
    );
    std::fs::write(
        addons_dir.join("models").join(format!("{module_name}.py")),
        &model_file,
    )
    .map_err(|e| anyhow::anyhow!("写入 models/{module_name}.py 失败: {e}"))?;

    // 创建 views/menu.xml
    let menu_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<dtcloud>
    <menuitem id="menu_{module_name}_root"
              name="{module_name}"
              sequence="10"/>

    <menuitem id="menu_{module_name}_base"
              name="{module_name}"
              parent="menu_{module_name}_root"
              sequence="10"/>

    <record id="action_{module_name}_list" model="ir.actions.act_window">
        <field name="name">{module_name}</field>
        <field name="res_model">{dot_name}</field>
        <field name="view_mode">list,form</field>
    </record>

    <menuitem id="menu_{module_name}_action"
              name="{module_name}"
              parent="menu_{module_name}_base"
              action="action_{module_name}_list"
              sequence="10"/>
</dtcloud>
"#,
    );
    std::fs::write(addons_dir.join("views").join("menu.xml"), &menu_xml)
        .map_err(|e| anyhow::anyhow!("写入 views/menu.xml 失败: {e}"))?;

    // 创建 views/{module_name}_view.xml
    let view_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<dtcloud>
    <record id="view_{module_name}_list" model="ir.ui.view">
        <field name="name">{module_name}.list</field>
        <field name="model">{dot_name}</field>
        <field name="arch" type="xml">
            <list>
                <field name="name"/>
            </list>
        </field>
    </record>

    <record id="view_{module_name}_form" model="ir.ui.view">
        <field name="name">{module_name}.form</field>
        <field name="model">{dot_name}</field>
        <field name="arch" type="xml">
            <form>
                <sheet>
                    <group>
                        <field name="name"/>
                    </group>
                </sheet>
            </form>
        </field>
    </record>

    <record id="view_{module_name}_search" model="ir.ui.view">
        <field name="name">{module_name}.search</field>
        <field name="model">{dot_name}</field>
        <field name="arch" type="xml">
            <search>
                <field name="name"/>
            </search>
        </field>
    </record>
</dtcloud>
"#,
    );
    std::fs::write(
        addons_dir
            .join("views")
            .join(format!("{module_name}_view.xml")),
        &view_xml,
    )
    .map_err(|e| anyhow::anyhow!("写入 views/{module_name}_view.xml 失败: {e}"))?;

    // 创建 security/ir.model.access.csv
    let csv_content = format!(
        r#"id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink
access_{module_name}_user,{module_name}.user,model_{dot_name},base.group_user,1,1,1,1
access_{module_name}_manager,{module_name}.manager,model_{dot_name},base.group_system,1,1,1,1
"#,
    );
    std::fs::write(
        addons_dir.join("security").join("ir.model.access.csv"),
        &csv_content,
    )
    .map_err(|e| anyhow::anyhow!("写入 security/ir.model.access.csv 失败: {e}"))?;

    // 创建 tests/__init__.py
    std::fs::write(
        addons_dir.join("tests").join("__init__.py"),
        "# -*- coding: utf-8 -*-\n",
    )
    .map_err(|e| anyhow::anyhow!("写入 tests/__init__.py 失败: {e}"))?;

    // 创建 static/description/index.html
    let index_html = format!(
        r#"<section class="oe_container">
    <div class="oe_row oe_spaced">
        <h2 class="oe_slogan">{module_name}</h2>
        <div class="oe_span12">
            <p class="oe_mt32">
                模块描述
            </p>
        </div>
    </div>
</section>
"#
    );
    std::fs::write(
        addons_dir.join("static/description/index.html"),
        &index_html,
    )
    .map_err(|e| anyhow::anyhow!("写入 static/description/index.html 失败: {e}"))?;

    eprintln!("   ✅ 模块骨架已创建: {}", addons_dir.display());
    eprintln!("      - __manifest__.py");
    eprintln!("      - models/{module_name}.py");
    eprintln!("      - views/menu.xml, {module_name}_view.xml");
    eprintln!("      - security/ir.model.access.csv");
    eprintln!("      - tests/");
    eprintln!("      - static/description/index.html");

    Ok(())
}

#[cfg(test)]
mod headless_tests {
    use super::*;
    use dtcloud_code_core::agent::StreamEvent;

    /// fold：TextDelta 累计、TurnSummary/Error 捕获、Done 终止、发送端
    /// drop（Cancelled 路径无 Done 事件）自然退出。
    #[tokio::test]
    async fn fold_accumulates_and_stops_on_done() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        tx.send(StreamEvent::TextDelta("你".into())).unwrap();
        tx.send(StreamEvent::TextDelta("好".into())).unwrap();
        tx.send(StreamEvent::TurnSummary(
            dtcloud_code_core::agent::TurnSummary {
                duration_ms: 10,
                rounds: 2,
                tool_calls: 1,
                prompt_tokens: 5,
                completion_tokens: 2,
                cached_tokens: 0,
                files_changed: vec![],
                commands: vec![],
            },
        ))
        .unwrap();
        tx.send(StreamEvent::Done).unwrap();
        drop(tx);
        let (text, summary, error) = fold_headless_events(&mut rx, OutputFormat::Json).await;
        assert_eq!(text, "你好");
        assert_eq!(summary.expect("summary").rounds, 2);
        assert!(error.is_none());
    }

    /// fold：Error 事件进 error 字段且**不**终止（Done 才终止——与 agent
    /// 收尾行为一致，一次失败后可能还有收尾事件）。
    #[tokio::test]
    async fn fold_captures_error_and_continues_until_done() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        tx.send(StreamEvent::TextDelta("partial".into())).unwrap();
        tx.send(StreamEvent::Error("boom".into())).unwrap();
        tx.send(StreamEvent::Done).unwrap();
        drop(tx);
        let (text, _, error) = fold_headless_events(&mut rx, OutputFormat::Json).await;
        assert_eq!(text, "partial");
        assert_eq!(error.as_deref(), Some("boom"));
    }

    /// fold：协调器分段——plan 阶段 TextDelta 不计入 result，execute 阶段
    /// 计入；无 Phase 事件的单 agent 路径全量累计。
    #[tokio::test]
    async fn fold_phase_filtering_coordinator_vs_single() {
        // 协调器：plan 文本被滤除，execute 文本保留。
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        tx.send(StreamEvent::Phase {
            phase: "plan".into(),
        })
        .unwrap();
        tx.send(StreamEvent::TextDelta("计划正文".into())).unwrap();
        tx.send(StreamEvent::Phase {
            phase: "execute".into(),
        })
        .unwrap();
        tx.send(StreamEvent::TextDelta("执行结果".into())).unwrap();
        tx.send(StreamEvent::Done).unwrap();
        drop(tx);
        let (text, _, _) = fold_headless_events(&mut rx, OutputFormat::Json).await;
        assert_eq!(text, "执行结果");

        // 单 agent：无 Phase → 全量累计。
        let (tx2, mut rx2) = tokio::sync::mpsc::unbounded_channel();
        tx2.send(StreamEvent::TextDelta("全部".into())).unwrap();
        tx2.send(StreamEvent::Done).unwrap();
        drop(tx2);
        let (text2, _, _) = fold_headless_events(&mut rx2, OutputFormat::Json).await;
        assert_eq!(text2, "全部");
    }

    /// result 对象：成功路径字段完整、subtype 推导正确；显式 subtype
    /// （max_turns）优先于 is_error 推导。
    #[test]
    fn result_object_success_and_max_turns() {
        let started = std::time::Instant::now();
        let mut outcome = HeadlessOutcome {
            result_text: "完成".into(),
            summary: Some(dtcloud_code_core::agent::TurnSummary {
                duration_ms: 100,
                rounds: 3,
                tool_calls: 2,
                prompt_tokens: 10,
                completion_tokens: 4,
                cached_tokens: 6,
                files_changed: vec![],
                commands: vec![],
            }),
            error: None,
            is_error: false,
            subtype: None,
        };
        let obj = headless_result_object(&outcome, "sid", started);
        assert_eq!(obj["type"], "result");
        assert_eq!(obj["subtype"], "success");
        assert_eq!(obj["is_error"], false);
        assert_eq!(obj["result"], "完成");
        assert_eq!(obj["session_id"], "sid");
        assert_eq!(obj["usage"]["input_tokens"], 10);
        assert_eq!(obj["rounds"], 3);

        // max_turns：subtype 显式 + is_error + error 文案。
        outcome.subtype = Some("max_turns".into());
        outcome.is_error = true;
        outcome.error = Some("max steps exceeded".into());
        let obj2 = headless_result_object(&outcome, "sid", started);
        assert_eq!(obj2["subtype"], "max_turns");
        assert_eq!(obj2["is_error"], true);
        assert_eq!(obj2["error"], "max steps exceeded");
    }

    /// resolve_prompt_arg：非 `-` 原样透传（stdin 读取路径需进程级 stdin
    /// 注入，由真机 e2e 覆盖）。
    #[test]
    fn prompt_arg_passthrough() {
        assert_eq!(resolve_prompt_arg("普通任务").unwrap(), "普通任务");
        assert_eq!(resolve_prompt_arg("").unwrap(), "");
    }
}
