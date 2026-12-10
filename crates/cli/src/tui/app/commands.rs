//! TUI slash 命令与本地 shell 命令处理（`impl TuiRuntime`）。
//!
//! 每个 handler 对应原 `run_tui` 巨型函数中的一个 `continue` 分支；
//! `dispatch_user_input` 保持原有的守卫顺序与语义，未命中的输入
//! 返回 `InputFlow::AgentTurn` 交给 agent turn 执行。

use super::runtime::TuiRuntime;
use crate::tui::app_config::{build_background_agent, refresh_git_branch_async, WEBUI_HANDLE};
use crate::tui::state::ChatEntry;
use crate::webui;
use std::sync::Arc;

/// `dispatch_user_input` 的结果：输入已被命令 handler 消费，
/// 或应当作为普通 prompt 进入 agent turn。
pub(crate) enum InputFlow {
    Handled,
    AgentTurn,
}

/// git 工作流命令（/undo /diff /changes /discard）的守卫条件，
/// 与原巨型函数中的 `if` 完全一致（注意 `&&` 优先于 `||`）。
fn is_git_command(user_input: &str) -> bool {
    user_input.starts_with('/') && matches!(user_input, "/undo" | "/diff" | "/changes" | "/discard")
        || user_input.starts_with("/discard ")
}

/// `/btw` 子命令解析结果（cmd_btw 的纯逻辑面，可测）。
pub(crate) enum BtwAction {
    /// 旁路提问（trim 后的问题文本）。
    Ask(String),
    /// 丢弃旁路会话。
    Discard,
    /// 帮助 / 空参。
    Help,
}

/// 解析 `/btw ...`：`discard` / `help` 为精确子命令（trim 后），其余整体作为提问。
pub(crate) fn parse_btw(s: &str) -> BtwAction {
    let args = s.strip_prefix("/btw").unwrap_or("").trim();
    match args {
        "" | "help" => BtwAction::Help,
        "discard" => BtwAction::Discard,
        _ => BtwAction::Ask(args.to_string()),
    }
}

/// 通用 slash 命令块的守卫条件，与原巨型函数中的排除列表完全一致。
fn is_generic_slash_command(user_input: &str) -> bool {
    user_input.starts_with('/')
        && user_input != "/new"
        && !user_input.starts_with("/sidebar ")
        && user_input != "/sidebar"
        && !user_input.starts_with("/mode ")
        && user_input != "/mode"
        && !user_input.starts_with("/add-dir ")
        && user_input != "/add-dir"
        && !user_input.starts_with("/skill ")
        && user_input != "/skill"
        && !user_input.starts_with("/webui ")
        && user_input != "/webui"
        && !user_input.starts_with("/discard ")
        && user_input != "/discard"
        && !user_input.starts_with("/resume ")
        && user_input != "/resume"
        && user_input != "/sessions"
        && !user_input.starts_with("/loop")
        && !user_input.starts_with("/app")
        && !user_input.starts_with("/usage")
        && !user_input.starts_with("/route")
        && !user_input.starts_with("/model")
        && !matches!(user_input, "/undo" | "/diff" | "/changes")
}

impl TuiRuntime {
    /// 分发一次提交的用户输入。守卫顺序与原 `run_tui` 的 if 链一致。
    pub(crate) async fn dispatch_user_input(
        &mut self,
        user_input: &str,
    ) -> anyhow::Result<InputFlow> {
        // `/new` — abandon the current session and start a
        // fresh one. Mints a new session id, resets the
        // agent's in-memory + system prompt, clears the
        // transcript, and rewrites the project pointer so the
        // next launch resumes THIS new conversation instead
        // of the old one.
        if user_input == "/new" {
            self.cmd_new_session();
            return Ok(InputFlow::Handled);
        }

        // `/autopilot` — 自动驾驶开关（stop 条件见 app/autopilot.rs 模块文档）。
        // Handled before the generic slash block。
        if user_input == "/autopilot" || user_input.starts_with("/autopilot ") {
            let message = self.cmd_autopilot(user_input);
            self.app.entries.push(ChatEntry::System(message));
            return Ok(InputFlow::Handled);
        }

        // `/btw` — 旁路会话（RFC btw_side_session_rfc；停止条件见
        // execute_side_turn / RFC 拍板点 D4）。
        if user_input == "/btw" || user_input.starts_with("/btw ") {
            let message = self.cmd_btw(user_input).await;
            self.app
                .visible_entries_mut()
                .push(ChatEntry::System(message));
            return Ok(InputFlow::Handled);
        }

        // `!cmd` — local shell (对标参仓 `services.rs` `handle_local_shell`).
        // Execute the command directly, WITHOUT going through the agent.
        if let Some(cmd) = user_input.strip_prefix('!') {
            self.cmd_local_shell(cmd).await;
            return Ok(InputFlow::Handled);
        }

        // `/sidebar [full|compact|hidden|toggle]` — 设置或切换侧边栏状态。
        // 空参数或 toggle/cycle 等价于 Ctrl+B 三态循环。
        // 立即落盘 `~/.dtcloud-code/ui-state.json`,与 Ctrl+B / 鼠标点击同一路径。
        if user_input == "/sidebar" || user_input.starts_with("/sidebar ") {
            self.cmd_sidebar(user_input);
            return Ok(InputFlow::Handled);
        }

        // `/mode` — runtime hot-switch of sandbox+approval.
        // Handled before the generic slash block because (a) it
        // takes an argument and (b) it rebuilds Gate+Sandbox via
        // the permission crate directly (the build_* helpers in
        // commands/mod.rs are private).
        if user_input == "/mode" || user_input.starts_with("/mode ") {
            self.cmd_mode(user_input);
            return Ok(InputFlow::Handled);
        }

        // `/add-dir <path>` — runtime add of a writable dir.
        // Mirrors the chat REPL handler; canonicalise + dedupe
        // + rebuild sandbox with current preset preserved.
        if user_input == "/add-dir" || user_input.starts_with("/add-dir ") {
            self.cmd_add_dir(user_input);
            return Ok(InputFlow::Handled);
        }

        // Handle `/skill` — list and invoke skills (对标参仓 skill 菜单 UI).
        if user_input == "/skill" || user_input.starts_with("/skill ") {
            self.cmd_skill(user_input).await;
            return Ok(InputFlow::Handled);
        }

        // Handle `/webui` — start/stop the in-process webui
        // server (对标参仓 AtomCode `/webui`)。Starts a
        // background axum task sharing the same provider and
        // registry as the TUI agent, with a one-time auth token.
        if user_input == "/webui" || user_input.starts_with("/webui ") {
            self.cmd_webui(user_input).await;
            return Ok(InputFlow::Handled);
        }

        if is_git_command(user_input) {
            self.cmd_git(user_input).await;
            return Ok(InputFlow::Handled);
        }

        // Generic slash commands not yet handled above.
        if is_generic_slash_command(user_input) {
            self.cmd_generic_slash(user_input).await;
            return Ok(InputFlow::Handled);
        }

        Ok(InputFlow::AgentTurn)
    }

