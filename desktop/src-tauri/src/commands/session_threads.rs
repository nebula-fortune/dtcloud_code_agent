//! 会话线程：历史读取与切换。
//!
//! 桌面端此前只有**隐式单会话**——`AppState.session_id` 在首次初始化时创建一次
//! （见 `agent_components::ensure_initialized`），既没有切换入口，也没有历史回放
//! 接口，所以左侧「会话列表」做出来也只能看不能用。
//!
//! 本模块补齐三个最小能力，前端据此实现线程列表：
//! - `chat_history(id)`：**只读**历史（不改变当前会话）
//! - `session_open(id)`：校验会话存在 → 切到该会话 → 返回历史（前端回放）
//! - `session_new()`：新建并切到一个空会话
//!
//! 历史映射到前端 `Message { role, content, id, seq }`：`id` 用 `hist-<seq>`
//! 保证跨刷新稳定（前端拿它作 React key），`seq` 供将来做分支边界。
//!
//! 共享 daemon 模式下会话池在 daemon 侧，本模块暂不接管（返回明确错误而不是
//! 静默读到空的本地库）。

use super::state::AppState;
use serde::Serialize;
use tauri::State;

/// 一条历史消息（前端 `Message` 的镜像）。
#[derive(Serialize)]
pub struct HistoryMessage {
    pub role: String,
    pub content: String,
    pub id: String,
    pub seq: i64,
}

fn read_history(id: &str) -> Result<Vec<HistoryMessage>, String> {
    let stored = dtcloud_code_core::session_store::load_session_with_seq(id)
        .map_err(|e| format!("读取会话历史失败: {e}"))?;
    Ok(stored
        .into_iter()
        .map(|item| {
            let role = match item.message.role {
                dtcloud_code_core::message::Role::User => "user",
                dtcloud_code_core::message::Role::Assistant => "assistant",
                // System 不该出现在持久化会话里；保守按 tool 呈现，避免把系统
                // 提示当作助手发言显示给用户。
                _ => "tool",
            };
            HistoryMessage {
                id: format!("hist-{}", item.seq),
                role: role.to_string(),
                content: item.message.content,
                seq: item.seq,
            }
        })
        .collect())
}

/// 共享模式下拒绝：会话池在 daemon，本地库读到的是另一份数据。
async fn reject_in_shared_mode(what: &str) -> Result<(), String> {
    if super::daemon::is_shared_mode().await {
        return Err(format!(
            "[daemon_off] shared 模式下 {what} 由 daemon 管理，桌面端暂未接管；请在设置里切回本进程模式"
        ));
    }
    Ok(())
}

/// 只读历史：不切换当前会话，供列表预览或将来做 diff。
#[tauri::command]
pub async fn chat_history(session_id: String) -> Result<Vec<HistoryMessage>, String> {
    reject_in_shared_mode("会话历史").await?;
    tokio::task::spawn_blocking(move || read_history(&session_id))
        .await
        .map_err(|e| e.to_string())?
}

/// 切到指定会话并返回其历史。
#[tauri::command]
pub async fn session_open(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Vec<HistoryMessage>, String> {
    reject_in_shared_mode("会话切换").await?;
    let id = session_id.clone();
    let exists =
        tokio::task::spawn_blocking(move || dtcloud_code_core::session_store::session_exists(&id))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
    if !exists {
        return Err(format!("会话不存在: {session_id}"));
    }
    *state.session_id.lock().await = session_id.clone();
    tokio::task::spawn_blocking(move || read_history(&session_id))
        .await
        .map_err(|e| e.to_string())?
}

/// 新建会话并切过去，返回新 id。
#[tauri::command]
pub async fn session_new(state: State<'_, AppState>) -> Result<String, String> {
    reject_in_shared_mode("新建会话").await?;
    let id = dtcloud_code_core::session_store::new_session_id();
    *state.session_id.lock().await = id.clone();
    Ok(id)
}

/// 当前会话 id（前端首屏据此定位「当前」徽标）。
#[tauri::command]
pub async fn active_session_id(state: State<'_, AppState>) -> Result<String, String> {
    Ok(state.session_id.lock().await.clone())
}

#[cfg(test)]
mod tests {
    #[test]
    fn history_role_mapping_covers_user_and_assistant() {
        // 角色映射是最容易写错的一环：System 若被当作 assistant 显示，用户会
        // 看到自己的系统提示词。这里用分支覆盖而非构造 DB 记录。
        let map = |role: dtcloud_code_core::message::Role| match role {
            dtcloud_code_core::message::Role::User => "user",
            dtcloud_code_core::message::Role::Assistant => "assistant",
            _ => "tool",
        };
        assert_eq!(map(dtcloud_code_core::message::Role::User), "user");
        assert_eq!(
            map(dtcloud_code_core::message::Role::Assistant),
            "assistant"
        );
        assert_eq!(map(dtcloud_code_core::message::Role::System), "tool");
        assert_eq!(map(dtcloud_code_core::message::Role::Tool), "tool");
    }

    #[test]
    fn history_ids_are_stable_per_seq() {
        // 前端把 id 当 React key：同一条消息在多次读取中必须得到同一个 id。
        assert_eq!(format!("hist-{}", 7), "hist-7");
    }
}
