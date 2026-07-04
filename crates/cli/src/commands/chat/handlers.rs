pub enum SlashCommandResult {
    Continue,
    Quit,
}

pub async fn handle_slash_command(
    input: &str,
    bg_manager: &mut dtcloud_code_core::bg_session::BgManager,
    agent: &std::sync::Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>,
    bg_tx: &tokio::sync::mpsc::UnboundedSender<(usize, dtcloud_code_core::bg_session::BgStatus)>,
) -> SlashCommandResult {
    match input {
        "/quit" | "/exit" | "/q" => {
            eprintln!("再见！");
            SlashCommandResult::Quit
        }
        "/help" | "/h" => {
            eprintln!("\x1b[1m斜杠命令:\x1b[0m");
            eprintln!("  /help, /h                    — 显示帮助");
            eprintln!("  /quit, /q                    — 退出");
            eprintln!("  /clear                       — 清空对话历史");
            eprintln!("  /undo                        — 撤销上一次自动提交 (git reset)");
            eprintln!("  /diff                        — 查看当前工作区与 HEAD 的差异 (git diff)");
            eprintln!("  /changes                     — 查看最近的自动提交历史 (git log)");
            eprintln!("  /sessions                    — 列出所有保存的会话 (按 id 倒序)");
            eprintln!("  /resume <id>                 — 恢复指定会话的历史消息到当前会话");
            eprintln!("  /drop <id>                   — 删除指定会话的持久化记录");
            eprintln!("  /mode [name]                 — 查看/切换执行模式 (plan/build/auto/yolo)，热切换无需重启");
            eprintln!("  /model [name]                — 查看/切换模型 (同 provider 端点的 sibling 模型，热切换无需重启)");
            eprintln!("  /add-dir [path]              — 查看/添加额外可写目录到沙箱 (多 root 工作流，热生效)");
            eprintln!("  /cost                        — 显示累计 token 使用统计");
            eprintln!("  /compact                     — 手动触发上下文压缩");
            eprintln!("  /context                     — 显示当前上下文占用");
            eprintln!("  /image <路径>                — 读取图片文件（base64 + 元数据）");
            eprintln!("  /bg <prompt>                 — 后台执行一个任务");
            eprintln!("  /bg list                     — 列出后台会话");
            eprintln!("  /bg drop <N>                 — 删除后台会话 N");
            eprintln!("  /plugin install <git-url>    — 安装插件");
            eprintln!("  /plugin list                 — 列出已安装插件");
            eprintln!("  /plugin remove <名称>        — 移除插件");
            eprintln!();
            SlashCommandResult::Continue
        }
        "/clear" => {
            let mut agent_lock = agent.lock().await;
            agent_lock.clear_session();
            drop(agent_lock);
            eprintln!("\x1b[36m对话已清除。\x1b[0m");
            SlashCommandResult::Continue
        }
        s if s.starts_with("/image") => {
            handle_image_command(s);
            SlashCommandResult::Continue
        }
        s if s.starts_with("/plugin") => {
            handle_plugin_command(s).await;
            SlashCommandResult::Continue
        }
        s if s.starts_with("/bg") => {
            handle_bg_command(s, bg_manager, agent, bg_tx).await;
            SlashCommandResult::Continue
        }
        "/undo" => {
            let agent_lock = agent.lock().await;
            let result = agent_lock
                .git_workflow
                .as_ref()
                .and_then(|wf| wf.undo());
            match result {
                Some(msg) => eprintln!("\x1b[36m{msg}\x1b[0m"),
                None => eprintln!("\x1b[33m没有可撤销的提交（已到仓库根）。\x1b[0m"),
            }
            SlashCommandResult::Continue
        }
        "/diff" => {
            let agent_lock = agent.lock().await;
            let diff = agent_lock
                .git_workflow
                .as_ref()
                .map(|wf| wf.diff())
                .unwrap_or_default();
            if diff.trim().is_empty() {
                eprintln!("\x1b[33m工作区与 HEAD 一致（无未提交差异）。\x1b[0m");
            } else {
                eprintln!("{diff}");
            }
            SlashCommandResult::Continue
        }
        "/changes" => {
            let agent_lock = agent.lock().await;
            let log = agent_lock
                .git_workflow
                .as_ref()
                .map(|wf| wf.log(10))
                .unwrap_or_default();
            if log.is_empty() {
                eprintln!("\x1b[33m暂无自动提交历史。\x1b[0m");
            } else {
                eprintln!("\x1b[1m最近自动提交:\x1b[0m");
                for e in &log {
                    eprintln!("  \x1b[33m{}\x1b[0m {}", e.sha, e.subject);
                }
            }
            SlashCommandResult::Continue
        }
        "/sessions" => {
            let sessions = dtcloud_code_core::session_store::list_sessions();
            if sessions.is_empty() {
                eprintln!("\x1b[33m暂无保存的会话。\x1b[0m");
            } else {
                eprintln!("\x1b[1m保存的会话 ({} 个，最新在前):\x1b[0m", sessions.len());
                for s in &sessions {
                    eprintln!(
                        "  \x1b[36m{}\x1b[0m  [{:>3} 条]  {}",
                        s.id,
                        s.message_count,
                        if s.preview.is_empty() { "(无预览)" } else { &s.preview }
                    );
                }
                eprintln!("\n用 \x1b[36m/resume <id>\x1b[0m 恢复某会话到当前对话。");
            }
            SlashCommandResult::Continue
        }
        s if s.starts_with("/resume") => {
            let id = s.trim().strip_prefix("/resume").unwrap_or("").trim();
            if id.is_empty() {
                eprintln!("\x1b[33m用法:\x1b[0m /resume <session-id>  (用 /sessions 查看 id)");
                return SlashCommandResult::Continue;
            }
            let mut agent_lock = agent.lock().await;
            match agent_lock.resume_from(id) {
                Ok(0) => {
                    eprintln!("\x1b[33msession {id} 无历史消息（可能是新 id 或已删除）。\x1b[0m");
                }
                Ok(n) => {
                    eprintln!("\x1b[36m已恢复 session {id}（{n} 条历史消息），后续对话追加到该 session。\x1b[0m");
                }
                Err(e) => {
                    eprintln!("\x1b[31m加载 session {id} 失败:\x1b[0m {e}");
                }
            }
            SlashCommandResult::Continue
        }
        s if s.starts_with("/drop") => {
            let id = s.trim().strip_prefix("/drop").unwrap_or("").trim();
            if id.is_empty() {
                eprintln!("\x1b[33m用法:\x1b[0m /drop <session-id>");
                return SlashCommandResult::Continue;
            }
            match dtcloud_code_core::session_store::delete_session(id) {
                Ok(()) => {
                    eprintln!("\x1b[36m已删除 session {id}。\x1b[0m");
                }
                Err(e) => {
                    eprintln!("\x1b[31m删除 session {id} 失败:\x1b[0m {e}");
                }
            }
            SlashCommandResult::Continue
        }
        "/cost" => {
            let agent_lock = agent.lock().await;
            let (prompt, completion) = agent_lock.token_usage();
            let total = prompt + completion;
            eprintln!("\x1b[1;36m累计 Token 使用:\x1b[0m");
            eprintln!("  输入 (prompt):     \x1b[33m{prompt}\x1b[0m");
            eprintln!("  输出 (completion): \x1b[33m{completion}\x1b[0m");
            eprintln!("  总计:              \x1b[1;33m{total}\x1b[0m");
            SlashCommandResult::Continue
        }
        "/context" => {
            let agent_lock = agent.lock().await;
            let (msgs, tokens) = agent_lock.context_stats();
            drop(agent_lock);
            eprintln!("\x1b[1;36m上下文占用:\x1b[0m");
            eprintln!("  消息数:   \x1b[33m{msgs}\x1b[0m");
            eprintln!("  估算 token: \x1b[33m{tokens}\x1b[0m (按 ~4 字符/token 粗估)");
            SlashCommandResult::Continue
        }
        "/compact" => {
            let mut agent_lock = agent.lock().await;
            eprintln!("\x1b[90m正在压缩上下文...\x1b[0m");
            match agent_lock.compact_session().await {
                Ok(folded) => {
                    if folded == 0 {
                        eprintln!("\x1b[33m没有可压缩的消息（消息太少或已是摘要）。\x1b[0m");
                    } else {
                        let (msgs, tokens) = agent_lock.context_stats();
                        eprintln!(
                            "\x1b[1;36m已压缩 {folded} 条消息。当前: {msgs} 消息 / ~{tokens} tokens\x1b[0m"
                        );
                    }
                }
                Err(e) => {
                    eprintln!("\x1b[31m压缩失败: {e}\x1b[0m");
                }
            }
            SlashCommandResult::Continue
        }
        _ => {
            eprintln!(
                "\x1b[33mUnknown command: {input}\x1b[0m  Type /help for available commands."
            );
            SlashCommandResult::Continue
        }
    }
}