    fn cmd_new_session(&mut self) {
        let new_id = dtcloud_code_core::session_store::new_session_id();
        self.agent.set_session_id(new_id.clone());
        self.agent.clear_session();
        self.app.entries.clear();
        let _ = dtcloud_code_core::session_store::save_last_session(&self.project_key, &new_id);
        self.app
            .entries
            .push(ChatEntry::System("已开启新会话".to_string()));
    }

    async fn cmd_local_shell(&mut self, cmd: &str) {
        let cmd = cmd.trim();
        if !cmd.is_empty() {
            self.app.entries.push(ChatEntry::System(format!("$ {cmd}")));
            match tokio::process::Command::new("sh")
                .arg("-c")
                .arg(cmd)
                .output()
                .await
            {
                Ok(output) => {
                    if !output.stdout.is_empty() {
                        let s = String::from_utf8_lossy(&output.stdout);
                        self.app
                            .entries
                            .push(ChatEntry::System(s.trim_end().to_string()));
                    }
                    if !output.stderr.is_empty() {
                        let s = String::from_utf8_lossy(&output.stderr);
                        self.app.entries.push(ChatEntry::System(format!(
                            "\x1b[31m{}\x1b[0m",
                            s.trim_end()
                        )));
                    }
                    if !output.status.success() {
                        self.app.entries.push(ChatEntry::System(format!(
                            "\x1b[31mexit code: {}\x1b[0m",
                            output.status
                        )));
                    }
                }
                Err(e) => {
                    self.app
                        .entries
                        .push(ChatEntry::System(format!("\x1b[31m命令错误: {e}\x1b[0m")));
                }
            }
        }
    }

    fn cmd_sidebar(&mut self, user_input: &str) {
        let args = user_input.strip_prefix("/sidebar").unwrap_or("").trim();
        let new_mode = match args {
            "" | "toggle" => self.app.sidebar_mode.toggle(),
            "cycle" => self.app.sidebar_mode.cycle(),
            "full" | "show" | "on" => crate::tui::state::SidebarMode::Full,
            "compact" | "icon" => crate::tui::state::SidebarMode::Compact,
            "hidden" | "hide" | "off" => crate::tui::state::SidebarMode::Hidden,
            "status" => self.app.sidebar_mode, // 不切换,只显示当前状态
            _ => {
                self.app.entries.push(ChatEntry::System(
                    "\x1b[33m用法: /sidebar [full|compact|hidden|toggle|status]\x1b[0m".to_string(),
                ));
                return;
            }
        };
        if args != "status" {
            self.app.set_sidebar_mode(new_mode);
        }
        self.app
            .entries
            .push(ChatEntry::System(format!("侧边栏:{}", new_mode.label())));
    }

    fn cmd_mode(&mut self, user_input: &str) {
        let args = user_input.strip_prefix("/mode").unwrap_or("").trim();
        match dtcloud_code_permission::parse_mode_command(args) {
            Ok(Some(preset)) => {
                self.current_preset_idx = dtcloud_code_permission::ModePreset::all()
                    .iter()
                    .position(|p| p.name == preset.name)
                    .unwrap_or(self.current_preset_idx);
                self.apply_mode_preset(preset);
                self.app.entries.push(ChatEntry::System(format!(
                    "模式已切换 → {}",
                    preset.label()
                )));
            }
            Ok(None) => {
                self.app.entries.push(ChatEntry::System(
                    dtcloud_code_permission::ModePreset::help_text(),
                ));
            }
            Err(msg) => {
                self.app.entries.push(ChatEntry::System(msg));
            }
        }
    }

    fn cmd_add_dir(&mut self, user_input: &str) {
        let args = user_input.strip_prefix("/add-dir").unwrap_or("").trim();
        if args.is_empty() {
            let mut msg = String::from("额外可写目录:");
            if self.extra_dirs.is_empty() {
                msg.push_str("\n  (无)");
            } else {
                for p in &self.extra_dirs {
                    msg.push_str(&format!("\n  - {}", p.display()));
                }
            }
            msg.push_str("\n用法: /add-dir <path>");
            self.app.entries.push(ChatEntry::System(msg));
        } else {
            let candidate = std::path::PathBuf::from(args);
            if !candidate.exists() {
                self.app
                    .entries
                    .push(ChatEntry::System(format!("路径不存在: {args}")));
            } else if !candidate.is_dir() {
                self.app
                    .entries
                    .push(ChatEntry::System(format!("不是目录: {args}")));
            } else {
                match candidate.canonicalize() {
                    Ok(canonical) => {
                        if self.extra_dirs.contains(&canonical) {
                            self.app.entries.push(ChatEntry::System(format!(
                                "已在额外目录列表中: {}",
                                canonical.display()
                            )));
                        } else {
                            self.extra_dirs.push(canonical.clone());
                            let sb = crate::commands::build_sandbox_with_extras(
                                &self.config,
                                self.current_sandbox_mode,
                                &self.extra_dirs,
                            );
                            self.agent.set_sandbox(sb);
                            self.app.entries.push(ChatEntry::System(format!(
                                "已添加额外可写目录 → {} ({} 个额外目录)",
                                canonical.display(),
                                self.extra_dirs.len()
                            )));
                        }
                    }
                    Err(e) => {
                        self.app
                            .entries
                            .push(ChatEntry::System(format!("canonicalize 失败: {e}")));
                    }
                }
            }
        }
    }

