use super::*;

pub(super) async fn handle_loop(args: &str, ctx: &mut SlashCtx<'_>) {
    let args = args.trim();
    if args.is_empty() || args == "help" {
        eprintln!("\x1b[1m/loop — 重复执行任务\x1b[0m");
        eprintln!("  /loop <prompt>      启动循环任务（最大 100 轮）");
        eprintln!("  /loop stop          停止当前循环");
        eprintln!("  /loop status        查看循环状态");
        eprintln!("  /loop max <N> <p>   设置最大迭代次数后启动");
        return;
    }
    if args == "stop" {
        ctx.state.loop_state.request_stop();
        eprintln!("\x1b[33m循环已停止\x1b[0m");
        return;
    }
    if args == "status" || args == "s" {
        let status = ctx.state.loop_state.status_line();
        eprintln!("  {status}");
        return;
    }

    // Parse optional max: /loop max 5 do the thing
    let (max_iterations, prompt) = if let Some(rest) = args.strip_prefix("max ") {
        let mut parts = rest.splitn(2, ' ');
        let max_str = parts.next().unwrap_or("0");
        let prompt = parts.next().unwrap_or("").to_string();
        let max: u32 = max_str.parse().unwrap_or(10);
        (max, prompt)
    } else {
        (0, args.to_string())
    };

    if prompt.is_empty() {
        eprintln!("\x1b[33m/loop 需要提供任务描述\x1b[0m");
        return;
    }

    // Create fresh loop state and share it.
    let loop_state = ctx
        .state
        .loop_state
        .set_active(prompt.clone(), max_iterations);

    // Spawn a background task that runs the agent in a loop.
    let manager = ctx.state.manager.clone();
    let prompt_clone = prompt.clone();

    tokio::spawn(async move {
        let mut iteration = 0u32;
        eprintln!(
            "\x1b[36m♻ 循环启动: \"{prompt_clone}\" (最多 {max} 轮)\x1b[0m",
            max = loop_state.max_iterations
        );
        while loop_state.should_continue() {
            iteration = loop_state.next_iteration();
            eprintln!(
                "\n\x1b[1;36m⟳ 第 {iteration}/{max} 轮\x1b[0m",
                max = loop_state.max_iterations
            );

            let agent_arc = match manager.get_or_create("loop_session").await {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("\x1b[31m循环错误: 无法创建 agent — {e}\x1b[0m");
                    break;
                }
            };

            let result = {
                let mut agent = agent_arc.lock().await;
                agent.run(&prompt_clone).await
            };

            match result {
                Ok(()) => {}
                Err(e) => {
                    eprintln!("\x1b[31m第 {iteration} 轮错误: {e}\x1b[0m");
                }
            }
        }
        eprintln!(
            "\x1b[32m✓ 循环完成: {iteration}/{max} 轮\x1b[0m",
            max = loop_state.max_iterations
        );
    });
}
