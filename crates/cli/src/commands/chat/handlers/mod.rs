pub enum SlashCommandResult {
    Continue,
    Quit,
}

pub(super) enum Slash {
    Quit,
    Help,
    Clear,
    Image(String),
    Plugin(String),
    Skill(String),
    Bg(String),
    Checkpoint(String),
    Watch(String),
    Undo,
    Diff,
    Changes,
    Discard(String),
    Cost,
    Usage,
    Status,
    Context,
    Distill(String),
    Compact,
    Recall(String),
    Sessions,
    Resume(String),
    Loop(String),
    App,
    Empty,
    Unknown(String),
}

pub(super) struct SlashCtx<'a> {
    bg_manager: &'a mut dtcloud_code_core::bg_session::BgManager,
    state: &'a super::ReplState,
    bg_tx: &'a tokio::sync::mpsc::UnboundedSender<(usize, dtcloud_code_core::bg_session::BgStatus)>,
}

pub(super) fn command_args(input: &str, command: &str) -> String {
    input.strip_prefix(command).unwrap_or("").trim().to_string()
}

pub(super) fn parse_slash(input: &str) -> Option<Slash> {
    let slash = match input {
        "/quit" | "/exit" | "/q" => Slash::Quit,
        "/help" | "/h" => Slash::Help,
        "/clear" => Slash::Clear,
        s if s.starts_with("/image") => Slash::Image(command_args(s, "/image")),
        s if s.starts_with("/plugin") => Slash::Plugin(command_args(s, "/plugin")),
        s if s == "/skill" || s.starts_with("/skill ") => Slash::Skill(command_args(s, "/skill")),
        s if s.starts_with("/bg") => Slash::Bg(command_args(s, "/bg")),
        "/undo" => Slash::Undo,
        "/diff" => Slash::Diff,
        s if s.starts_with("/checkpoint") => Slash::Checkpoint(command_args(s, "/checkpoint")),
        s if s.starts_with("/watch") => Slash::Watch(command_args(s, "/watch")),
        "/changes" => Slash::Changes,
        s if s == "/discard" || s.starts_with("/discard ") => {
            Slash::Discard(command_args(s, "/discard"))
        }
        "/cost" => Slash::Cost,
        "/usage" => Slash::Usage,
        "/status" => Slash::Status,
        "/context" => Slash::Context,
        s if s == "/distill" || s.starts_with("/distill ") => {
            Slash::Distill(command_args(s, "/distill"))
        }
        "/compact" => Slash::Compact,
        s if s == "/recall" || s.starts_with("/recall ") => {
            Slash::Recall(command_args(s, "/recall"))
        }
        "/sessions" => Slash::Sessions,
        s if s.starts_with("/resume ") => Slash::Resume(command_args(s, "/resume")),
        s if s == "/loop" || s.starts_with("/loop ") => Slash::Loop(command_args(s, "/loop")),
        "/app" => Slash::App,
        "/" | "" => Slash::Empty,
        s if s.starts_with('/') => Slash::Unknown(s.to_string()),
        _ => return None,
    };
    Some(slash)
}

pub async fn handle_slash_command(
    input: &str,
    bg_manager: &mut dtcloud_code_core::bg_session::BgManager,
    state: &std::sync::Arc<super::ReplState>,
    bg_tx: &tokio::sync::mpsc::UnboundedSender<(usize, dtcloud_code_core::bg_session::BgStatus)>,
) -> SlashCommandResult {
    let slash = match parse_slash(input) {
        Some(slash) => slash,
        None => return SlashCommandResult::Continue,
    };
    let mut ctx = SlashCtx {
        bg_manager,
        state: state.as_ref(),
        bg_tx,
    };
    run_slash(slash, &mut ctx).await
}

pub(super) async fn run_slash(slash: Slash, ctx: &mut SlashCtx<'_>) -> SlashCommandResult {
    match slash {
        Slash::Quit => handle_quit(),
        Slash::Help => handle_help(),
        Slash::Clear => handle_clear(ctx).await,
        Slash::Image(path) => {
            handle_image_args(&path).await;
            SlashCommandResult::Continue
        }
        Slash::Plugin(args) => {
            handle_plugin_args(&args).await;
            SlashCommandResult::Continue
        }
        Slash::Skill(args) => {
            let sid = ctx.state.current_sid.lock().await.clone();
            handle_skill_args(&args, sid).await;
            SlashCommandResult::Continue
        }
        Slash::Bg(args) => {
            handle_bg_args(&args, ctx).await;
            SlashCommandResult::Continue
        }
        Slash::Undo => handle_undo(ctx).await,
        Slash::Diff => handle_diff(ctx).await,
        Slash::Checkpoint(args) => handle_checkpoint(ctx, &args).await,
        Slash::Watch(args) => handle_watch(ctx, &args).await,
        Slash::Changes => handle_changes(ctx).await,
        Slash::Discard(path) => handle_discard(&path, ctx).await,
        Slash::Cost => handle_cost(ctx).await,
        Slash::Usage => handle_usage(ctx).await,
        Slash::Status => handle_status(ctx).await,
        Slash::Context => handle_context(ctx).await,
        Slash::Distill(focus) => handle_distill(&focus, ctx).await,
        Slash::Compact => handle_compact(ctx).await,
        Slash::Recall(query) => handle_recall(&query, ctx).await,
        Slash::Sessions => handle_sessions().await,
        Slash::Resume(id) => handle_resume(&id, ctx).await,
        Slash::Loop(args) => {
            handle_loop(&args, ctx).await;
            SlashCommandResult::Continue
        }
        Slash::App => {
            handle_app();
            SlashCommandResult::Continue
        }
        Slash::Empty => {
            print_slash_help();
            SlashCommandResult::Continue
        }
        Slash::Unknown(input) => {
            eprintln!("\x1b[33m未知命令: {input}\x1b[0m  输入 /help 查看可用命令。");
            SlashCommandResult::Continue
        }
    }
}

mod app;
mod background;
mod help;
mod loop_cmd;
mod plugins;
mod session;
mod skills;
mod watch;
mod workflow;

use app::handle_app;
use background::handle_bg_args;
use help::{handle_help, handle_quit, print_slash_help};
use loop_cmd::handle_loop;
use plugins::handle_plugin_args;
use session::{
    handle_compact, handle_context, handle_distill, handle_recall, handle_resume, handle_sessions,
};
use skills::{handle_image_args, handle_skill_args};
use watch::handle_watch;
use workflow::{
    handle_changes, handle_checkpoint, handle_clear, handle_cost, handle_diff, handle_discard,
    handle_status, handle_undo, handle_usage,
};

#[cfg(test)]
mod tests;