/// Handle `/bg <prompt>` | `/bg list` | `/bg drop <N>`.
pub async fn handle_bg_command(
    input: &str,
    bg_manager: &mut dtcloud_code_core::bg_session::BgManager,
    agent: &std::sync::Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>,
    bg_tx: &tokio::sync::mpsc::UnboundedSender<(usize, dtcloud_code_core::bg_session::BgStatus)>,
) {
    let rest = input.trim().strip_prefix("/bg").unwrap_or("").trim();
    if rest.is_empty() {
        eprintln!("\x1b[33m用法:\x1b[0m /bg <prompt> | /bg list | /bg drop <N>");
        return;
    }
    if rest == "list" {
        let sessions = bg_manager.list();
        if sessions.is_empty() {
            eprintln!("没有后台会话。");
        } else {
            eprintln!("\n\x1b[1m后台会话 ({}):\x1b[0m", sessions.len());
            for s in sessions {
                let status = match &s.status {
                    dtcloud_code_core::bg_session::BgStatus::Running => "\x1b[33m运行中\x1b[0m",
                    dtcloud_code_core::bg_session::BgStatus::Done => "\x1b[32m已完成\x1b[0m",
                    dtcloud_code_core::bg_session::BgStatus::Error(_) => "\x1b[31m错误\x1b[0m",
                };
                eprintln!("  #{} [{}] {}", s.id, status, s.prompt);
            }
            eprintln!();
        }
        return;
    }
    if let Some(drop_arg) = rest.strip_prefix("drop ") {
        match drop_arg.trim().parse::<usize>() {
            Ok(id) => {
                if bg_manager.drop(id) {
                    eprintln!("\x1b[32m✓ Dropped bg #{id}\x1b[0m");
                } else {
                    eprintln!("\x1b[33mNo bg session #{id}\x1b[0m");
                }
            }
            Err(_) => eprintln!("\x1b[33m用法:\x1b[0m /bg drop <N>"),
        }
        return;
    }
    // Otherwise: spawn a background session with the rest as the prompt.
    if bg_manager.is_full() {
        eprintln!("\x1b[31m后台会话已满（最多16个）。请先删除一个。\x1b[0m");
        return;
    }
    let id = bg_manager.spawn(rest.to_string(), agent.clone(), bg_tx.clone());
    eprintln!("\x1b[1;36m[bg #{id} spawned]\x1b[0m {rest}");
}

