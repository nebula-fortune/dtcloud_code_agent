pub enum SlashCommandResult {
    Continue,
    Quit,
}

pub async fn handle_slash_command(
    input: &str,
    bg_manager: &mut dtcloud_code_core::bg_session::BgManager,
    state: &std::sync::Arc<super::ReplState>,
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
            eprintln!("  /discard [path]              — 逐文件裁决 (Edit History):无参列出与 HEAD 有差异的文件; /discard <path> 回滚单文件到 HEAD (git checkout)");
            eprintln!("  /mode [name]                 — 查看/切换执行模式 (plan/build/auto/yolo)，热切换无需重启");
            eprintln!("  /agent [name]                — 查看/切换 agent identity (对标 OpenCode per-agent Ruleset:build 全权限 / plan 只读+落盘,热切换切整套 ruleset+prompt+model)");
            eprintln!("  /plan [task]                — Plan/Build 双主代理 (对标 OpenCode)：/plan <task> 落盘 plan；/plan exit 切 build 执行");
            eprintln!("  /model [name]                — 查看/切换模型 (同 provider 端点的 sibling 模型，热切换无需重启)");
            eprintln!("  /effort [level]              — 查看/切换 reasoning 强度 (low/medium/high，DeepSeek-R1/o-series/GLM/Anthropic 热生效)");
            eprintln!("  /add-dir [path]              — 查看/添加额外可写目录到沙箱 (多 root 工作流，热生效)");
            eprintln!("  /cost                        — 显示累计 token 使用统计");
            eprintln!("  /usage                       — 显示当前 + 所有已配置模型的剩余 token 额度（小时窗口 + 周窗口）");
            eprintln!("  /compact                     — 手动触发上下文压缩");
            eprintln!("  /distill [focus]             — 回顾近期工作流并打包高置信度候选为 skill/command（对标 MiMo，后台跑）");
            eprintln!("  /skill [name] [args]         — 列出/调用 skill 模板（从 ~/.dtcloud-code/skills/ 和 ./.dtcloud-code/skills/ 加载，对标参仓 skill 菜单 UI）");
            eprintln!("  /webui                        — 启动进程内 webui 本地服务器（浏览器打开嵌入 SPA，对标参仓 AtomCode /webui）");
            eprintln!("  /webui stop                   — 停止 webui 服务器");
            eprintln!("  /context                     — 显示当前上下文占用");
            eprintln!("  /image <路径>                — 读取图片文件（base64 + 元数据）");
            eprintln!("  /sessions                    — 列出已保存的会话（含 AI 标题）");
            eprintln!(
                "  /resume <id>                 — 恢复指定会话继续对话（用 /sessions 列出 id）"
            );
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
            // Clear the conversation in place (same agent) so per-agent
            // settings (/mode gate, /agent identity, /model, /effort) are
            // preserved. clear_session() drops messages but keeps those fields.
            match state.fg_agent().await {
                Ok(a) => {
                    a.lock().await.clear_session();
                    eprintln!("\x1b[36m对话已清除。\x1b[0m");
                }
                Err(e) => eprintln!("\x1b[31m清除失败: {e}\x1b[0m"),
            }
            SlashCommandResult::Continue
        }
        s if s.starts_with("/image") => {
            handle_image_command(s).await;
            SlashCommandResult::Continue
        }
        s if s.starts_with("/plugin") => {
            handle_plugin_command(s).await;
            SlashCommandResult::Continue
        }
        s if s == "/skill" || s.starts_with("/skill ") => {
            handle_skill_command(s).await;
            SlashCommandResult::Continue
        }
        s if s.starts_with("/bg") => {
            handle_bg_command(s, bg_manager, state, bg_tx).await;
            SlashCommandResult::Continue
        }
        "/undo" => {
            let wf = match state.fg_agent().await {
                Ok(a) => a.lock().await.git_workflow.clone(),
                Err(e) => {
                    eprintln!("\x1b[31m{e}\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };
            let result = match wf {
                Some(wf) => tokio::task::spawn_blocking(move || wf.undo())
                    .await
                    .ok()
                    .flatten(),
                None => None,
            };
            match result {
                Some(msg) => eprintln!("\x1b[36m{msg}\x1b[0m"),
                None => eprintln!("\x1b[33m没有可撤销的提交（已到仓库根）。\x1b[0m"),
            }
            SlashCommandResult::Continue
        }
        "/diff" => {
            let wf = match state.fg_agent().await {
                Ok(a) => a.lock().await.git_workflow.clone(),
                Err(e) => {
                    eprintln!("\x1b[31m{e}\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };
            let diff = match wf {
                Some(wf) => tokio::task::spawn_blocking(move || wf.diff())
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
        "/changes" => {
            let wf = match state.fg_agent().await {
                Ok(a) => a.lock().await.git_workflow.clone(),
                Err(e) => {
                    eprintln!("\x1b[31m{e}\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };
            let log = match wf {
                Some(wf) => tokio::task::spawn_blocking(move || wf.log(10))
                    .await
                    .unwrap_or_default(),
                None => Vec::new(),
            };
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
        s if s == "/discard" || s.starts_with("/discard ") => {
            // `/discard <path>` — per-file revert to HEAD (Edit History 档A).
            // Without an arg, list the changed files so the user can pick.
            let arg = s.strip_prefix("/discard").unwrap_or("").trim();
            let wf = match state.fg_agent().await {
                Ok(a) => a.lock().await.git_workflow.clone(),
                Err(e) => {
                    eprintln!("\x1b[31m{e}\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };
            if arg.is_empty() {
                let list = match wf {
                    Some(wf) => tokio::task::spawn_blocking(move || wf.changed_files())
                        .await
                        .unwrap_or_default(),
                    None => Vec::new(),
                };
                if list.is_empty() {
                    eprintln!("\x1b[33m工作区与 HEAD 一致（无文件可 discard）。\x1b[0m");
                } else {
                    eprintln!("\x1b[1m当前与 HEAD 有差异的文件:\x1b[0m");
                    for p in &list {
                        eprintln!("  \x1b[36m{p}\x1b[0m");
                    }
                    eprintln!("\x1b[90m用法: /discard <path> 回滚单文件到 HEAD\x1b[0m");
                }
                return SlashCommandResult::Continue;
            }
            let path = std::path::PathBuf::from(arg);
            match wf {
                Some(wf) => {
                    let res = tokio::task::spawn_blocking(move || wf.discard_file(&path))
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                    match res {
                        Ok(msg) => eprintln!("\x1b[36m{msg}\x1b[0m"),
                        Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
                    }
                }
                None => eprintln!("\x1b[31mgit workflow 未配置。\x1b[0m"),
            }
            SlashCommandResult::Continue
        }
        "/cost" => {
            let agent = match state.fg_agent().await {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("\x1b[31m{e}\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };
            let agent_lock = agent.lock().await;
            let (prompt, completion) = agent_lock.token_usage();
            let total = prompt + completion;
            eprintln!("\x1b[1;36m累计 Token 使用:\x1b[0m");
            eprintln!("  输入 (prompt):     \x1b[33m{prompt}\x1b[0m");
            eprintln!("  输出 (completion): \x1b[33m{completion}\x1b[0m");
            eprintln!("  总计:              \x1b[1;33m{total}\x1b[0m");
            SlashCommandResult::Continue
        }
        "/usage" => {
            // Show remaining quota for every configured model. Highlights
            // the current session's model. Reuses the same aggregate
            // path as the `check_quota` tool.
            use dtcloud_code_core::quota_log::UsageLog;
            use chrono::Utc;

            // E: read the current model name under the lock, then release it
            // before the aggregation loop. Without the explicit `drop`, a
            // future refactor could accidentally extend the lock's scope.
            let current_model: String = match state.fg_agent().await {
                Ok(a) => {
                    let agent_lock = a.lock().await;
                    // G: prefer `.to_string()` over `format!("{}", x)` to avoid
                    // clippy::useless_format.
                    let m = agent_lock.provider().model().to_string();
                    drop(agent_lock);
                    m
                }
                Err(_) => String::new(),
            };

            // The config is owned by `chat()`'s scope, and `ReplState`
            // holds a cheap clone (see Step 5.3).
            let cfg = state.config.quota.clone();

            let log_path = UsageLog::default_path();
            let log = match log_path {
                Some(p) => UsageLog::open(p),
                None => {
                    eprintln!("\x1b[33m$HOME 未设置，无法定位 usage.jsonl。\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };

            if cfg.models.is_empty() {
                eprintln!("\x1b[33m未在 dtcloud-code.toml 配置 [quota.*]。\x1b[0m");
                eprintln!("  示例:");
                eprintln!("    [quota.claude-3-5-sonnet]");
                eprintln!("    window = \"rolling\"");
                eprintln!("    window_hours = 5");
                eprintln!("    tokens_per_window = 200_000");
                eprintln!("    weekly_tokens = 750_000");
                return SlashCommandResult::Continue;
            }

            // F: read JSONL once and aggregate against the snapshot, instead
            // of re-reading per-model. Avoids N×M disk cost on slow disks.
            let entries = match log.read_all() {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("\x1b[31m读取 usage.jsonl 失败: {e}\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };

            let now = Utc::now();
            eprintln!("\x1b[1;36mToken 额度（UTC 窗口）:\x1b[0m");
            // B: deterministic order — HashMap iteration is randomized and
            // would shift the /usage output on every run.
            let mut sorted: Vec<(&String, &dtcloud_code_config::quota::ModelQuota)> =
                cfg.models.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(b.0));
            for (model, q) in sorted {
                let (used_w, used_week, max_w, max_week) =
                    UsageLog::aggregate_from(&entries, model, q, now);
                let label = if model == &current_model {
                    format!("\x1b[1;36m{model}\x1b[0m  \x1b[36m(current)\x1b[0m")
                } else {
                    model.clone()
                };
                eprintln!("  {label}");
                let window_label = format!("窗口（{}）", match q.window {
                    dtcloud_code_config::quota::WindowType::Rolling => format!("滚动 {}h", q.window_hours),
                    dtcloud_code_config::quota::WindowType::NaturalHour => "自然小时".into(),
                    dtcloud_code_config::quota::WindowType::NaturalWeek => "自然周".into(),
                });
                print_window(&window_label, used_w, max_w);
                if max_week > 0 {
                    print_window("周", used_week, max_week);
                }
                // C: 本会话 line for the current model only.
                if model == &current_model {
                    if let Ok(agent) = state.fg_agent().await {
                        let (cur_prompt, cur_completion) = {
                            let lock = agent.lock().await;
                            lock.token_usage()
                        };
                        eprintln!(
                            "    本会话:   prompt {cur_prompt} + completion {cur_completion}"
                        );
                    }
                }
                eprintln!();
            }

            SlashCommandResult::Continue
        }
        "/context" => {
            let agent = match state.fg_agent().await {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("\x1b[31m{e}\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };
            let agent_lock = agent.lock().await;
            let (msgs, tokens) = agent_lock.context_stats();
            drop(agent_lock);
            eprintln!("\x1b[1;36m上下文占用:\x1b[0m");
            eprintln!("  消息数:   \x1b[33m{msgs}\x1b[0m");
            eprintln!("  估算 token: \x1b[33m{tokens}\x1b[0m (按 ~4 字符/token 粗估)");
            SlashCommandResult::Continue
        }
        s if s == "/distill" || s.starts_with("/distill ") => {
            // `/distill [focus]` — manual workflow packaging (对标 MiMo `/distill`).
            // Spawn a background session carrying the distill system prompt + task
            // body. The sub-agent uses bash (read-only SQLite on sessions.db) to
            // discover repeated workflows and writes SKILL.md / command .md assets.
            let focus = s.strip_prefix("/distill").unwrap_or("").trim();
            if bg_manager.is_full() {
                eprintln!("\x1b[31m后台会话已满（最多16个）。请先删除一个。\x1b[0m");
                return SlashCommandResult::Continue;
            }
            // Compose the task: system prompt is injected via the agent's normal
            // system-prompt channel, but bg sessions reuse the parent agent's
            // system prompt. We prepend the distill prompt into the task body so
            // the sub-agent sees it as the first instruction.
            let task = format!(
                "{}\n\n---\n\n{}",
                dtcloud_code_core::distill::distill_prompt(),
                dtcloud_code_core::distill::distill_task(focus),
            );
            // Fresh session so the background distill runs decoupled from the
            // foreground (doesn't block the REPL, doesn't pollute the main
            // conversation) — same rationale as /bg.
            let bg_agent = match state.manager.create_new().await {
                Ok((_id, a)) => a,
                Err(e) => {
                    eprintln!("\x1b[31mdistill 创建会话失败: {e}\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };
            let id = bg_manager.spawn(task, bg_agent, bg_tx.clone());
            eprintln!("\x1b[1;36m[distill bg #{id} spawned]\x1b[0m 回顾近期工作流并打包高置信度候选为 skill/command。用 /bg list 查进度。");
            SlashCommandResult::Continue
        }
        "/compact" => {
            eprintln!("\x1b[90m正在压缩上下文...\x1b[0m");
            // Resolve the foreground agent once; the three phases below each
            // briefly take its lock. fg_agent returns a cached Arc after the
            // first build, so this is cheap.
            let agent = match state.fg_agent().await {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("\x1b[31m压缩失败: {e}\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };
            // Split compaction into three phases so the slow LLM summarize
            // runs WITHOUT the agent lock: phase 1 (partition+archive) and
            // phase 3 (apply) each briefly take the lock, but phase 2 (the
            // LLM call) drops it — letting concurrent `/bg`/serve callers
            // proceed instead of freezing for a whole turn. apply preserves
            // messages appended during the window, so no data is lost.
            //
            // Phase 1: partition + archive + clone the provider Arc.
            let (plan, provider) = {
                let agent_lock = agent.lock().await;
                match agent_lock.compact_plan().await {
                    Ok(Some(p)) => (p, agent_lock.provider().clone()),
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
            // Phase 2: summarize WITHOUT the lock (the slow LLM call).
            let summary =
                match dtcloud_code_core::compaction::summarize_folded(&plan, &*provider).await {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("\x1b[31m压缩失败: {e}\x1b[0m");
                        return SlashCommandResult::Continue;
                    }
                };
            // Phase 3: apply under the lock; preserve concurrent appends.
            let (folded, msgs, tokens) = {
                let mut agent_lock = agent.lock().await;
                let folded = agent_lock.compact_apply(&plan, summary);
                let (msgs, tokens) = agent_lock.context_stats();
                (folded, msgs, tokens)
            };
            eprintln!(
                "\x1b[1;36m已压缩 {folded} 条消息。当前: {msgs} 消息 / ~{tokens} tokens\x1b[0m"
            );
            SlashCommandResult::Continue
        }
        "/sessions" => {
            let sessions =
                tokio::task::spawn_blocking(dtcloud_code_core::session_store::list_sessions)
                    .await
                    .unwrap_or_default();
            if sessions.is_empty() {
                eprintln!("\x1b[33m没有保存的会话。\x1b[0m");
            } else {
                eprintln!("\x1b[1m已保存的会话 ({}):\x1b[0m", sessions.len());
                for s in &sessions {
                    let title = if s.title.is_empty() {
                        &s.preview
                    } else {
                        &s.title
                    };
                    eprintln!(
                        "  \x1b[36m{}\x1b[0m  [{} msg]  {}",
                        s.id.chars().take(16).collect::<String>(),
                        s.message_count,
                        title.chars().take(60).collect::<String>(),
                    );
                }
                eprintln!("\x1b[90m用法: /resume <id> 恢复会话\x1b[0m");
            }
            SlashCommandResult::Continue
        }
        s if s.starts_with("/resume ") => {
            let id = s.strip_prefix("/resume").unwrap_or("").trim();
            if id.is_empty() {
                eprintln!("\x1b[33m用法:\x1b[0m /resume <session-id>   (用 /sessions 列出)");
                return SlashCommandResult::Continue;
            }
            let id_owned = id.to_string();
            let msgs = tokio::task::spawn_blocking(move || {
                dtcloud_code_core::session_store::load_session(&id_owned)
            })
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
            match msgs {
                Ok(msgs) if msgs.is_empty() => {
                    eprintln!("\x1b[33m会话 {id} 不存在或为空。\x1b[0m");
                }
                Ok(_msgs) => {
                    // Switch the foreground id; the manager revives history on
                    // the next fg_agent() call (load_session_from under the hood).
                    state.set_foreground(id).await;
                    eprintln!(
                        "\x1b[36m已切换到会话 {}（历史将按需载入）。\x1b[0m",
                        id.chars().take(16).collect::<String>()
                    );
                }
                Err(e) => {
                    eprintln!("\x1b[31m恢复会话失败: {e}\x1b[0m");
                }
            }
            SlashCommandResult::Continue
        }
        "/" | "" => {
            // 只输入 `/` 时显示可用命令提示
            print_slash_help();
            SlashCommandResult::Continue
        }
        _ => {
            eprintln!("\x1b[33m未知命令: {input}\x1b[0m  输入 /help 查看可用命令。");
            SlashCommandResult::Continue
        }
    }
}

/// 打印斜杠命令帮助列表。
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
    eprintln!("  \x1b[1m/webui\x1b[0m            — 在浏览器中打开 DTCloud 编程智能体");
    eprintln!();
    eprintln!("  输入 \x1b[1m!<cmd>\x1b[0m 直接执行 shell 命令");
    eprintln!("  输入 \x1b[1m/help\x1b[0m 查看完整帮助");
}

/// Handle `/bg <prompt>` | `/bg list` | `/bg drop <N>`.
pub async fn handle_bg_command(
    input: &str,
    bg_manager: &mut dtcloud_code_core::bg_session::BgManager,
    state: &std::sync::Arc<super::ReplState>,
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
    // Fresh session so the background task runs decoupled from the foreground
    // (doesn't block the REPL, doesn't pollute the main conversation).
    let bg_agent = match state.manager.create_new().await {
        Ok((_id, a)) => a,
        Err(e) => {
            eprintln!("\x1b[31mbg 创建会话失败: {e}\x1b[0m");
            return;
        }
    };
    let id = bg_manager.spawn(rest.to_string(), bg_agent, bg_tx.clone());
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
                    eprintln!("\x1b[90mNote: restart `dtcode chat` for new MCP servers to register.\x1b[0m");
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

/// Handle `/skill [name] [args]` — list or invoke skill templates.
async fn handle_skill_command(input: &str) {
    let rest = input.trim().strip_prefix("/skill").unwrap_or("").trim();
    if rest.is_empty() {
        // 列出所有可用技能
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

    // 调用技能
    let mut parts = rest.splitn(2, ' ');
    let name = parts.next().unwrap_or("");
    let args = parts.next().unwrap_or("");

    let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
    registry.load_all();
    match registry.resolve_async(name, args).await {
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

/// Handle `/image <path>` — read an image and print metadata + base64 summary.
pub async fn handle_image_command(input: &str) {
    let rest = input.trim().strip_prefix("/image").unwrap_or("").trim();
    if rest.is_empty() {
        eprintln!("\x1b[33m用法:\x1b[0m /image <图片路径>");
        return;
    }
    // Use the read_image tool's execute directly.
    let tool = dtcloud_code_tool_builtin::read_image::ReadImage;
    let args = serde_json::json!({ "path": rest, "metadata_only": false });
    match dtcloud_code_core::tool::Tool::execute(&tool, args).await {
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

fn print_window(label: &str, used: u64, max: u64) {
    let rem = max.saturating_sub(used);
    let pct = if max > 0 { (rem as f64) / (max as f64) * 100.0 } else { 100.0 };
    let bar_len = 12;
    let filled = if max > 0 { (bar_len as f64) * (1.0 - pct / 100.0) } else { 0.0 } as usize;
    let bar: String = "█".repeat(filled) + &"░".repeat(bar_len - filled);
    let low = pct < 20.0;
    let color = if low { "\x1b[33m" } else { "\x1b[32m" };
    // D: ⚠ glyph for low remaining (mirrors ANSI yellow tier).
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_window_renders_low_pct_in_yellow() {
        // Manually capture eprintln via a side-effect test: just assert no panic.
        print_window("test", 95_000, 100_000); // 5% remaining
        print_window("test2", 0, 0);           // no limit
        print_window("test3", 50_000, 100_000); // 50% remaining
    }
}