    async fn cmd_skill(&mut self, user_input: &str) {
        let args = user_input.strip_prefix("/skill").unwrap_or("").trim();
        let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
        registry.load_all();
        if args.is_empty() {
            let skills = registry.user_invocable();
            if skills.is_empty() {
                self.app
                    .entries
                    .push(ChatEntry::System("No skills installed.".to_string()));
            } else {
                let mut msg = String::from("\x1b[1;36mAvailable skills:\x1b[0m");
                for s in &skills {
                    let hint = s.argument_hint.as_deref().unwrap_or("");
                    let hint_fmt = if hint.is_empty() {
                        String::new()
                    } else {
                        format!(" \x1b[33m[{hint}]\x1b[0m")
                    };
                    msg.push_str(&format!(
                        "\n  \x1b[1;33m/skill {}\x1b[0m{}  —  {}",
                        s.name, hint_fmt, s.description
                    ));
                }
                msg.push_str("\n\x1b[90m  Usage: /skill <name> [arguments]\x1b[0m");
                self.app.entries.push(ChatEntry::System(msg));
            }
            return;
        }
        // Parse name and optional arguments.
        let (name, skill_args) = match args.find(' ') {
            Some(pos) => (&args[..pos], args[pos + 1..].trim()),
            None => (args, ""),
        };
        // /skill 在 run() 之外执行，需手动纳入 SESSION_ID
        // task_local 作用域，使 `${CLAUDE_SESSION_ID}` 读到当前会话。
        let skill_sid = self.agent.session_id().to_string();
        match dtcloud_code_core::SESSION_ID
            .scope(skill_sid, registry.resolve_async(name, skill_args))
            .await
        {
            Some(resolved) => {
                let desc = registry
                    .get(name)
                    .map(|s| s.description.as_str())
                    .unwrap_or("");
                self.app.entries.push(ChatEntry::System(format!(
                    "\x1b[1;36mRunning skill: {name}\x1b[0m  {desc}"
                )));
                // Thinking indicator for skill execution
                self.app.entries.push(ChatEntry::Thinking {
                    start_time: std::time::Instant::now(),
                });
                // Run the resolved template through the agent.
                match self.run_turn_with_ui(&resolved).await {
                    Ok(turn_result) => {
                        self.app.turn_status = Some(turn_result.status);
                        for entry in turn_result.entries {
                            self.app.entries.push(entry);
                        }
                    }
                    Err(e) => {
                        self.app.turn_status = Some(dtcloud_code_core::agent::TurnStatus::Failed);
                        self.app
                            .entries
                            .push(ChatEntry::System(format!("Error: {e}")));
                    }
                }
                // End thinking for skill
                self.app
                    .entries
                    .retain(|e| !matches!(e, ChatEntry::Thinking { .. }));
                // Refresh git branch after the turn.
                refresh_git_branch_async(&mut self.app).await;
            }
            None => {
                let available: Vec<String> = registry
                    .list()
                    .iter()
                    .map(|s| format!("  {} — {}", s.name, s.description))
                    .collect();
                if available.is_empty() {
                    self.app.entries.push(ChatEntry::System(format!(
                        "skill '{name}' not found. No skills loaded."
                    )));
                } else {
                    self.app.entries.push(ChatEntry::System(format!(
                        "skill '{}' not found. Available:\n{}",
                        name,
                        available.join("\n")
                    )));
                }
            }
        }
    }

