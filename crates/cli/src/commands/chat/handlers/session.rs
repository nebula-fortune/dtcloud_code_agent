use super::*;

pub(super) async fn handle_context(ctx: &SlashCtx<'_>) -> SlashCommandResult {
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

pub(super) async fn handle_distill(focus: &str, ctx: &mut SlashCtx<'_>) -> SlashCommandResult {
    if ctx.bg_manager.is_full() {
        eprintln!("\x1b[31m后台会话已满（最多16个）。请先删除一个。\x1b[0m");
        return SlashCommandResult::Continue;
    }
    // 空 session 守卫：sessions.db 没有任何会话就 spawn 是浪费 LLM 调
    // 用——bg agent 跑到 prompt 阶段 0 自己也会停，但那时已烧一次
    // 模型往返 + 占一个 bg 槽。先查并直接拒绝。
    let has_sessions =
        match tokio::task::spawn_blocking(dtcloud_code_core::session_store::list_sessions).await {
            Ok(Ok(sessions)) => !sessions.is_empty(),
            Ok(Err(error)) => {
                eprintln!("\x1b[33m读取会话列表失败，继续执行 distill: {error}\x1b[0m");
                true
            }
            Err(error) => {
                eprintln!("\x1b[33m会话列表任务异常，继续执行 distill: {error}\x1b[0m");
                true
            }
        };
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

pub(super) async fn handle_compact(ctx: &SlashCtx<'_>) -> SlashCommandResult {
    eprintln!("\x1b[90m正在压缩上下文...\x1b[0m");
    let agent = match ctx.state.fg_agent().await {
        Ok(agent) => agent,
        Err(e) => {
            eprintln!("\x1b[31m压缩失败: {e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let (plan, provider, cancel) = {
        let agent = agent.lock().await;
        match agent.compact_plan().await {
            Ok(Some(plan)) => (plan, agent.provider().clone(), agent.cancel_token()),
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
    let summary =
        match dtcloud_code_core::compaction::summarize_folded(&plan, &*provider, &cancel).await {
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

pub(super) async fn handle_sessions() -> SlashCommandResult {
    let sessions =
        match tokio::task::spawn_blocking(dtcloud_code_core::session_store::list_sessions).await {
            Ok(Ok(sessions)) => sessions,
            Ok(Err(error)) => {
                eprintln!("\x1b[31m读取会话列表失败: {error}\x1b[0m");
                return SlashCommandResult::Continue;
            }
            Err(error) => {
                eprintln!("\x1b[31m会话列表任务异常: {error}\x1b[0m");
                return SlashCommandResult::Continue;
            }
        };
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
                "  \x1b[36m{}\x1b[0m  [{} turn / {} msg]  {}\n    \x1b[90m{} · {} · 恢复点: {}\x1b[0m",
                session.id.chars().take(16).collect::<String>(),
                session.turn_count,
                session.message_count,
                title.chars().take(60).collect::<String>(),
                if session.model.is_empty() { "默认模型" } else { &session.model },
                session.updated_at,
                session.recovery_point.chars().take(60).collect::<String>(),
            );
        }
        eprintln!("\x1b[90m用法: /resume <id> 恢复会话\x1b[0m");
    }
    SlashCommandResult::Continue
}

pub(super) async fn handle_resume(id: &str, ctx: &SlashCtx<'_>) -> SlashCommandResult {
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
            // ── turn 级恢复提示 ──
            // 若该会话有未完成的 turn（中断/取消留下的 pending 标记），
            // 注入一条持久化 user 消息：模型恢复后先检查现状再决定继续。
            let id_owned = id.to_string();
            let pending = tokio::task::spawn_blocking(move || {
                dtcloud_code_core::session_store::pending_turn(&id_owned)
            })
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())))
            .unwrap_or(None);
            if let Some((input, started_at)) = pending {
                match ctx.state.fg_agent().await {
                    Ok(agent) => {
                        let mut agent = agent.lock().await;
                        // 历史未载入时先拉取，保证注入消息落在真实会话末尾。
                        if agent.session().messages().len() <= 1 {
                            let _ = agent.restore_session();
                        }
                        let note = format!(
                            "[SYSTEM: 上一个 turn（开始于 {started_at}，输入：{input}）\
                             未完成（进程中断/取消），可能已执行部分工具调用。\
                             请先检查当前工作区与对话状态：改动若已部分生效，\
                             确认现状后继续；如有疑问，询问用户是否重试原任务。]"
                        );
                        agent.push_user_message(dtcloud_code_core::message::Message::user(&note));
                        eprintln!("\x1b[33m注意：该会话有未完成的 turn，已注入恢复提示。\x1b[0m");
                    }
                    Err(e) => eprintln!("\x1b[31m恢复提示注入失败: {e}\x1b[0m"),
                }
            }
        }
        Err(e) => eprintln!("\x1b[31m恢复会话失败: {e}\x1b[0m"),
    }
    SlashCommandResult::Continue
}
