//! `dtcode memory` 子命令：两阶段记忆固化的显式触发点（G1 接线）。
//!
//! - `dtcode memory consolidate`：从最近一个会话抽取持久信号并合并进
//!   MEMORY 摘要（调 LLM 两次：extract + consolidate）。
//! - `dtcode memory show`：打印当前注入摘要（会话启动时会被拼进 system 的内容）。
//! - `dtcode memory clear`：删除 MEMORY 摘要（原子条目保留）。

use anyhow::anyhow;

pub fn run(action: &str) -> anyhow::Result<()> {
    match action {
        "show" => show(),
        "clear" => clear(),
        "consolidate" => consolidate_blocking(),
        other => Err(anyhow!(
            "unknown memory action '{other}'. Usage: dtcode memory <consolidate|show|clear>"
        )),
    }
}

fn show() -> anyhow::Result<()> {
    let mem = dtcloud_code_memory::Memory::load();
    match dtcloud_code_memory::consolidate::injection_summary(&mem) {
        Some(s) => {
            println!("{s}");
            Ok(())
        }
        None => {
            println!("（记忆为空——先运行 dtcode memory consolidate）");
            Ok(())
        }
    }
}

fn clear() -> anyhow::Result<()> {
    let mem = dtcloud_code_memory::Memory::load();
    if mem.forget("__memory_summary__") {
        println!("MEMORY 摘要已清除（原子条目保留，可用 remember/recall 查看）");
    } else {
        println!("没有 MEMORY 摘要可清除");
    }
    Ok(())
}

fn consolidate_blocking() -> anyhow::Result<()> {
    // 最近会话的消息作为抽取源（list_sessions 按时间倒序，取第一条）。
    let sessions = dtcloud_code_core::session_store::list_sessions()
        .map_err(|e| anyhow!("读取会话存储失败: {e}"))?;
    let sid = sessions
        .first()
        .filter(|s| s.message_count > 0)
        .map(|s| s.id.clone())
        .ok_or_else(|| anyhow!("没有历史会话可抽取（先跑一次 dtcode 对话）"))?;
    let messages = dtcloud_code_core::session_store::load_session(&sid)
        .map_err(|e| anyhow!("加载会话 {sid} 失败: {e}"))?;
    if messages.is_empty() {
        return Err(anyhow!("会话 {sid} 为空，无可抽取内容"));
    }
    println!("从会话 {sid}（{} 条消息）抽取持久信号…", messages.len());

    // Provider 复用 chat 的装配路径。
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async move {
        let config = crate::commands::provider_setup::ensure_providers_or_guide(None)?;
        let setup = crate::commands::setup_provider_and_registry(
            &config,
            dtcloud_code_core::remote::active_target(),
        )
        .await?;
        let cancel = tokio_util::sync::CancellationToken::new();

        println!("Phase 1/2：抽取信号…");
        let signals = dtcloud_code_memory::consolidate::extract_signals(
            &messages,
            setup.provider.as_ref(),
            &cancel,
        )
        .await
        .map_err(|e| anyhow!("抽取失败: {e}"))?;
        if signals.is_empty() {
            println!("未发现持久信号（会话可能都是临时性内容）——不更新记忆。");
            return Ok(());
        }
        for s in &signals {
            println!("  · {s}");
        }

        println!("Phase 2/2：合并进 MEMORY 摘要…");
        let mem = dtcloud_code_memory::Memory::load();
        let lines = dtcloud_code_memory::consolidate::consolidate(
            &signals,
            &mem,
            setup.provider.as_ref(),
            &cancel,
        )
        .await
        .map_err(|e| anyhow!("合并失败: {e}"))?;
        println!("完成：新摘要 {lines} 行。下次会话启动自动注入（dtcode memory show 可预览）。");
        anyhow::Ok(())
    })
}
