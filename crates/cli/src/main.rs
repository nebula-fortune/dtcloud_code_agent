//! `DTCode` CLI: the main entry point.

mod commands;
mod text_match;
mod tui;
mod webui;

use clap::{CommandFactory, Parser};
use std::sync::Once;
use std::time::Duration;

/// 在后台执行 CLI 自更新检查。
///
/// 设计要点（跨 Linux / macOS / Windows）：
/// - **非阻塞**：Tokio 延迟 3 秒后交给独立系统线程，避免与主命令争抢启动资源；
/// - **24 小时节流**：状态写到 `~/.dtcloud-code/.last-self-update-check`，
///   节流窗口内直接跳过，不打扰用户；
/// - **可关闭**：`DTCLOUD_SELF_UPDATE_CHECK=0` 或 `NO_UPDATE_CHECK=1` 完全跳过；
/// - **平台无关**：实际 in-place 替换由 `self_update` crate 内部处理
///   （Windows 走 self_replace：先写 `dtcode.exe.new` 再原子 rename；
///   macOS / Linux 走 `std::fs::rename`）；这里只触发检查，不直接替换；
/// - **失败静默**：任何网络/API 异常仅写一条 stderr warn，不影响主命令退出码。
fn spawn_self_update_check() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        // 环境变量关闭
        if std::env::var("DTCLOUD_SELF_UPDATE_CHECK")
            .map(|v| v == "0" || v.eq_ignore_ascii_case("false"))
            .unwrap_or(false)
            || std::env::var("NO_UPDATE_CHECK").is_ok()
        {
            return;
        }
        // 24 小时节流
        let last_check_path =
            dtcloud_code_core::util::dtcloud_data_dir().map(|d| d.join(".last-self-update-check"));
        if let Some(ref p) = last_check_path {
            if let Ok(meta) = std::fs::metadata(p) {
                if let Ok(modified) = meta.modified() {
                    if let Ok(elapsed) = modified.elapsed() {
                        if elapsed < Duration::from_secs(24 * 60 * 60) {
                            return;
                        }
                    }
                }
            }
        }
        // 写入当前时间戳（即使后续检查失败，也算一次尝试 — 防止网络长时间故障时反复重试）
        if let Some(ref p) = last_check_path {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(p, b"1");
        }

        // 后台执行：3 秒延迟让主命令先启动，再发起网络请求
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            // self_update 使用 reqwest::blocking，必须在 Tokio runtime 之外
            // 构造和销毁。独立线程也不会阻止短命令或 Ctrl-C 及时退出。
            std::thread::spawn(move || {
                commands::self_update::auto_check_in_background();
            });
        });
    });
}

#[derive(Parser)]
#[command(name = "dtcloud-code")]
#[command(about = "DTCloud 编码智能体 — 企业级 DTCloud 框架 AI 开发助手")]
#[command(version)]
struct Cli {
    /// Prompt to run directly (positional, like AtomCode).
    /// If provided without a subcommand, runs in one-shot mode.
    prompt: Option<String>,

    /// Model override (provider name or provider/model).
    #[arg(long, short, global = true)]
    model: Option<String>,

    /// Max tool-call steps (0 = unlimited).
    #[arg(long, global = true)]
    max_steps: Option<u32>,

    /// YOLO mode: skip permission prompts.
    #[arg(long, global = true)]
    yolo: bool,

    /// Auto mode: continuously self-evaluate and continue until the task is
    /// fully complete, without waiting for user input between rounds.
    #[arg(long, global = true)]
    auto: bool,

    /// Sandbox access preset: read-only | workspace-write | danger-full-access.
    /// Default workspace-write. --yolo is shorthand for danger-full-access.
    #[arg(long, global = true, value_parser = clap::builder::ValueParser::new(parse_sandbox))]
    sandbox: Option<dtcloud_code_permission::SandboxMode>,

    /// Approval policy: untrusted | on-request | never.
    /// Default untrusted. --yolo implies never.
    /// `on-request` is the dual-axis "Auto Edit" preset: edits auto-apply,
    /// bash commands still pause for approval (override either axis in
    /// `[permissions].edit_mode` / `.command_mode`).
    ///
    /// Caveat: a *compound* shell command (containing `&&`, `|` or `;`) is
    /// never auto-approved — it is escalated to Ask regardless of this policy,
    /// because prefix rules must not be bypassable via `cmd && evil`. In a
    /// non-interactive run (`dtcode run`, CI) there is no prompt to answer, so
    /// such a command is rejected. Split it into separate calls, or use
    /// `--yolo` (danger-full-access) if the whole run is trusted.
    #[arg(long, global = true, value_parser = clap::builder::ValueParser::new(parse_approval))]
    ask_for_approval: Option<dtcloud_code_permission::ApprovalPolicy>,

    /// Enable planner+executor two-model coordination.
    #[arg(long, global = true)]
    planner: bool,