    async fn cmd_webui(&mut self, user_input: &str) {
        let args = user_input.strip_prefix("/webui").unwrap_or("").trim();
        if args.eq_ignore_ascii_case("stop") || args.eq_ignore_ascii_case("off") {
            // Stop the running webui server.
            let mut handle = WEBUI_HANDLE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(h) = handle.take() {
                h.abort();
                webui::clear_token();
                self.app
                    .entries
                    .push(ChatEntry::System("webui server stopped.".to_string()));
            } else {
                self.app
                    .entries
                    .push(ChatEntry::System("No webui server running.".to_string()));
            }
            return;
        }

        // Check if already running.
        {
            let handle = WEBUI_HANDLE.lock().unwrap_or_else(|e| e.into_inner());
            if handle.is_some() {
                self.app.entries.push(ChatEntry::System(
                    "\x1b[33mwebui server is already running. Use /webui stop to stop it first.\x1b[0m".to_string(),
                ));
                return;
            }
        }

        // Start the webui server.
        let token = webui::generate_token();
        let state = {
            // Build a per-session agent factory + pool
            // (multi-session: each X-Session-Id gets its
            // own agent). Mirrors `serve()`.
            // NOTE: web-served turns use a non-interactive gate (ask ⇒ deny),
            // consistent with `serve()`. Interactive TUI approvals do not apply
            // to the HTTP surface. The TUI's own chat agent is unaffected.
            // provider 走共享 cell（与 AppState 同一 Arc，/api/model/switch 热切换）。
            let provider_cell = Arc::new(std::sync::RwLock::new(self.provider.clone()));
            let factory = Arc::new(crate::commands::serve::ServeAgentFactory {
                provider: Arc::clone(&provider_cell),
                registry: self.registry.clone(),
                config: Arc::new(self.config.clone()),
                system_prompt: self.base_system_prompt.clone(),
                yolo: self.yolo,
                max_steps: self.webui_max_steps,
                max_subagent_depth: self.webui_max_subagent_depth,
                context_window: self.webui_context_window,
                auto_mode: false,
                quota_log: Arc::clone(&self.quota_log),
                schema_log: crate::commands::schema_metrics_log(),
                capability_candidates: Vec::new(),
                capability_log: None,
                mcp_disclosure: None,
                codemode: None,
            });
            let manager = Arc::new(
                dtcloud_code_core::session_manager::SessionManager::with_max_sessions(factory, 32),
            );
            crate::commands::serve::AppState {
                manager,
                registry: self.registry.clone(),
                config: Arc::new(self.config.clone()),
                modes: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
                watch: Arc::new(tokio::sync::Mutex::new(None)),
                provider: provider_cell,
                home_override: None,
                codemode: self.codemode.clone(),
            }
        };

        let router = crate::commands::serve::build_app(state);
        // Use a default webui port (different from serve's 8787).
        let bind_addr: std::net::SocketAddr = "127.0.0.1:18787".parse().expect("static addr");
        let listener = match tokio::net::TcpListener::bind(bind_addr).await {
            Ok(l) => l,
            Err(e) => {
                webui::clear_token();
                self.app.entries.push(ChatEntry::System(format!(
                    "\x1b[31mFailed to start webui server: {e}\x1b[0m"
                )));
                return;
            }
        };
        let actual_port = match listener.local_addr() {
            Ok(a) => a.port(),
            Err(e) => {
                webui::clear_token();
                self.app.entries.push(ChatEntry::System(format!(
                    "\x1b[31mFailed to start webui server: {e}\x1b[0m"
                )));
                return;
            }
        };
        let handle = tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, router).await {
                eprintln!("webui server error: {e}");
            }
        });
        *WEBUI_HANDLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        let url = format!("http://127.0.0.1:{actual_port}/?token={token}");
        // Open the browser (best-effort; fails silently in
        // headless / SSH environments).
        webui::open_browser(&url);
        self.app.entries.push(ChatEntry::System(format!(
            "\x1b[1;36mwebui server started\x1b[0m  \x1b[33m{url}\x1b[0m"
        )));
        self.app.entries.push(ChatEntry::System(
            "Use /webui stop to stop the server.".to_string(),
        ));
    }

    async fn cmd_git(&mut self, user_input: &str) {
        let handled = match user_input {
            "/undo" => match self.agent.git_workflow.clone() {
                Some(wf) => tokio::task::spawn_blocking(move || wf.undo())
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "无可回退（已在仓库根节点）".to_string()),
                None => "无可回退（已在仓库根节点）".to_string(),
            },
            "/diff" => {
                let d = match self.agent.git_workflow.clone() {
                    Some(wf) => tokio::task::spawn_blocking(move || wf.diff())
                        .await
                        .unwrap_or_default(),
                    None => String::new(),
                };
                if d.trim().is_empty() {
                    "Working tree clean — no diff vs HEAD.".to_string()
                } else {
                    d
                }
            }
            "/changes" => {
                let log = match self.agent.git_workflow.clone() {
                    Some(wf) => tokio::task::spawn_blocking(move || wf.log(20))
                        .await
                        .unwrap_or_default(),
                    None => Vec::new(),
                };
                if log.is_empty() {
                    "No auto-commits yet.".to_string()
                } else {
                    log.iter()
                        .map(|e| format!("{} {}", e.sha, e.subject))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            }
            // `/discard` (no arg): list changed files so the
            // user can pick one. `/discard <path>`: per-file
            // revert to HEAD (Edit History 档A).
            s if s == "/discard" || s.starts_with("/discard ") => {
                let arg = s.strip_prefix("/discard").unwrap_or("").trim();
                let wf_opt = self.agent.git_workflow.clone();
                if arg.is_empty() {
                    let list = match wf_opt {
                        Some(wf) => tokio::task::spawn_blocking(move || wf.changed_files())
                            .await
                            .unwrap_or_default(),
                        None => Vec::new(),
                    };
                    if list.is_empty() {
                        "工作区与 HEAD 一致（无文件可 discard）。".to_string()
                    } else {
                        let mut out =
                            String::from("当前与 HEAD 有差异的文件（/discard <path> 回滚单文件）:");
                        for p in &list {
                            out.push_str("\n  ");
                            out.push_str(p);
                        }
                        out
                    }
                } else {
                    let path = std::path::PathBuf::from(arg);
                    match wf_opt {
                        Some(wf) => {
                            let res = tokio::task::spawn_blocking(move || wf.discard_file(&path))
                                .await
                                .unwrap_or_else(|e| Err(e.to_string()));
                            match res {
                                Ok(msg) => msg,
                                Err(e) => format!("[discard failed: {e}]"),
                            }
                        }
                        None => "git workflow 未配置.".to_string(),
                    }
                }
            }
            // All commands entering this block are guarded
            // by the `if` above — this is a defensive
            // fallback in case the two lists drift.
            _ => format!("[未知命令: {user_input}]"),
        };
        self.app.entries.push(ChatEntry::System(handled));
    }

    async fn cmd_generic_slash(&mut self, user_input: &str) {
        let result = match user_input {
            "/help" | "/h" => Self::help_text(),
            "/clear" => {
                self.agent.clear_session();
                self.app.entries.clear();
                "对话已清除。".to_string()
            }
            "/cost" => {
                let (p, c) = self.agent.token_usage();
                let total = p + c;
                format!("Token 使用: {p} prompt + {c} completion = {total} 总计")
            }
            s if s == "/context" || s == "/compact" => {
                if s == "/compact" {
                    let result = self.agent.compact_session().await;
                    match result {
                        Ok(folded) => {
                            if folded == 0 {
                                "没有可压缩的消息（消息太少或已是摘要）。".to_string()
                            } else {
                                let (msgs, tokens) = self.agent.context_stats();
                                format!(
                                    "已压缩 {folded} 条消息。当前: {msgs} 消息 / ~{tokens} tokens"
                                )
                            }
                        }
                        Err(e) => format!("\x1b[31m压缩失败: {e}\x1b[0m"),
                    }
                } else {
                    let count = self.agent.session().messages().len();
                    format!("当前会话: {count} 条消息")
                }
            }
            s if s == "/recall" || s.starts_with("/recall ") => {
                let query = s.strip_prefix("/recall").unwrap_or("").trim().to_string();
                if query.is_empty() {
                    let sid = self.agent.session_id().to_string();
                    match tokio::task::spawn_blocking(move || {
                        dtcloud_code_core::recall::count_archived(&sid)
                    })
                    .await
                    {
                        Ok(Ok(0)) => {
                            "本会话没有归档消息（还没压缩过，或压缩未折叠任何内容）。".to_string()
                        }
                        Ok(Ok(count)) => format!(
                            "本会话已归档 {count} 条消息。用法: /recall <检索词>（子串匹配，最多取回 {} 条）",
                            dtcloud_code_core::recall::DEFAULT_RECALL_LIMIT
                        ),
                        Ok(Err(e)) => format!("\x1b[31m读取归档失败: {e}\x1b[0m"),
                        Err(e) => format!("\x1b[31m归档查询任务异常: {e}\x1b[0m"),
                    }
                } else {
                    let sid = self.agent.session_id().to_string();
                    let needle = query.clone();
                    match tokio::task::spawn_blocking(move || {
                        dtcloud_code_core::recall::search(
                            &sid,
                            &needle,
                            dtcloud_code_core::recall::DEFAULT_RECALL_LIMIT,
                        )
                    })
                    .await
                    {
                        Ok(Ok(matches)) if matches.is_empty() => format!(
                            "归档中没有匹配「{query}」的消息。试试更短的检索词，或 /recall 看归档规模。"
                        ),
                        Ok(Ok(matches)) => {
                            let count = matches.len();
                            let block = dtcloud_code_core::recall::format_block(&query, &matches);
                            // 同时落库与进内存：后续轮次、resume 后仍可见。
                            self.agent.push_user_message(
                                dtcloud_code_core::message::Message::user(block),
                            );
                            format!(
                                "已从归档召回 {count} 条匹配「{query}」的消息并注入当前上下文。"
                            )
                        }
                        Ok(Err(e)) => format!("\x1b[31m检索归档失败: {e}\x1b[0m"),
                        Err(e) => format!("\x1b[31m归档检索任务异常: {e}\x1b[0m"),
                    }
                }
            }
            "/sessions" => {
                match tokio::task::spawn_blocking(dtcloud_code_core::session_store::list_sessions)
                    .await
                {
                    Ok(Ok(sessions)) if sessions.is_empty() => "没有保存的会话。".to_string(),
                    Ok(Ok(sessions)) => {
                        let mut msg = format!("\x1b[1m已保存的会话 ({}):\x1b[0m", sessions.len());
                        for s in &sessions {
                            let title = if s.title.is_empty() {
                                &s.preview
                            } else {
                                &s.title
                            };
                            msg.push_str(&format!(
                                "\n  \x1b[36m{}\x1b[0m  [{} turn / {} msg]  {}\n    \x1b[90m{} · {} · 恢复点: {}\x1b[0m",
                                s.id.chars().take(16).collect::<String>(),
                                s.turn_count,
                                s.message_count,
                                title.chars().take(60).collect::<String>(),
                                if s.model.is_empty() { "默认模型" } else { &s.model },
                                s.updated_at,
                                s.recovery_point.chars().take(60).collect::<String>(),
                            ));
                        }
                        msg
                    }
                    Ok(Err(error)) => format!("\x1b[31m读取会话列表失败: {error}\x1b[0m"),
                    Err(error) => format!("\x1b[31m会话列表任务异常: {error}\x1b[0m"),
                }
            }
            s if s == "/loop" || s.starts_with("/loop ") => self.cmd_loop(s),
            s if s == "/route" || s.starts_with("/route ") => self.cmd_route(s),
            s if s == "/model" || s.starts_with("/model ") => self.cmd_model(s),
            "/app" => {
                let port = 18787u16;
                let ip = super::detect_local_ip();
                let url = format!("http://{ip}:{port}");
                format!(
                    "\x1b[1;36m♻ 移动端访问\x1b[0m\n  {url}\n  确保手机和电脑在同一局域网，在手机浏览器中打开。\n  如果 serve 未启动，请运行 /webui。"
                )
            }
            s if s == "/usage" || s.starts_with("/usage ") => self.cmd_usage(),
            s if s.starts_with("/resume ") => self.cmd_resume(s).await,
            s if s.starts_with("/distill") => self.cmd_distill(s),
            s if s.starts_with("/bg ") => self.cmd_bg(s),
            s if s == "/automation" || s.starts_with("/automation ") => {
                self.cmd_automation(s).await
            }
            s if s.starts_with("/plugin") => Self::cmd_plugin(s).await,
            s if s.starts_with("/image") => Self::cmd_image(s),
            "/" => Self::slash_menu_text(),
            _ => {
                format!("\x1b[33m未知命令: {user_input}\x1b[0m\n输入 /help 查看可用命令")
            }
        };
        self.app.entries.push(ChatEntry::System(result));
    }

    fn help_text() -> String {
        crate::commands::slash_catalog::render_help("tui", false)
    }

    fn slash_menu_text() -> String {
        let mut msg = crate::commands::slash_catalog::render_help("tui", true);
        msg.push_str("\n  输入 !<cmd> 直接执行 shell 命令");
        msg
    }

    fn cmd_loop(&mut self, s: &str) -> String {
        let args = s.strip_prefix("/loop").unwrap_or("").trim();
        if args.is_empty() || args == "help" {
            "\x1b[1m/loop — 重复执行任务\x1b[0m\n  /loop <prompt>      启动循环（最大100轮）\n  /loop stop          停止\n  /loop status        查看状态\n  /loop max <N> <p>   指定迭代次数".to_string()
        } else if args == "stop" {
            "循环已停止。".to_string()
        } else if args == "status" || args == "s" {
            "循环状态: 空闲（TUI中后台循环需通过REPL触发）".to_string()
        } else {
            let (max, prompt) = if let Some(rest) = args.strip_prefix("max ") {
                let mut parts = rest.splitn(2, ' ');
                let max_str = parts.next().unwrap_or("10");
                let p = parts.next().unwrap_or("").to_string();
                (max_str.parse().unwrap_or(10u32), p)
            } else {
                (100u32, args.to_string())
            };
            if prompt.is_empty() {
                "/loop 需要提供任务描述。".to_string()
            } else {
                let provider = self.provider.clone();
                let registry = self.registry.clone();
                let qc = Arc::clone(&self.quota_config);
                let ql = Arc::clone(&self.quota_log);
                let prompt_owned = prompt.clone();
                tokio::spawn(async move {
                    let mut agent =
                        build_background_agent(provider, registry, qc, ql, prompt_owned.clone());
                    for i in 0..max {
                        if agent.run(&prompt_owned).await.is_err() {
                            break;
                        }
                        if i > 0 && i % 10 == 0 {
                            // periodic break for long loops
                        }
                    }
                });
                format!("\x1b[1;36m♻ 循环启动: \"{prompt}\" (最多{max}轮)\x1b[0m")
            }
        }
    }

    /// `/autopilot [on|off|status|max <N>]` — 自动驾驶开关与链参数。
    ///
    /// 开启后（mode 语义，保持到显式 off）：每条用户消息的 turn 落定后，
    /// 本地生成的下一步建议直接作为下一轮输入执行，每轮完成把自动提交
    /// 推上远端（master/main 拒推），直到无建议 / 失败 / 取消 / 达上限。
    /// 配合 auto / yolo 权限 preset 使用（建议驱动的轮次仍受权限门约束）。
    fn cmd_autopilot(&mut self, s: &str) -> String {
        let args = s.strip_prefix("/autopilot").unwrap_or("").trim();
        match args {
            "" | "help" => {
                "\x1b[1m/autopilot — 自动驾驶\x1b[0m\n  /autopilot on       开启：自动接受推荐，每轮自动 commit&push\n  /autopilot off      关闭\n  /autopilot status   查看状态\n  /autopilot max <N>  每条链的轮数上限（默认 10）\n建议配合 /mode auto 或 yolo 使用；Esc / Ctrl-C 取消当前轮即停链。".to_string()
            }
            "on" => {
                // 自动驾驶以「下一步建议」为燃料：引擎关着就没法开。
                if !self.config.chat.prompt_suggestions {
                    return "\x1b[33m需要先开启 [chat].prompt_suggestions（config.toml）——自动驾驶以它生成的建议为燃料。\x1b[0m".to_string();
                }
                self.app.autopilot = true;
                self.app.autopilot_turns = 0;
                "\x1b[1;36m♾ 自动驾驶已开启\x1b[0m — turn 结束自动接受推荐继续，每轮自动 commit&push（master/main 拒推）。Esc 取消当前轮即停链；/autopilot off 关闭。".to_string()
            }
            "off" => {
                self.app.autopilot = false;
                "♾ 自动驾驶已关闭。".to_string()
            }
            "status" | "s" => {
                let state = if self.app.autopilot { "\x1b[1;36m开启\x1b[0m" } else { "\x1b[33m关闭\x1b[0m" };
                format!("自动驾驶: {state}（本轮链 {}/{} 轮）", self.app.autopilot_turns, self.app.autopilot_max)
            }
            rest => {
                let Some(n) = rest.strip_prefix("max ").map(str::trim).and_then(|v| v.parse::<u32>().ok()).filter(|n| (1..=100).contains(n)) else {
                    return "\x1b[33m用法: /autopilot on|off|status|max <N>（1–100）\x1b[0m".to_string();
                };
                self.app.autopilot_max = n;
                format!("♾ 自动驾驶轮数上限 = {n}。")
            }
        }
    }

    /// `/btw [help|discard|<问题>]` — 旁路问答。核心语义（RFC
    /// btw_side_session_rfc）：独立临时 Agent（ReadOnly 工具集、不落库、
    /// TUI 退出即丢），主线主线上下文零污染。提问自动切到旁路视图；
    /// 主 turn 进行中拒绝（v1 串行）。
    async fn cmd_btw(&mut self, s: &str) -> String {
        match parse_btw(s) {
            BtwAction::Help => {
                "\u{1b}[1m/btw \u{2014} 旁路问答\u{1b}[0m\n  /btw <问题>        旁路提问（自动切到旁路视图；不进主线上下文、不落库）\n  /btw discard       丢弃旁路会话\n  Ctrl+/             主/旁路视图切换\n旁路会话为只读工具集（不写作）；主任务进行中无法旁路提问。"
                    .to_string()
            }
            BtwAction::Discard => {
                let existed = self.side_agent.take().is_some();
                self.app.discard_side_session();
                if existed {
                    "旁路会话已丢弃。".to_string()
                } else {
                    "没有进行中的旁路会话。".to_string()
                }
            }
            BtwAction::Ask(prompt) => {
                if self
                    .app
                    .turn_status
                    .as_ref()
                    .is_some_and(|st| st.is_active())
                {
                    return "主任务进行中——旁路提问等主任务结束后再试。".to_string();
                }
                self.app.side_view = true;
                match self.execute_side_turn(&prompt).await {
                    Ok(()) => "（旁路回答已生成——Ctrl+/ 切换视图，/btw discard 丢弃。）".to_string(),
                    Err(e) => format!("旁路提问失败：{e}"),
                }
            }
        }
    }
    fn cmd_route(&mut self, s: &str) -> String {
        let args = s.strip_prefix("/route").unwrap_or("").trim();
        match args {
            "" | "help" => "\x1b[1m/route — 模型自动路由\x1b[0m\n  /route auto    启用\n  /route off     禁用\n  /route status  状态".to_string(),
            "auto" | "on" => {
                self.app.routing_enabled = true;
                "\x1b[1;36m模型路由已启用\x1b[0m — 任务类型自动选择模型 (配置: config.toml [routing])".to_string()
            }
            "off" => { self.app.routing_enabled = false; "\x1b[33m模型路由已禁用\x1b[0m".to_string() }
            "status" => {
                if self.app.routing_enabled { "\x1b[1;36m路由: 启用\x1b[0m".to_string() }
                else { "\x1b[33m路由: 禁用\x1b[0m".to_string() }
            }
            _ => "\x1b[33m用法: /route auto|off|status\x1b[0m".to_string(),
        }
    }

    fn cmd_model(&mut self, s: &str) -> String {
        let args = s.strip_prefix("/model").unwrap_or("").trim();
        if args == "auto" {
            self.app.routing_enabled = true;
            "\x1b[1;36m/model auto — 已启用自动路由\x1b[0m".to_string()
        } else if args.is_empty() {
            let current = self.agent.model_override().unwrap_or("(default)");
            format!("当前模型: \x1b[36m{current}\x1b[0m")
        } else {
            "\x1b[33m模型切换请在 config.toml [providers] 段配置后使用 /model auto\x1b[0m"
                .to_string()
        }
    }

    fn cmd_usage(&mut self) -> String {
        let entries = self.quota_log.read_all().unwrap_or_default();
        if entries.is_empty() {
            "暂无 token 使用记录。".to_string()
        } else {
            let mut by_model: std::collections::HashMap<String, (u64, u64)> =
                std::collections::HashMap::new();
            for e in &entries {
                let key = e.model_alias.clone().unwrap_or_else(|| e.model.clone());
                let (p, c) = by_model.entry(key).or_insert((0, 0));
                *p += e.prompt as u64;
                *c += e.completion as u64;
            }
            let mut msg = String::from("\x1b[1mToken 使用统计:\x1b[0m");
            for (model, (prompt, completion)) in &by_model {
                let total = prompt + completion;
                msg.push_str(&format!(
                    "\n  \x1b[36m{model}\x1b[0m  prompt: {prompt}  completion: {completion}  总计: {total}"
                ));
            }
            msg
        }
    }

    async fn cmd_resume(&mut self, s: &str) -> String {
        let id = s.strip_prefix("/resume").unwrap_or("").trim();
        if id.is_empty() {
            "用法: /resume <session-id>  (用 /sessions 列出)".to_string()
        } else {
            let id_owned = id.to_string();
            let msgs = tokio::task::spawn_blocking(move || {
                dtcloud_code_core::session_store::load_session(&id_owned)
            })
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
            match msgs {
                Ok(msgs) if msgs.is_empty() => {
                    format!("会话 {id} 不存在或为空。")
                }
                Ok(_msgs) => {
                    let _ = self.agent.load_session_from(id);
                    format!(
                        "\x1b[1;36m已恢复会话 {}\x1b[0m",
                        id.chars().take(16).collect::<String>()
                    )
                }
                Err(e) => {
                    format!("恢复会话失败: {e}")
                }
            }
        }
    }

    fn cmd_distill(&mut self, s: &str) -> String {
        let focus = s.strip_prefix("/distill").unwrap_or("").trim();
        let task = format!(
            "{}\n\n---\n\n{}",
            dtcloud_code_core::distill::distill_prompt(),
            dtcloud_code_core::distill::distill_task(focus),
        );
        // Round-2 review fix: share the TUI's
        // quota_log with the spawned agent so its
        // `Chunk::Usage` events append to the same
        // JSONL that `check_quota` reads.
        // C3 fix: propagate the parent's
        // `QuotaConfig` so background tasks respect
        // the user's `[quota.*]` enforcement gate.
        let provider = self.provider.clone();
        let registry = self.registry.clone();
        let qc = Arc::clone(&self.quota_config);
        let ql = Arc::clone(&self.quota_log);
        tokio::spawn(async move {
            let mut da = build_background_agent(provider, registry, qc, ql, task);
            let _ = da
                .run("Distill recent workflows and package high-confidence patterns as skills.")
                .await;
        });
        "已启动 distill (后台运行)".to_string()
    }

    fn cmd_bg(&mut self, s: &str) -> String {
        let prompt = s.strip_prefix("/bg").unwrap_or("").trim();
        if prompt.is_empty() {
            return "用法: /bg <prompt>  在后台执行任务".to_string();
        }
        // M3（§D3）：attach 时 /bg 经 /daemon/bg 在 daemon 内执行——任务跨
        // TUI 退出存活；前台 turn 仍本地（TUI turn attach 属后续切片）。
        if let Some(client) = &self.daemon_bg {
            let client = *client;
            let prompt_owned = prompt.to_string();
            return tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async move {
                    // 与 attach REPL 同款子命令面（评审：daemon 任务跨进程
                    // 存活，无 list/drop 入口会难清理）。
                    if prompt_owned.is_empty() || prompt_owned == "list" {
                        return match client.bg_list().await {
                            Ok(rows) if rows.is_empty() => {
                                "（daemon 内没有后台任务）".to_string()
                            }
                            Ok(rows) => {
                                let mut out =
                                    format!("\x1b[1mdaemon 后台任务 ({}):\x1b[0m", rows.len());
                                for (id, p, status, error) in rows {
                                    out.push_str(&format!("\n  #{id} [{status}] {p}"));
                                    if let Some(e) = error {
                                        out.push_str(&format!("\n        \x1b[90m{e}\x1b[0m"));
                                    }
                                }
                                out
                            }
                            Err(e) => format!("\x1b[31m{e}\x1b[0m"),
                        };
                    }
                    if let Some(drop_id) = prompt_owned.strip_prefix("drop ") {
                        return match drop_id.trim().parse::<usize>() {
                            Ok(id) => match client.bg_drop(id).await {
                                Ok(true) => format!("\x1b[32m✓ Dropped bg #{id}\x1b[0m"),
                                Ok(false) => format!("\x1b[33mNo bg session #{id}\x1b[0m"),
                                Err(e) => format!("\x1b[31m{e}\x1b[0m"),
                            },
                            Err(_) => "\x1b[33m用法:\x1b[0m /bg drop <N>".to_string(),
                        };
                    }
                    if let Some(cancel_id) = prompt_owned.strip_prefix("cancel ") {
                        return match cancel_id.trim().parse::<usize>() {
                            Ok(id) => match client.bg_cancel(id).await {
                                Ok(true) => format!("\x1b[32m✓ Cancelled bg #{id}\x1b[0m"),
                                Ok(false) => format!("\x1b[33mbg #{id} 不在运行中\x1b[0m"),
                                Err(e) => format!("\x1b[31m{e}\x1b[0m"),
                            },
                            Err(_) => "\x1b[33m用法:\x1b[0m /bg cancel <N>".to_string(),
                        };
                    }
                    match client.bg_spawn(&prompt_owned).await {
                        Ok(id) => format!(
                            "\x1b[1;36m[bg #{id} spawned in daemon]\x1b[0m {prompt_owned}\n\x1b[90m（daemon 内执行：TUI 退出后任务继续）\x1b[0m"
                        ),
                        Err(e) => format!("\x1b[31m{e}\x1b[0m"),
                    }
                })
            });
        }
        {
            // Round-2 review fix: share the TUI's
            // quota_log with the spawned agent so its
            // `Chunk::Usage` events append to the same
            // JSONL that `check_quota` reads.
            // C3 fix: propagate the parent's
            // `QuotaConfig` so background tasks respect
            // the user's `[quota.*]` enforcement gate.
            let provider = self.provider.clone();
            let registry = self.registry.clone();
            let qc = Arc::clone(&self.quota_config);
            let ql = Arc::clone(&self.quota_log);
            let prompt_owned = prompt.to_string();
            let prompt_display = prompt_owned.clone();
            tokio::spawn(async move {
                let mut ba = build_background_agent(provider, registry, qc, ql, String::new());
                let _ = ba.run(&prompt_owned).await;
            });
            format!("已启动后台任务: {prompt_display}")
        }
    }

    /// `/automation` — daemon automations 管理（Batch 7.2 M2，RFC §D4/§D5）。
    /// 薄客户端：全部走 daemon 的 `/daemon/automation/*` 端点（IPC 面，
    /// 无需凭据）；daemon 未运行时给出明确指引，不在 TUI 进程内自建调度。
    async fn cmd_automation(&self, s: &str) -> String {
        let args = s.strip_prefix("/automation").unwrap_or("").trim();
        let (sub, rest) = match args.split_once(' ') {
            Some((a, b)) => (a, b.trim()),
            None => (args, ""),
        };
        match sub {
            "" | "list" => match crate::commands::daemon::control_request("GET", "/daemon/automation", None).await {
                Ok((200, body)) => render_automation_list(&body),
                Ok((code, body)) => format!("\x1b[31mdaemon automation 列表失败 ({code}): {body}\x1b[0m"),
                Err(e) => automation_daemon_hint(&e),
            },
            "add" => {
                // /automation add <cron> | <名称> | <prompt>
                let parts: Vec<&str> = rest.splitn(3, '|').map(str::trim).collect();
                if parts.len() != 3 || parts.iter().any(|p| p.is_empty()) {
                    return "用法: /automation add <cron> | <名称> | <prompt>\n  例: /automation add 0 9 * * * | 每日晨报 | 汇总昨日会话要点".to_string();
                }
                let body = serde_json::json!({
                    "cron": parts[0],
                    "name": parts[1],
                    "prompt": parts[2],
                });
                match crate::commands::daemon::control_request(
                    "POST",
                    "/daemon/automation",
                    Some(&body.to_string()),
                )
                .await
                {
                    Ok((200, body)) => {
                        let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                        let a = &v["automation"];
                        format!(
                            "\x1b[32m已创建 automation\x1b[0m\n  id: {}\n  cron: {} → 下次: {}\n  权限: mode preset {}（restricted posture，ask 即拒）",
                            a["id"].as_str().unwrap_or("?").chars().take(8).collect::<String>(),
                            a["cron"].as_str().unwrap_or("?"),
                            a["next_run_at"].as_str().unwrap_or("?"),
                            a["mode_preset"].as_str().unwrap_or("plan"),
                        )
                    }
                    Ok((code, body)) => format!("\x1b[31m创建失败 ({code}): {body}\x1b[0m"),
                    Err(e) => automation_daemon_hint(&e),
                }
            }
            "on" | "off" => {
                if rest.is_empty() {
                    return format!("用法: /automation {sub} <id>");
                }
                let enabled = sub == "on";
                let body = serde_json::json!({ "enabled": enabled });
                match crate::commands::daemon::control_request(
                    "PATCH",
                    &format!("/daemon/automation/{rest}"),
                    Some(&body.to_string()),
                )
                .await
                {
                    Ok((200, _)) => format!("已{} {}", if enabled { "启用" } else { "停用" }, rest),
                    Ok((code, body)) => format!("\x1b[31m更新失败 ({code}): {body}\x1b[0m"),
                    Err(e) => automation_daemon_hint(&e),
                }
            }
            "rm" => {
                if rest.is_empty() {
                    return "用法: /automation rm <id>".to_string();
                }
                match crate::commands::daemon::control_request(
                    "DELETE",
                    &format!("/daemon/automation/{rest}"),
                    None,
                )
                .await
                {
                    Ok((200, _)) => format!("已删除 {rest}（run 历史保留）"),
                    Ok((404, _)) => format!("未找到 automation: {rest}"),
                    Ok((code, body)) => format!("\x1b[31m删除失败 ({code}): {body}\x1b[0m"),
                    Err(e) => automation_daemon_hint(&e),
                }
            }
            "runs" => {
                if rest.is_empty() {
                    return "用法: /automation runs <id>".to_string();
                }
                match crate::commands::daemon::control_request(
                    "GET",
                    &format!("/daemon/automation/{rest}/runs?limit=20"),
                    None,
                )
                .await
                {
                    Ok((200, body)) => render_automation_runs(&body),
                    Ok((code, body)) => format!("\x1b[31mrun 历史读取失败 ({code}): {body}\x1b[0m"),
                    Err(e) => automation_daemon_hint(&e),
                }
            }
            _ => "\x1b[1m/automation — daemon 定时任务\x1b[0m\n  /automation            列表\n  /automation add <cron> | <名称> | <prompt>\n  /automation on|off <id前缀>  启停\n  /automation rm <id前缀>      删除\n  /automation runs <id前缀>    最近 20 条 run\n  （id 可用列表里的前缀，需唯一；歧义时报 409）".to_string(),
        }
    }

    async fn cmd_plugin(s: &str) -> String {
        let rest = s.strip_prefix("/plugin").unwrap_or("").trim();
        let mut parts = rest.split_whitespace();
        match parts.next().unwrap_or("") {
            "" => {
                "用法: /plugin install <git-url> | /plugin list | /plugin remove <name>".to_string()
            }
            "install" => {
                let url = parts.next().unwrap_or("").to_string();
                if url.is_empty() {
                    "用法: /plugin install <git-url>".to_string()
                } else {
                    // install 内含同步 git clone + fs 操作，放 spawn_blocking
                    // 避免 git clone 阻塞异步 executor。
                    let url_clone = url.clone();
                    match tokio::task::spawn_blocking(move || {
                        dtcloud_code_core::plugin_install::install(&url_clone)
                    })
                    .await
                    {
                        Ok(Ok(_)) => format!("插件 {url} 安装成功"),
                        Ok(Err(e)) => format!("安装失败: {e}"),
                        Err(e) => format!("安装任务异常: {e}"),
                    }
                }
            }
            "list" => match dtcloud_code_core::plugin_install::list_installed() {
                Ok(list) if list.is_empty() => "没有已安装的插件。".to_string(),
                Ok(list) => format!(
                    "已安装插件:\n{}",
                    list.iter()
                        .map(|(n, _)| n.clone())
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
                Err(e) => format!("列出插件失败: {e}"),
            },
            "remove" => {
                let name = parts.next().unwrap_or("");
                if name.is_empty() {
                    "用法: /plugin remove <名称>".to_string()
                } else {
                    match dtcloud_code_core::plugin_install::remove(name) {
                        Ok(true) => format!("已移除插件: {name}"),
                        Ok(false) => format!("插件 '{name}' 未找到"),
                        Err(e) => format!("移除失败: {e}"),
                    }
                }
            }
            _ => {
                "未知子命令。用法: /plugin install <git-url> | /plugin list | /plugin remove <name>"
                    .to_string()
            }
        }
    }

    fn cmd_image(s: &str) -> String {
        let path = s.strip_prefix("/image").unwrap_or("").trim();
        if path.is_empty() {
            "用法: /image <路径>  读取图片文件".to_string()
        } else {
            let p = std::path::Path::new(path);
            match std::fs::read(p) {
                Ok(data) => {
                    format!("Image file: {} ({} bytes)", p.display(), data.len())
                }
                Err(e) => format!("读取图片失败: {e}"),
            }
        }
    }
}