/// Handle `/plugin install|list|remove <arg>`.
pub async fn handle_plugin_command(input: &str) {
    // Split off the leading "/plugin", then tokenize the rest.
    let rest = input.trim().strip_prefix("/plugin").unwrap_or("").trim();
    let mut parts = rest.split_whitespace();
    let sub = parts.next().unwrap_or("");

    match sub {
        "" => {
            eprintln!("\x1b[33m用法:\x1b[0m /plugin install <git-url> | /plugin list | /plugin remove <name>");
        }
        "install" => {
            let url = if let Some(u) = parts.next() {
                u
            } else {
                eprintln!("\x1b[33m用法:\x1b[0m /plugin install <git-url>");
                return;
            };
            match dtcloud_code_core::plugin_install::install(url) {
                Ok(_) => {
                    eprintln!("技能和命令已加载到 ~/.dtcloud-code/，下次会话生效。");
                    if tokio::fs::read_to_string(
                        std::env::var("HOME").unwrap_or_default() + "/.dtcloud-code/plugins",
                    )
                    .await
                    .is_ok()
                    {
                        // Placeholder for future MCP config merge.
                    }
                    eprintln!("\x1b[90mNote: restart `dtcloudcode chat` for new MCP servers to register.\x1b[0m");
                }
                Err(e) => {
                    eprintln!("\x1b[31mInstall failed:\x1b[0m {e}");
                }
            }
        }
        "list" => match dtcloud_code_core::plugin_install::list_installed() {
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
                        .filter(|s| !s.is_empty())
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
            Err(e) => {
                eprintln!("\x1b[31mList failed:\x1b[0m {e}");
            }
        },
        "remove" => {
            let name = if let Some(n) = parts.next() {
                n
            } else {
                eprintln!("\x1b[33m用法:\x1b[0m /plugin remove <name>");
                return;
            };
            match dtcloud_code_core::plugin_install::remove(name) {
                Ok(true) => {}
                Ok(false) => {
                    eprintln!("\x1b[33mNo plugin named '{name}' is installed.\x1b[0m");
                }
                Err(e) => {
                    eprintln!("\x1b[31mRemove failed:\x1b[0m {e}");
                }
            }
        }
        other => {
            eprintln!("\x1b[33mUnknown /plugin subcommand:\x1b[0m {other}  (install|list|remove)");
        }
    }
}

/// Handle `/image <path>` — read an image and print metadata + base64 summary.
pub fn handle_image_command(input: &str) {
    let rest = input.trim().strip_prefix("/image").unwrap_or("").trim();
    if rest.is_empty() {
        eprintln!("\x1b[33m用法:\x1b[0m /image <图片路径>");
        return;
    }
    // Use the read_image tool's execute directly.
    let tool = dtcloud_code_tool_builtin::read_image::ReadImage;
    let args = serde_json::json!({ "path": rest, "metadata_only": false });
    // We can't await here (not async), so run in a blocking context.
    let rt = tokio::runtime::Handle::current();
    match rt.block_on(dtcloud_code_core::tool::Tool::execute(&tool, args)) {
        Ok(output) => {
            // Print a truncated version — the base64 payload can be huge.
            let lines: Vec<&str> = output.lines().collect();
            let meta_lines = lines
                .iter()
                .take_while(|l| !l.starts_with("base64:"))
                .count();
            for line in &lines[..meta_lines] {
                eprintln!("  {line}");
            }
            if meta_lines < lines.len() {
                // Show base64 length only, not the full payload.
                if let Some(bl) = lines.iter().find(|l| l.starts_with("base64_length:")) {
                    eprintln!("  {bl}");
                }
                eprintln!(
                    "  \x1b[90m(base64 payload omitted for display — tool has full data)\x1b[0m"
                );
            }
        }
        Err(e) => {
            eprintln!("\x1b[31mError:\x1b[0m {e}");
        }
    }
}