    /// Start a resumable Goal Mode task. `--goal "objective"` creates a new
    /// goal with that description; pass `--resume <goal-id>` to continue an
    /// existing one. Special value `list` prints known goals and exits.
    /// Goals persist across turns/restarts in ~/.dtcloud-code/goals.db.
    #[arg(long, global = true)]
    goal: Option<String>,

    /// Resume an existing goal by id (the prompt is used as the next turn
    /// rather than as a new goal description). Alias for the subcommand
    /// `--goal-mode` flag on `dtcode run`. Cannot be combined with
    /// `--goal` (use one or the other).
    #[arg(long, global = true)]
    resume: Option<String>,

    /// 显式清零 goal 的 token 预算累计并重新激活（batch13 RFC D5）：预算
    /// 耗尽的目标默认拦下并展示 handoff note，带上本旗标才放行续跑。
    /// 配合 `--resume <goal-id>` 使用；对新建 goal 无意义。
    #[arg(long, global = true)]
    budget_reset: bool,

    /// Headless 输出格式（仅 `dtcode run` / 裸 prompt 路径生效）：
    /// text=默认人类可读；json=结束后单个结果对象（result/session_id/usage…，
    /// 适合 `jq` 消费与 CI 判定）；stream-json=JSONL 事件流
    /// （text/tool_call/tool_result/turn_summary/done…，live 流式）。
    /// 对齐 Claude Code `-p --output-format json` 与 `codex exec --json`
    /// 的生态惯例，便于脚本/流水线编排。
    #[arg(long, global = true, value_enum, default_value = "text")]
    output_format: commands::OutputFormat,

    /// 在已有会话上续跑（headless 会话链）：先 `run --output-format json`
    /// 取 `session_id`，再 `run --session <id> "继续"` 多轮接力。会话与
    /// `dtcode chat --resume <id>` 共享同一存储，可 headless ↔ 交互混用。
    #[arg(long, global = true)]
    session: Option<String>,

    /// 自动续跑本项目最近一次会话（对标 claude --continue）：等价于
    /// `--session <最近会话>`，无需手查 id。与 --session 互斥。
    #[arg(long = "continue", global = true)]
    continue_session: bool,

    /// 把最终回复正文写入该文件（codex exec -o 惯例）。仅
    /// --output-format json/stream-json 生效（text 模式无采集，组合报错）。
    #[arg(short = 'o', long = "output-file", global = true)]
    output_file: Option<String>,

    /// workspace-write 沙箱下额外允许写入的绝对目录（可重复；对标 dsh
    /// headless --add-dir）。--yolo（danger-full-access）下无意义。
    #[arg(long = "add-dir", global = true)]
    add_dir: Vec<String>,

    /// Run inside an isolated git worktree branched from HEAD. Writes land on
    /// a throwaway branch (`dtcloud/<id>`); the user's working tree and
    /// current branch are untouched. Requires an existing git repo.
    /// By default the worktree is KEPT after the run (so auto-commits survive)
    /// — pair with `--worktree-discard` to remove it.
    #[arg(long, global = true)]
    worktree: bool,

    /// When `--worktree` is set, remove the worktree + branch at end of run
    /// (ephemeral / CI mode). No effect without `--worktree`.
    #[arg(long, global = true)]
    worktree_discard: bool,

    /// Run `bash` tool commands on a remote host over SSH instead of locally
    /// (档A remote workspace). Format: `ssh://[user@]host[:port]`. Other tools
    /// (read_file / write_file / edit_file / glob / grep / …) still operate
    /// locally — full remote FileSystem is档B/C. Requires the system `ssh`
    /// client on PATH; reuses the user's `~/.ssh/config` aliases and
    /// ControlMaster multiplexing. The host is pinged once at startup to
    /// surface connectivity errors early.
    #[arg(long, global = true)]
    remote: Option<String>,

    /// Start interactive chat (terminal UI). Now the default with no prompt;
    /// this flag is accepted for backward compatibility.
    #[arg(long, short, global = true)]
    chat: bool,

    /// Use simple line-based UI instead of TUI.
    #[arg(long, global = true)]
    simple: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(clap::Subcommand)]