/// daemon 未运行时的统一指引（automation 由 daemon 托管，TUI 不自建调度）。
fn automation_daemon_hint(err: &anyhow::Error) -> String {
    if err.to_string().contains("daemon not running") {
        "automations 由 daemon 托管（无人值守执行）。请先运行 `dtcode daemon start`。\n  需要浏览器面板时可加 `--http 127.0.0.1:8788`。".to_string()
    } else {
        format!("\x1b[31mdaemon 请求失败: {err}\x1b[0m")
    }
}

fn render_automation_list(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let items = v["automations"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        return "（无 automation）用 /automation add <cron> | <名称> | <prompt> 创建".to_string();
    }
    let mut out = String::from("\x1b[1mdaemon automations\x1b[0m\n");
    for a in items {
        let enabled = a["enabled"].as_bool().unwrap_or(false);
        let dot = if enabled {
            "\x1b[32m●\x1b[0m"
        } else {
            "\x1b[90m○\x1b[0m"
        };
        let id = a["id"]
            .as_str()
            .unwrap_or("?")
            .chars()
            .take(8)
            .collect::<String>();
        let name = a["name"].as_str().unwrap_or("?");
        let cron = a["cron"].as_str().unwrap_or("?");
        let next = a["next_run_at"].as_str().unwrap_or("-").replace("T", " ");
        let policy = a["missed_policy"].as_str().unwrap_or("run_once");
        out.push_str(&format!(
            "  {dot} \x1b[36m{id}\x1b[0m  {name}  [{cron}]  下次: {next}  missed: {policy}\n    prompt: {}\n",
            a["prompt"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(60)
                .collect::<String>(),
        ));
    }
    out.push_str("  on|off <id> 启停 · rm <id> 删除 · runs <id> 执行历史");
    out
}

fn render_automation_runs(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let runs = v["runs"].as_array().cloned().unwrap_or_default();
    if runs.is_empty() {
        return "（尚无 run 记录）".to_string();
    }
    let mut out = String::from("\x1b[1m最近 run\x1b[0m\n");
    for r in runs {
        let status = r["status"].as_str().unwrap_or("?");
        let (icon, color) = match status {
            "done" => ("●", "\x1b[32m"),
            "failed" => ("●", "\x1b[31m"),
            "interrupted" => ("◐", "\x1b[33m"),
            "skipped" => ("○", "\x1b[90m"),
            _ => ("◐", "\x1b[36m"),
        };
        let fired = r["fired_at"].as_str().unwrap_or("?").replace("T", " ");
        let missed = r["missed_count"].as_u64().unwrap_or(0);
        let denied = r["denied_count"].as_u64().unwrap_or(0);
        let mut line =
            format!("  {color}{icon}\x1b[0m {status:12} {fired}  missed:{missed} denied:{denied}");
        if let Some(err) = r["error"].as_str() {
            let short: String = err.chars().take(70).collect();
            line.push_str(&format!("\n    \x1b[90m{short}\x1b[0m"));
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}
