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
        let folded = agent.compact_apply(&plan, summary).await;
        let (messages, tokens) = agent.context_stats();
        (folded, messages, tokens)
    };
    eprintln!("\x1b[1;36m已压缩 {folded} 条消息。当前: {messages} 消息 / ~{tokens} tokens\x1b[0m");
    SlashCommandResult::Continue
}

/// `/recall [检索词]`：把 `/compact` 折叠进归档的原始消息按需取回上下文。
///
/// 压缩是有损的（摘要），召回是无损的（归档原文）。用户问「我们刚才不是
/// 讨论过 X 吗」时，这是唯一能把那段上下文找回来的路径。
///
/// - 无参数：报告本会话归档条数 + 用法（不猜检索词，也不悄悄回注全量）
/// - 有参数：子串检索（大小写不敏感）最近 N 条命中，作为一条 `[SYSTEM: …]`
///   user 消息回注并**持久化**——后续轮次与 resume 后都仍可见
pub(super) async fn handle_recall(query: &str, ctx: &SlashCtx<'_>) -> SlashCommandResult {
    let session_id = ctx.state.current_sid.lock().await.clone();
    let query = query.trim().to_string();

    // 无参数：报归档规模，给出用法。
    if query.is_empty() {
        let sid = session_id.clone();
        let archived =
            tokio::task::spawn_blocking(move || dtcloud_code_core::recall::count_archived(&sid))
                .await;
        match archived {
            Ok(Ok(0)) => {
                eprintln!("\x1b[33m本会话没有归档消息（还没压缩过，或压缩未折叠任何内容）。\x1b[0m")
            }
            Ok(Ok(count)) => eprintln!(
                "\x1b[1;36m本会话已归档 {count} 条消息。\x1b[0m\n\
                 用法: \x1b[1m/recall <检索词>\x1b[0m — 从归档中取回匹配的原始消息\
                 （子串匹配、大小写不敏感，最多 {} 条）。",
                dtcloud_code_core::recall::DEFAULT_RECALL_LIMIT
            ),
            Ok(Err(error)) => eprintln!("\x1b[31m读取归档失败: {error}\x1b[0m"),
            Err(error) => eprintln!("\x1b[31m归档查询任务异常: {error}\x1b[0m"),
        }
        return SlashCommandResult::Continue;
    }

    let sid = session_id.clone();
    let needle = query.clone();
    let found = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::recall::search(
            &sid,
            &needle,
            dtcloud_code_core::recall::DEFAULT_RECALL_LIMIT,
        )
    })
    .await;
    let matches = match found {
        Ok(Ok(matches)) => matches,
        Ok(Err(error)) => {
            eprintln!("\x1b[31m检索归档失败: {error}\x1b[0m");
            return SlashCommandResult::Continue;
        }
        Err(error) => {
            eprintln!("\x1b[31m归档检索任务异常: {error}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };

    if matches.is_empty() {
        eprintln!(
            "\x1b[33m归档中没有匹配「{query}」的消息。\x1b[0m\n\
             试试更短的检索词，或 /recall 看归档规模。"
        );
        return SlashCommandResult::Continue;
    }

    let count = matches.len();
    let block = dtcloud_code_core::recall::format_block(&query, &matches);
    let agent = match ctx.state.fg_agent().await {
        Ok(agent) => agent,
        Err(e) => {
            eprintln!("\x1b[31m召回失败: {e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    {
        // push_user_message 同时落库与进内存：后续轮次、以及 resume 之后
        // 都能看到这段召回内容（否则重启即丢，等于没召回）。
        let mut agent = agent.lock().await;
        agent.push_user_message(dtcloud_code_core::message::Message::user(block));
    }
    eprintln!("\x1b[1;36m已从归档召回 {count} 条匹配「{query}」的消息并注入当前上下文。\x1b[0m");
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
                        let note =
                            dtcloud_code_core::session_store::resume_note(&input, &started_at);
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
