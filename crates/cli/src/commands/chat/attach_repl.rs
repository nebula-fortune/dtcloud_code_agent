//! attach 模式的行式 REPL（Batch 7.2 M3，RFC §D3）：`dtcode chat --daemon`。
//!
//! 本地不建 Agent：turn 经 [`AttachClient::stream_turn`] 走 daemon 的
//! `/api/chat/stream`（SSE over IPC），事件渲染与本地 agent 的 stderr 输出
//! 逐格式对齐（见 attach::render_attach_event）；`/bg` 走 `/daemon/bg`
//! （M3 核心交付：bg 任务跨 REPL 存活、跨端可见）；`/clear`/取消走 API。
//!
//! 边界（M3 切片范围，遗留清单见 _handoff）：TUI turn attach、/resume、
//! /distill、/plan 等 agent 本地命令不在此路径——遇到时给出明确指引，
//! 不静默降级。

use super::super::attach::{render_attach_event, AttachClient, AttachEvent};
use std::io::{self, BufRead, Write};

/// attach REPL 主循环。
pub(crate) async fn run_repl_attached(client: AttachClient) -> anyhow::Result<()> {
    let mut session_id = client.new_session().await?;

    eprintln!("\x1b[1m你好！👋\x1b[0m");
    eprintln!(
        "\x1b[1mattach 模式\x1b[0m —— 已连接 daemon（会话 \x1b[36m{}\x1b[0m）。turn/bg 都在 daemon 内执行：\x1b[2m退出本进程不影响进行中的 bg 任务。\x1b[0m",
        session_id.chars().take(16).collect::<String>()
    );
    eprintln!("\x1b[90m支持：/bg、/clear、/mode、/help、/quit；其余本地命令（/resume、/distill 等）不在此路径。\x1b[0m");
    eprintln!();

    loop {
        eprint!("\x1b[1;32m❯\x1b[0m ");
        io::stderr().flush()?;

        // 读入与 Ctrl-C 竞争：提示符处按 Ctrl-C 直接退出（评审 M5①：
        // ctrlc handler 异步置 flag 打不断阻塞 read——这里用 select）。
        // 注意：tokio 的 signal 监听安装后进程不再因 SIGINT 默认终止，
        // 退出语义全部由本循环的两个 select 分支承接。
        let read_task = tokio::task::spawn_blocking(move || {
            let mut line = String::new();
            let n = io::stdin().lock().read_line(&mut line).unwrap_or(0);
            (n, line)
        });
        tokio::pin!(read_task);
        let (n, input) = tokio::select! {
            r = &mut read_task => {
                let (n, line) = r?;
                (n, line)
            }
            _ = tokio::signal::ctrl_c() => {
                eprintln!("\n再见！（进行中的 bg 任务会继续在 daemon 内执行）");
                return Ok(());
            }
        };
        if n == 0 {
            eprintln!();
            break; // EOF（Ctrl-D）
        }
        let input = input.trim();
        if input.is_empty() {
            continue;
        }

        // 斜杠命令（attach 面子集；其余给出指引）。
        if let Some(rest) = input.strip_prefix('/') {
            match rest {
                "quit" | "exit" | "q" => {
                    eprintln!("再见！（进行中的 bg 任务会继续在 daemon 内执行）");
                    break;
                }
                "help" => {
                    eprintln!(
                        "\x1b[1mattach 命令\x1b[0m\n  /bg [list]        后台任务列表\n  /bg <prompt>      在 daemon 内后台执行\n  /bg drop <N>      丢弃后台任务\n  /clear            清空当前会话历史\n  /mode <名称>      切换 daemon 侧权限模式（plan/build/auto/yolo）\n  /new              换一个新会话\n  /quit             退出（bg 任务继续）"
                    );
                    continue;
                }
                "clear" => {
                    match client.clear_session(&session_id).await {
                        Ok(()) => eprintln!("\x1b[32m✓ 会话历史已清空\x1b[0m"),
                        Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
                    }
                    continue;
                }
                "new" => {
                    match client.new_session().await {
                        Ok(new_sid) => {
                            eprintln!(
                                "\x1b[36m已切换到新会话 {}\x1b[0m",
                                new_sid.chars().take(16).collect::<String>()
                            );
                            session_id = new_sid;
                        }
                        Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
                    }
                    continue;
                }
                "bg" | "bg list" => {
                    match client.bg_list().await {
                        Ok(rows) if rows.is_empty() => eprintln!("（daemon 内没有后台任务）"),
                        Ok(rows) => {
                            eprintln!("\x1b[1mdaemon 后台任务 ({}):\x1b[0m", rows.len());
                            for (id, prompt, status, error) in rows {
                                let tag = match status.as_str() {
                                    "running" => "\x1b[33m运行中\x1b[0m",
                                    "done" => "\x1b[32m已完成\x1b[0m",
                                    _ => "\x1b[31m错误\x1b[0m",
                                };
                                eprintln!("  #{id} [{tag}] {prompt}");
                                if let Some(e) = error {
                                    eprintln!("        \x1b[90m{e}\x1b[0m");
                                }
                            }
                        }
                        Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
                    }
                    continue;
                }
                _ => {
                    if let Some(prompt) = rest.strip_prefix("bg ") {
                        let prompt = prompt.trim();
                        if let Some(drop_id) = prompt.strip_prefix("drop ") {
                            match drop_id.trim().parse::<usize>() {
                                Ok(id) => match client.bg_drop(id).await {
                                    Ok(true) => {
                                        eprintln!("\x1b[32m✓ Dropped bg #{id}\x1b[0m")
                                    }
                                    Ok(false) => eprintln!("\x1b[33mNo bg session #{id}\x1b[0m"),
                                    Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
                                },
                                Err(_) => eprintln!("\x1b[33m用法:\x1b[0m /bg drop <N>"),
                            }
                        } else if let Some(cancel_id) = prompt.strip_prefix("cancel ") {
                            match cancel_id.trim().parse::<usize>() {
                                Ok(id) => match client.bg_cancel(id).await {
                                    Ok(true) => {
                                        eprintln!("\x1b[32m✓ Cancelled bg #{id}\x1b[0m")
                                    }
                                    Ok(false) => {
                                        eprintln!("\x1b[33mbg #{id} 不在运行中\x1b[0m")
                                    }
                                    Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
                                },
                                Err(_) => eprintln!("\x1b[33m用法:\x1b[0m /bg cancel <N>"),
                            }
                        } else {
                            match client.bg_spawn(prompt).await {
                                Ok(id) => {
                                    eprintln!("\x1b[1;36m[bg #{id} spawned]\x1b[0m {prompt}")
                                }
                                Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
                            }
                        }
                        continue;
                    }
                    if let Some(mode) = rest.strip_prefix("mode") {
                        let mode = mode.trim();
                        let body = serde_json::json!({ "mode": mode }).to_string();
                        match client
                            .request_json_with_headers(
                                "POST",
                                "/api/mode",
                                Some(&body),
                                &[("x-session-id", session_id.as_str())],
                            )
                            .await
                        {
                            Ok((200, _)) => eprintln!("\x1b[32m✓ daemon 侧已切换到 {mode}\x1b[0m"),
                            Ok((code, v)) => eprintln!(
                                "\x1b[31m/mode 失败 ({code}): {}\x1b[0m",
                                v.get("error").and_then(|e| e.as_str()).unwrap_or("?")
                            ),
                            Err(e) => eprintln!("\x1b[31m{e}\x1b[0m"),
                        }
                        continue;
                    }
                    eprintln!(
                        "\x1b[33mattach 模式不支持 /{rest}。\x1b[0m\x1b[90m支持 /help 列出的命令；其余请在退出 attach 后用本地模式，或直接输入任务描述。\x1b[0m"
                    );
                    continue;
                }
            }
        }

        // ── turn：SSE over IPC ──────────────────────────────────────
        let start = std::time::Instant::now();
        // 计时器：异步任务 + abort（spawn_blocking 的 abort 对运行中任务
        // 无效，线程会常驻毁 stderr——评审 M3 引 tokio 1.54 join.rs 文档）。
        let spinner = tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let elapsed = start.elapsed();
                let m = elapsed.as_secs() / 60;
                let s = elapsed.as_secs() % 60;
                let mut stderr = std::io::stderr().lock();
                let _ = write!(stderr, "\r\x1b[K⏱ 思考中 {m:02}:{s:02}");
                let _ = stderr.flush();
            }
        });
        // Ctrl-C → daemon 侧取消（一次）；select 让长工具调用静默期的
        // Ctrl-C 立即生效，不等下一个 SSE 事件（评审 M5③）。
        let mut ctrl_c = std::pin::pin!(tokio::signal::ctrl_c());
        let mut rx = match client.stream_turn(&session_id, input).await {
            Ok(rx) => rx,
            Err(e) => {
                spinner.abort();
                eprintln!("\n\x1b[31m{e}\x1b[0m");
                continue;
            }
        };
        let mut cancel_sent = false;
        let mut errored: Option<String> = None;
        loop {
            tokio::select! {
                event = rx.recv() => {
                    let Some(event) = event else { break };
                    match &event {
                        AttachEvent::Done => break,
                        AttachEvent::Error(e) => {
                            errored = Some(e.clone());
                            break;
                        }
                        other => render_attach_event(other),
                    }
                }
                _ = ctrl_c.as_mut() => {
                    // Ctrl-C → daemon 侧取消（一次，select 让长工具静默期
                    // 的 Ctrl-C 立即生效——评审 M5③）。
                    if !cancel_sent {
                        cancel_sent = true;
                        eprintln!("\n\x1b[33m(取消中…)\x1b[0m");
                        let _ = client.cancel_turn(&session_id).await;
                    }
                }
            }
        }
        spinner.abort();
        let elapsed = start.elapsed();
        if let Some(e) = errored {
            eprintln!(
                "\r\x1b[K\x1b[31m✗ 失败（{:02}:{:02}）\x1b[0m",
                elapsed.as_secs() / 60,
                elapsed.as_secs() % 60
            );
            eprintln!("\n\x1b[31m错误:\x1b[0m {e}");
        } else if elapsed.as_secs() >= 1 {
            eprintln!(
                "\r\x1b[K✅ 完成（{:02}:{:02}）",
                elapsed.as_secs() / 60,
                elapsed.as_secs() % 60
            );
        } else {
            eprintln!("\r\x1b[K✅ 完成");
        }
    }
    Ok(())
}