enum Commands {
    /// Interactive setup wizard.
    Setup,
    /// Run a one-shot prompt. (Default when a positional prompt is given.)
    Run {
        /// The prompt to send.
        prompt: Option<String>,
        /// Model override (provider name or provider/model).
        #[arg(long, short)]
        model: Option<String>,
        /// Max tool-call steps (0 = unlimited).
        #[arg(long)]
        max_steps: Option<u32>,
        /// YOLO mode: skip permission prompts.
        #[arg(long)]
        yolo: bool,
        /// Enable planner+executor two-model coordination.
        #[arg(long)]
        planner: bool,
        /// Start a goal with this id (alias for `--goal` when used with `run`).
        #[arg(long = "goal-mode", value_name = "id")]
        goal_mode: Option<String>,
        /// Resume an existing goal by id.
        #[arg(long)]
        resume: Option<String>,
    },
    /// Interactive multi-turn chat (terminal UI).
    Chat {
        /// Model override (provider name or provider/model).
        #[arg(long, short)]
        model: Option<String>,
        /// Max tool-call steps per turn (0 = unlimited).
        #[arg(long)]
        max_steps: Option<u32>,
        /// YOLO mode: skip permission prompts.
        #[arg(long)]
        yolo: bool,
        /// Use simple line-based UI instead of TUI.
        #[arg(long)]
        simple: bool,
        /// Attach to a running daemon（turns/bg 经 IPC 走 daemon，本地不建 Agent）。
        /// RFC Batch 7.2 §D3：M3 attach 模式。
        #[arg(long)]
        daemon: bool,
        /// Resume an existing session by id (from `/sessions` or the startup banner).
        #[arg(long)]
        resume: Option<String>,
    },
    /// Start a local web frontend.
    Serve {
        /// Bind address (default: 127.0.0.1:8787).
        #[arg(long, short, default_value = "127.0.0.1:8787")]
        addr: String,
        /// Model override.
        #[arg(long, short)]
        model: Option<String>,
        /// Max tool-call steps (0 = unlimited).
        #[arg(long)]
        max_steps: Option<u32>,
        /// YOLO mode: skip permission prompts.
        #[arg(long)]
        yolo: bool,
        /// Acknowledge that the server will be reachable from non-loopback
        /// networks. Refuses to bind off-loopback without this flag.
        #[arg(long)]
        allow_public_bind: bool,
    },
    /// Opt-in resident host (batch 7.2): start/stop/status/restart control
    /// plane, plus opt-in login autostart (`daemon autostart`).
    Daemon {
        #[command(subcommand)]
        command: commands::daemon::DaemonCommands,
    },
    /// Start a local web frontend with one-time token auth + browser open.
    Webui {
        /// Bind address (default: 127.0.0.1:18787). Non-loopback binds
        /// require `--allow-public-bind` for confirmation.
        #[arg(long, short, default_value = "127.0.0.1:18787")]
        addr: String,
        /// Model override.
        #[arg(long, short)]
        model: Option<String>,
        /// Max tool-call steps (0 = unlimited).
        #[arg(long)]
        max_steps: Option<u32>,
        /// YOLO mode: skip permission prompts.
        #[arg(long)]
        yolo: bool,
        /// Acknowledge that the WebUI will be reachable from non-loopback
        /// networks. The server emits a strong warning without this flag,
        /// and refuses to bind off-loopback addresses entirely unless set.
        #[arg(long)]
        allow_public_bind: bool,
    },
    /// Manage plugins (install/list/remove).
    Plugin {
        #[command(subcommand)]
        action: commands::plugin::PluginAction,
    },
    /// MCP: OAuth credentials for remote servers (login/status/logout) and
    /// outbound `serve` (expose read-only tools as an MCP stdio server).
    Mcp {
        #[command(subcommand)]
        action: commands::mcp_cmd::McpAction,
    },
    /// Serve the Agent Client Protocol (ACP) over stdio so external hosts
    /// (Orca, Zed, JetBrains, Neovim, Emacs) can drive this agent as a chat.
    /// stdout carries protocol only; logs go to stderr.
    Acp,
    /// Manage trusted workspace directories (add/list).
    Trust {
        #[command(subcommand)]
        action: commands::trust_cmd::TrustAction,
    },
    /// Start a Feishu (Lark) webhook server to receive messages from a Feishu
    /// Bot and relay them through the Agent. Configure via `FEISHU_APP_ID` and
    /// `FEISHU_APP_SECRET` env vars or the `[feishu]` config section.
    Feishu {
        /// Bind address (default: 0.0.0.0:9898).
        #[arg(long, short, default_value = "0.0.0.0:9898")]
        addr: String,
        /// Model override (provider name or provider/model).
        #[arg(long, short)]
        model: Option<String>,
        /// Max tool-call steps (0 = unlimited).
        #[arg(long)]
        max_steps: Option<u32>,
        /// YOLO mode: skip permission prompts.
        #[arg(long)]
        yolo: bool,
    },
    /// Start a WeCom (企业微信) webhook server to receive messages from a
    /// WeCom group bot and relay them through the Agent. Set
    /// `WECOM_WEBHOOK_URL` env var to the bot's webhook URL.
    Wecom {
        /// Bind address (default: 0.0.0.0:9899).
        #[arg(long, short, default_value = "0.0.0.0:9899")]
        addr: String,
        /// WeCom bot webhook URL (or set WECOM_WEBHOOK_URL env var).
        #[arg(long, short)]
        webhook_url: Option<String>,
        /// Model override (provider name or provider/model).
        #[arg(long, short)]
        model: Option<String>,
        /// Max tool-call steps (0 = unlimited).
        #[arg(long)]
        max_steps: Option<u32>,
    },
    /// OAuth login (Authorization Code flow). Currently wires `AtomGit`.
    Login {
        /// OAuth issuer to log in to (atomgit).
        #[arg(long, default_value = "atomgit")]
        issuer: String,
        /// Override the registered client id (otherwise read from env/CLI).
        #[arg(long)]
        client_id: Option<String>,
        /// Override the registered client secret (otherwise read from env/CLI).
        #[arg(long)]
        client_secret: Option<String>,
        /// Local callback port (default: random ephemeral port).
        #[arg(long)]
        port: Option<u16>,
    },
    /// Logout: drop a stored OAuth token.
    Logout {
        /// Issuer to log out from (default: atomgit).
        #[arg(long, default_value = "atomgit")]
        issuer: String,
    },
    /// Analyze project and generate AGENTS.md with conventions.
    /// Use `dtcloud` to initialize a DTCloud project, or `dtframe` for a dt_frame workspace.
    Init {
        /// Optional mode: "dtcloud" (DTCloud project) or "dtframe" (dt_frame workspace).
        mode: Option<String>,
        /// Overwrite existing AGENTS.md instead of skipping when it already exists.
        #[arg(long)]
        force: bool,
    },
    /// Update managed DTCloud / company-ai-rules / dtframe to latest (or check / pin).
    Update {
        /// Optional: only update a specific component ("dtcloud",
        /// "company-ai-rules" or "dtframe"). Default updates the first two.
        component: Option<String>,
        /// Report current vs latest; performs a refresh pull to compute the diff.
        #[arg(long)]
        check: bool,
        /// Fail (non-zero exit) if any update fails. For CI.
        #[arg(long)]
        strict: bool,
        /// Pin to a specific commit/tag/branch (writes project .lock file).
        /// Implies update + checkout + lock.
        #[arg(long)]
        pin: Option<String>,
        /// Project root for the .lock file when `--pin` is used. Default: cwd.
        /// Worktree / monorepo scenarios should pass the persistent root so
        /// the lock is not lost when cwd is in a throwaway directory.
        #[arg(long)]
        project_root: Option<std::path::PathBuf>,
    },
    /// Create a new DTCloud or dt_frame project and set up the development environment.
    New {
        /// Project type: "dtcloud", "odoo" or "dtframe" (default: dtcloud).
        #[arg(default_value = "dtcloud")]
        project_type: String,
        /// Project name / directory name.
        name: Option<String>,
    },
    /// Run a task from the shared task queue (cross-process subagent execution).
    TaskRun {
        /// Task ID to execute.
        #[arg(long)]
        task_id: String,
    },
    /// Cancel a queued/running task by writing its cancel marker
    /// (`tasks/<id>.cancel`); the runner polls it and terminates cleanly.
    TaskRunCancel {
        /// Task ID to cancel.
        #[arg(long)]
        task_id: String,
    },
    /// Print shell completion script to stdout. Usage:
    ///   dtcode completions bash > /etc/bash_completion.d/dtcode
    ///   dtcode completions zsh  > "${fpath[1]}/_dtcode"
    ///   dtcode completions fish > ~/.config/fish/completions/dtcode.fish
    ///   dtcode completions powershell | Out-String | Invoke-Expression
    Completions {
        /// Shell to generate completion for.
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Run diagnostic checks (config, env, network) and print a report.
    /// Useful for "is my install actually working" smoke tests and CI
    /// pre-flight. Exits non-zero if any check fails.
    Doctor,
    /// 交互式配置：管理模型、查看路由预览、跑能力校准报告。
    /// 对应阶段 11 的 `dtcode config` 子命令。
    Config,
    /// 列出所有 preset 能力卡，或查询指定模型的能力。
    /// 对应阶段 36 的 `dtcode models [model_name]` 子命令。
    /// 阶段 40：加 --json 输出供脚本/CI 程序化查询。
    Models {
        /// 可选模型名（如 "glm-4"）。省略则列出全部 preset。
        model: Option<String>,
        /// 输出 JSON（供脚本/CI 程序化解析）。默认人类可读表格。
        #[arg(long)]
        json: bool,
    },
    /// 仅查询 dtcode CLI 自身是否有新版本（不下载不安装）。
    /// 跨 Linux / macOS / Windows，版本与资产统一从 AtomGit 获取。
    CheckSelf,
    /// 检查 + 下载 + in-place 替换 dtcode CLI 自身。
    /// 跨 Linux / macOS / Windows；Windows 走 self_replace，macOS/Linux 走 rename。
    /// 管理长期记忆：consolidate（从最近会话抽取并合并）/ show（预览注入摘要）/ clear。
    Memory {
        /// consolidate | show | clear。
        action: String,
    },
    UpdateSelf {
        /// 跳过交互确认（非交互式 / CI 模式）。
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `cargo test` 期间编出的 dtcode 带 test-db-isolation（dev-dep 的 feature 在
    // 同一次构建里统一），直接运行它不会保存会话。生产构建里这是编译期常量
    // `None`，整个分支被优化掉；只在 stderr 是终端时提示——测试拉起的子进程
    // 没有终端，输出不受影响。
    if let Some(notice) = dtcloud_code_core::session_store::isolation_notice() {
        use std::io::IsTerminal;
        if std::io::stderr().is_terminal() {
            eprintln!("{notice}");
        }
    }
    // Handle the `completions` + `doctor` subcommands before tracing init
    // — the script is just a stdout write, doctor is read-only diagnostics.
    if let Some(args) = Cli::command()
        .get_matches()
        .subcommand_matches("completions")
    {
        if let Some(shell) = args.get_one::<clap_complete::Shell>("shell").copied() {
            let mut cmd = Cli::command();
            let bin_name = cmd.get_name().to_string();
            clap_complete::generate(shell, &mut cmd, bin_name, &mut std::io::stdout());
            return Ok(());
        }
    }
    if Cli::command()
        .get_matches()
        .subcommand_matches("doctor")
        .is_some()
    {
        return commands::doctor::run();
    }

    let cli = Cli::parse();

    // Init tracing。Headless 结构化输出（run + --output-format json/stream-json）
    // 下 tracing 改道 stderr——订阅器默认写 stdout，WARN 会污染机器可读的
    // JSON 输出（实爆过：provider 能力卡 WARN 混进 result 对象前面）。
    // doctor 分支在 init 之前返回，本就无订阅器，行为不变。
    let log_to_stderr = cli.output_format != commands::OutputFormat::Text;
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    if log_to_stderr {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }

    // ── 后台自更新检查（仅普通命令触发；update/check-self/update-self 跳过，
    //    避免「更新过程中又检查更新」的递归）───────────────────────
    if !matches!(
        cli.command.as_ref(),
        Some(Commands::Update { .. })
            | Some(Commands::CheckSelf)
            | Some(Commands::UpdateSelf { .. })
            | Some(Commands::TaskRun { .. })
            | Some(Commands::TaskRunCancel { .. })
            | Some(Commands::Completions { .. })
            | Some(Commands::Doctor)
    ) {
        spawn_self_update_check();
    }

    // Resolve the effective sandbox mode + approval policy. `--yolo` is a
    // shorthand for `--sandbox danger-full-access --ask-for-approval never`
    // (kept for backward compatibility, mirrors Codex's
    // `--dangerously-bypass-approvals-and-sandbox`).
    let sandbox_mode = cli.sandbox.unwrap_or_else(|| {
        if cli.yolo {
            dtcloud_code_permission::SandboxMode::DangerFullAccess
        } else {
            dtcloud_code_permission::SandboxMode::default()
        }
    });
    let approval_policy = cli.ask_for_approval.unwrap_or_else(|| {
        if cli.yolo {
            dtcloud_code_permission::ApprovalPolicy::Never
        } else {
            dtcloud_code_permission::ApprovalPolicy::default()
        }
    });

    // Worktree isolation (Qwen pattern). Created before dispatch so all
    // downstream `current_dir()` lookups — git_workflow, sandbox workspace
    // root, project_instructions upward search, skills loading — land in the
    // isolated tree. The guard is held to end of process: on drop it either
    // keeps the worktree+branch (default, so auto-commits survive) or removes
    // them (--worktree-discard).
    let _worktree_guard = if cli.worktree {
        let cwd = std::env::current_dir().map_err(|e| anyhow::anyhow!("cannot read cwd: {e}"))?;
        let branch = dtcloud_code_core::worktree::unique_branch_name();
        let mut wt = dtcloud_code_core::worktree::Worktree::create(&cwd, &branch)
            .map_err(|e| anyhow::anyhow!("worktree create failed: {e}"))?;
        // chdir into the worktree before any downstream code reads cwd.
        std::env::set_current_dir(wt.path())
            .map_err(|e| anyhow::anyhow!("chdir to worktree failed: {e}"))?;
        let display_path = wt.path().display().to_string();
        let branch_str = wt.branch().to_string();
        eprintln!("🧪 worktree: {display_path} (branch: {branch_str})");
        if cli.worktree_discard {
            wt = wt.discard_on_drop();
            eprintln!("   (will be removed on exit — --worktree-discard)");
        }
        Some(wt)
    } else {
        None
    };

    // 档A remote workspace (--remote ssh://user@host[:port]): parse the URL
    // and ping the host once so connectivity errors surface here, not buried
    // in the first bash tool call. On success the target is installed
    // process-global via `set_active` so the 4 `all_builtins` sites pick it up
    // without threading an `Option<Arc<…>>` through 4 unrelated function
    // signatures. The guard is held to end of process (Drop is a no-op: SSH
    // leaves no local filesystem artefact to clean up).
    //
    // Ping failure is fatal for one-shot `run` (host dead = task can't run at
    // all); we surface the typed error and bail. Interactive `chat` callers who
    // want to retry after the host comes up can `--remote` again — 档A keeps
    // this strict so the agent doesn't silently spin on a dead host.
    let _remote_guard = if let Some(url) = cli.remote.as_deref() {
        match dtcloud_code_core::remote::Remote::create(url) {
            Ok(r) => {
                eprintln!("{}", r.startup_notice());
                dtcloud_code_core::remote::set_active(r.target());
                Some(r)
            }
            Err(e) => {
                return Err(anyhow::anyhow!("--remote setup failed: {e}"));
            }
        }
    } else {
        None
    };

    // Resolve Goal Mode. `--goal list` is a special "print goals and exit"
    // case that stays as a top-level escape hatch (typed enum doesn't
    // model "list"). Everything else goes through `GoalSelection::resolve`
    // so the create-vs-resume decision is explicit and combinations of
    // `--goal` + `--resume` are rejected at parse time.
    if matches!(cli.goal.as_deref(), Some("list")) {
        let goals = dtcloud_code_core::goal::list_goals(None);
        if goals.is_empty() {
            eprintln!(
                "No goals yet. Start one with: dtcode --goal \"<objective>\" \"<first prompt>\""
            );
        } else {
            // 预算（[goal].budget_tokens）只影响显示；读不到配置就不显示
            // budget 段（spent 仍显示——goals.db 是事实源）。
            let budget = dtcloud_code_config::load(None, None)
                .ok()
                .map(|c| c.goal.budget_tokens)
                .unwrap_or(0);
            eprintln!("Goals (newest activity first):");
            for gi in &goals {
                let spent_disp = if budget > 0 {
                    format!("spent={}/{}", gi.spent_tokens, budget)
                } else {
                    format!("spent={}", gi.spent_tokens)
                };
                let paused_marker = if gi.handoff_note.is_some() {
                    "  ⛔budget-paused (--budget-reset to resume)"
                } else {
                    ""
                };
                eprintln!(
                    "  {}  [{}]  ckpt={}  {}{:>8}  {:<60}",
                    gi.id,
                    gi.status.as_str(),
                    gi.checkpoint_count,
                    spent_disp,
                    paused_marker,
                    gi.description.chars().take(60).collect::<String>()
                );
            }
        }
        return Ok(());
    }

    // Global-flag resolution (used when no subcommand was given / for the
    // positional-prompt path). The subcommand-level --resume / --goal-mode
    // override this when present.
    let goal_from_global =
        commands::GoalSelection::resolve(cli.goal.as_deref(), cli.resume.as_deref(), None, None)?;

    // If a positional prompt is given without a subcommand, treat as run.
    // This enables the AtomCode-like `dtcode "explain this"` workflow.
    match cli.command {
        None => {
            if let Some(prompt) = cli.prompt {
                let prompt = commands::resolve_prompt_arg(&prompt)?;
                commands::run(commands::RunConfig {
                    prompt: &prompt,
                    model_override: cli.model.as_deref(),
                    max_steps: cli.max_steps,
                    yolo: cli.yolo,
                    auto: cli.auto,
                    use_planner: cli.planner,
                    sandbox_mode,
                    approval_policy,
                    goal: goal_from_global.clone(),
                    budget_reset: cli.budget_reset,
                    output_format: cli.output_format,
                    resume_session: cli.session.as_deref(),
                    continue_session: cli.continue_session,
                    output_file: cli.output_file.as_deref(),
                    add_dirs: &cli.add_dir,
                })
                .await?;
            } else {
                // No prompt and no subcommand: default to interactive chat
                // (equivalent to `--chat`). `--chat` flag is accepted but now
                // redundant; explicit setup is via the `setup` subcommand.
                if cli.simple {
                    commands::chat::chat(
                        cli.model.as_deref(),
                        cli.max_steps,
                        cli.yolo,
                        cli.auto,
                        None,
                        false,
                    )
                    .await?;
                } else {
                    commands::chat::chat_tui(
                        cli.model.as_deref(),
                        cli.max_steps,
                        cli.yolo,
                        cli.auto,
                        None,
                        false,
                    )
                    .await?;
                }
            }
        }
        Some(Commands::Run {
            prompt,
            model,
            max_steps,
            yolo,
            planner,
            goal_mode,
            resume,
        }) => {
            // Subcommand-level --goal-mode/--resume override the global flags via
            // `GoalSelection::resolve` (which itself enforces the
            // create+resume rejection). The global value is used as a
            // fallback only when no subcommand-level flag was set.
            let sub_goal = commands::GoalSelection::resolve(
                cli.goal.as_deref(),
                cli.resume.as_deref(),
                resume.as_deref(),
                goal_mode.as_deref(),
            )?;
            let prompt = prompt.or_else(|| {
                // If Run subcommand has no prompt, use the top-level positional.
                if !cli.prompt.as_deref().unwrap_or("").is_empty() {
                    cli.prompt
                } else {
                    None
                }
            });
            match prompt {
                Some(p) => {
                    let p = commands::resolve_prompt_arg(&p)?;
                    commands::run(commands::RunConfig {
                        prompt: &p,
                        model_override: model.as_deref().or(cli.model.as_deref()),
                        max_steps: max_steps.or(cli.max_steps),
                        yolo: yolo || cli.yolo,
                        auto: cli.auto,
                        use_planner: planner || cli.planner,
                        sandbox_mode,
                        approval_policy,
                        goal: sub_goal,
                        budget_reset: cli.budget_reset,
                        output_format: cli.output_format,
                        resume_session: cli.session.as_deref(),
                        continue_session: cli.continue_session,
                        output_file: cli.output_file.as_deref(),
                        add_dirs: &cli.add_dir,
                    })
                    .await?
                }
                None => {
                    eprintln!("⚠  No prompt provided. Usage: dtcode run \"<prompt>\"");
                    std::process::exit(1);
                }
            }
        }
        Some(Commands::Chat {
            model,
            max_steps,
            yolo,
            simple,
            daemon,
            resume,
        }) => {
            let model = model.or_else(|| cli.model.clone());
            let max_steps = max_steps.or(cli.max_steps);
            let yolo = yolo || cli.yolo;
            // attach（M3）当前为行式界面：`chat --daemon` 走 attach REPL，
            // 不进 TUI（TUI turn attach 属后续切片，见 m2-complete 遗留清单）。
            if daemon || simple || cli.simple {
                commands::chat::chat(
                    model.as_deref(),
                    max_steps,
                    yolo,
                    cli.auto,
                    resume.as_deref(),
                    daemon,
                )
                .await?;
            } else {
                commands::chat::chat_tui(
                    model.as_deref(),
                    max_steps,
                    yolo,
                    cli.auto,
                    resume.as_deref(),
                    daemon,
                )
                .await?;
            }
        }
        Some(Commands::Serve {
            addr,
            model,
            max_steps,
            yolo,
            allow_public_bind,
        }) => {
            commands::serve::serve(
                &addr,
                model.as_deref().or(cli.model.as_deref()),
                max_steps.or(cli.max_steps),
                yolo || cli.yolo,
                cli.auto,
                allow_public_bind,
            )
            .await?
        }
        Some(Commands::Webui {
            addr,
            model,
            max_steps,
            yolo,
            allow_public_bind,
        }) => {
            commands::webui_cmd::webui(
                Some(&addr),
                model.as_deref().or(cli.model.as_deref()),
                max_steps.or(cli.max_steps),
                yolo || cli.yolo,
                cli.auto,
                allow_public_bind,
            )
            .await?
        }
        Some(Commands::Daemon { command }) => commands::daemon::run(command).await?,
        Some(Commands::Plugin { action }) => commands::plugin::run(action).await?,
        Some(Commands::Mcp { action }) => commands::mcp_cmd::run(action).await?,
        Some(Commands::Acp) => {
            commands::acp_serve::serve(
                cli.model.as_deref(),
                cli.max_steps,
                cli.yolo,
                cli.sandbox,
                cli.ask_for_approval,
            )
            .await?
        }
        Some(Commands::Trust { action }) => commands::trust_cmd::run(action)?,
        Some(Commands::Feishu {
            addr,
            model,
            max_steps,
            yolo,
        }) => {
            commands::feishu::feishu(
                &addr,
                model.as_deref().or(cli.model.as_deref()),
                max_steps.or(cli.max_steps),
                yolo || cli.yolo,
                cli.auto,
            )
            .await?
        }
        Some(Commands::Wecom {
            addr,
            webhook_url,
            model,
            max_steps,
        }) => {
            commands::wecom::wecom(
                &addr,
                webhook_url,
                model.as_deref().or(cli.model.as_deref()),
                max_steps.or(cli.max_steps),
                cli.auto,
                cli.yolo,
            )
            .await?
        }
        Some(Commands::Login {
            issuer,
            client_id,
            client_secret,
            port,
        }) => commands::login::login(&issuer, client_id, client_secret, port).await?,
        Some(Commands::Logout { issuer }) => commands::login::logout(&issuer)?,
        Some(Commands::New { project_type, name }) => {
            commands::new_project(&project_type, name.as_deref()).await?;
        }
        Some(Commands::Memory { action }) => commands::memory_cmd::run(&action)?,
        Some(Commands::Init { mode, force }) => commands::init::init(mode.as_deref(), force)?,
        Some(Commands::Update {
            component,
            check,
            strict,
            pin,
            project_root,
        }) => {
            commands::update::run(
                component.as_deref(),
                check,
                strict,
                pin.as_deref(),
                project_root.as_deref(),
            )
            .await?;
        }
        Some(Commands::CheckSelf) => {
            commands::self_update::check_only().await?;
        }
        Some(Commands::UpdateSelf { yes }) => {
            commands::self_update::apply_update(yes).await?;
        }
        Some(Commands::TaskRun { task_id }) => commands::task_run::run_task(&task_id).await?,
        Some(Commands::TaskRunCancel { task_id }) => {
            commands::task_run::cancel_task(&task_id).await?
        }
        Some(Commands::Completions { .. }) => {
            // Handled above (before tracing init). This branch is
            // unreachable but required for match exhaustiveness.
            unreachable!("completions subcommand is handled before main()")
        }
        Some(Commands::Doctor) => {
            // Handled above (before tracing init). Unreachable but
            // required for match exhaustiveness.
            unreachable!("doctor subcommand is handled before main()")
        }
        Some(Commands::Config) => commands::config_cmd::run().await?,
        Some(Commands::Models { model, json }) => {
            commands::models_cmd::run(model.as_deref(), json)?
        }
        Some(Commands::Setup) => commands::setup().await?,
    }

    // After a successful run, if the worktree is being kept, tell the user how
    // to promote or discard it. (Discard mode is silent — Drop already removed it.)
    if let Some(wt) = &_worktree_guard {
        if !cli.worktree_discard {
            eprintln!("{}", wt.kept_notice());
        }
    }

    // 统一在这里上报仍存活的后台任务：run 这类一次性命令没有独立退出钩子，
    // repl / TUI 已各自报过的情况由 bg_registry 的一次性守卫去重。
    dtcloud_code_tool_builtin::bg_registry::report_surviving();

    Ok(())
}

/// clap value parser for `--sandbox` (delegates to `SandboxMode::from_str`).
fn parse_sandbox(s: &str) -> Result<dtcloud_code_permission::SandboxMode, String> {
    use std::str::FromStr;
    dtcloud_code_permission::SandboxMode::from_str(s)
}

/// clap value parser for `--ask-for-approval` (delegates to `ApprovalPolicy::from_str`).
fn parse_approval(s: &str) -> Result<dtcloud_code_permission::ApprovalPolicy, String> {
    use std::str::FromStr;
    dtcloud_code_permission::ApprovalPolicy::from_str(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_goal_mode_parses_an_explicit_goal_id() {
        let cli =
            Cli::try_parse_from(["dtcode", "run", "prompt", "--goal-mode", "goal-1"]).unwrap();
        match cli.command {
            Some(Commands::Run { goal_mode, .. }) => {
                assert_eq!(goal_mode.as_deref(), Some("goal-1"))
            }
            _ => panic!("expected run command"),
        }
    }

    /// `--goal <anything>` (the previous "new" sentinel is gone) maps to
    /// `Create { description }`. Anything non-empty is treated as the
    /// objective for a brand-new goal — there is no longer a special "new"
    /// magic value that did create and a magic-less string that fell
    /// through to "resume by this id".
    #[test]
    fn goal_string_creates_with_description() {
        let sel = commands::GoalSelection::resolve(Some("fix the bug"), None, None, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            sel,
            commands::GoalSelection::Create {
                description: "fix the bug".to_string()
            }
        );
    }

    /// The old sentinel `"new"` is no longer a magic value — it now means
    /// "create a goal whose description is literally the four characters
    /// `new`". Previously it was the ONLY string that created a goal.
    #[test]
    fn goal_string_new_no_longer_a_sentinel() {
        let sel = commands::GoalSelection::resolve(Some("new"), None, None, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            sel,
            commands::GoalSelection::Create {
                description: "new".to_string()
            },
            "`new` is now a literal description, not a magic value"
        );
    }

    #[test]
    fn resume_and_goal_mode_both_resume() {
        let from_resume = commands::GoalSelection::resolve(None, Some("g-1"), None, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            from_resume,
            commands::GoalSelection::Resume {
                id: "g-1".to_string()
            }
        );

        let from_goal_mode = commands::GoalSelection::resolve(None, None, None, Some("g-2"))
            .unwrap()
            .unwrap();
        assert_eq!(
            from_goal_mode,
            commands::GoalSelection::Resume {
                id: "g-2".to_string()
            }
        );
    }

    #[test]
    fn goal_and_resume_combined_is_rejected() {
        // Regression: previously the CLI silently resolved to whatever the
        // last-set field was, which could resume when the user meant create
        // (or vice versa). Now it's a hard error with a clear message.
        let err = commands::GoalSelection::resolve(Some("create me"), Some("g-1"), None, None)
            .expect_err("--goal + --resume must error");
        assert!(err.to_string().contains("cannot be combined"), "got: {err}");
    }

    #[test]
    fn subcommand_resume_overrides_global_goal() {
        // The subcommand is the more specific scope, so a `--resume` on
        // `dtcode run --resume X` overrides a global `--goal "..."`. We
        // don't error here — the user typically meant the subcommand value
        // and left the global flag on by mistake.
        let sel = commands::GoalSelection::resolve(Some("ignored"), None, Some("winner"), None)
            .unwrap()
            .unwrap();
        assert_eq!(
            sel,
            commands::GoalSelection::Resume {
                id: "winner".to_string()
            }
        );
    }

    #[test]
    fn goal_list_is_rejected_outside_top_level_shortcut() {
        // `--goal list` is handled at the very top of `main` before the
        // typed resolver runs; if it ever leaks through (e.g. someone
        // bypasses the shortcut), the resolver must reject it rather than
        // try to create a goal whose description is "list".
        let err = commands::GoalSelection::resolve(Some("list"), None, None, None)
            .expect_err("--goal list must be rejected here");
        assert!(err.to_string().contains("list"), "got: {err}");
    }

    #[test]
    fn empty_goal_string_is_rejected() {
        // `--goal ""` (clap accepts this if the user passes an explicit
        // empty value) would silently create a goal with no description;
        // fail loudly instead.
        let err = commands::GoalSelection::resolve(Some(""), None, None, None)
            .expect_err("empty --goal must error");
        assert!(err.to_string().contains("non-empty"), "got: {err}");
    }
}
