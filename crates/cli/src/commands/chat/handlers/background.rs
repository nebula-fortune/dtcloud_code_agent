use super::*;

pub(super) async fn handle_bg_args(rest: &str, ctx: &mut SlashCtx<'_>) {
    if rest.is_empty() {
        eprintln!("\x1b[33m用法:\x1b[0m /bg <prompt> | /bg list | /bg drop <N>");
        return;
    }
    if rest == "list" {
        let sessions = ctx.bg_manager.list();
        if sessions.is_empty() {
            eprintln!("没有后台会话。");
        } else {
            eprintln!("\n\x1b[1m后台会话 ({}):\x1b[0m", sessions.len());
            for session in sessions {
                let status = match &session.status {
                    dtcloud_code_core::bg_session::BgStatus::Running => "\x1b[33m运行中\x1b[0m",
                    dtcloud_code_core::bg_session::BgStatus::Done => "\x1b[32m已完成\x1b[0m",
                    dtcloud_code_core::bg_session::BgStatus::Error(_) => "\x1b[31m错误\x1b[0m",
                };
                eprintln!("  #{} [{}] {}", session.id, status, session.prompt);
            }
            eprintln!();
        }
        return;
    }
    if let Some(drop_arg) = rest.strip_prefix("drop ") {
        match drop_arg.trim().parse::<usize>() {
            Ok(id) => {
                if ctx.bg_manager.drop(id) {
                    eprintln!("\x1b[32m✓ Dropped bg #{id}\x1b[0m");
                } else {
                    eprintln!("\x1b[33mNo bg session #{id}\x1b[0m");
                }
            }
            Err(_) => eprintln!("\x1b[33m用法:\x1b[0m /bg drop <N>"),
        }
        return;
    }
    if ctx.bg_manager.is_full() {
        eprintln!("\x1b[31m后台会话已满（最多16个）。请先删除一个。\x1b[0m");
        return;
    }
    let bg_agent = match ctx.state.manager.create_new().await {
        Ok((_id, agent)) => agent,
        Err(e) => {
            eprintln!("\x1b[31mbg 创建会话失败: {e}\x1b[0m");
            return;
        }
    };
    let id = ctx
        .bg_manager
        .spawn(rest.to_string(), bg_agent, ctx.bg_tx.clone());
    eprintln!("\x1b[1;36m[bg #{id} spawned]\x1b[0m {rest}");
}
