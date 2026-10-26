//! daemon 连接模式（Batch 7.2 M4，RFC §D3 Desktop 行 + §D8 M4 行）。
//!
//! Desktop 默认本进程直调（`in_process`，chat.rs 现状不变）；用户在设置里
//! 切到 `shared` 后，chat 流与 session 列表两条路径经 IPC 走共享 daemon。
//! IPC 客户端复用 `dtcloud_code_core::daemon_client`（M4 下沉，RFC §3.1）。
//!
//! 范围红线（RFC §5 风险注记）：只做传输层骨架，其余 30+ Tauri command 的
//! 完整切换另立工单。daemon 未运行时返回机器可读错误码 `[daemon_off]`
//! （前端可据其提示启动命令），**绝不隐式拉起 daemon**（D6-1 opt-in 红线）。

use crate::commands::state::{AppState, ToolEvent};
use dtcloud_code_config::DaemonMode;
use dtcloud_code_core::daemon_client::{AttachClient, AttachEvent};
use tauri::{Emitter, State};

/// 读取当前连接模式（配置 `[daemon].mode`；缺省 `in_process`）。
#[tauri::command]
pub async fn get_daemon_connection_mode() -> Result<String, String> {
    let mode =
        tokio::task::spawn_blocking(|| dtcloud_code_config::loader::load_or_auto(None).daemon.mode)
            .await
            .map_err(|e| format!("读取连接模式失败: {e}"))?;
    Ok(mode.as_str().to_string())
}

/// 设置连接模式（toml_edit 往返保留注释与未知字段；重启客户端生效）。
#[tauri::command]
pub async fn set_daemon_connection_mode(mode: String) -> Result<(), String> {
    let parsed = DaemonMode::parse(&mode)
        .ok_or_else(|| format!("不支持的连接模式: {mode}（可选 in_process / shared）"))?;
    tokio::task::spawn_blocking(move || {
        let home = super::config::home_str();
        if home.is_empty() {
            return Err("无法确定用户主目录（$HOME / %USERPROFILE% 均未设置）".into());
        }
        let config_dir = std::path::PathBuf::from(&home).join(".dtcloud-code");
        std::fs::create_dir_all(&config_dir).map_err(|e| format!("创建目录失败: {e}"))?;
        let config_path = config_dir.join("config.toml");
        // 评审 C1：文件存在但读取失败（权限/被占用/竞态删除）时显式报错，
        // 绝不回退空文档按全新配置重写——那会整份清空用户原有配置。
        let existing = if config_path.exists() {
            std::fs::read_to_string(&config_path)
                .map_err(|e| format!("读取现有配置失败（拒绝覆盖重写）: {e}"))?
        } else {
            String::new()
        };
        let content = set_daemon_mode_in_toml(&existing, parsed.as_str())?;
        std::fs::write(&config_path, content).map_err(|e| format!("写入配置失败: {e}"))?;
        Ok(())
    })
    .await
    .map_err(|e| format!("保存连接模式失败: {e}"))?
}

/// 在现有 TOML 文本上更新 `[daemon].mode`，返回完整新文本（纯函数，可测）。
fn set_daemon_mode_in_toml(existing: &str, mode: &str) -> Result<String, String> {
    let mut doc = existing
        .parse::<toml_edit::Document>()
        .map_err(|e| format!("现有 config.toml 解析失败（拒绝静默改坏）: {e}"))?;
    doc["daemon"]["mode"] = toml_edit::value(mode);
    Ok(doc.to_string())
}

/// 共享模式入口统一判定：daemon 必须在运行，否则 `[daemon_off]`（D6-1：
/// 不隐式拉起）。
async fn ensure_daemon_available() -> Result<AttachClient, String> {
    let client = AttachClient;
    if !client.daemon_running().await {
        return Err(
            "[daemon_off] 共享 daemon 模式需要常驻 daemon：请先运行 `dtcode daemon start`（或在设置中切回本进程模式）"
                .into(),
        );
    }
    Ok(client)
}

/// 会话列表：shared 模式走 daemon `/api/sessions`（跨端同池可见），
/// in_process 模式读本地 session_store（现状语义）。
#[tauri::command]
pub async fn list_sessions() -> Result<serde_json::Value, String> {
    let shared = tokio::task::spawn_blocking(|| {
        dtcloud_code_config::loader::load_or_auto(None).daemon.mode == DaemonMode::Shared
    })
    .await
    .map_err(|e| e.to_string())?;

    if shared {
        let client = ensure_daemon_available().await?;
        let (code, v) = client
            .request_json("GET", "/api/sessions", None)
            .await
            .map_err(|e| format!("[daemon_off] {e}"))?;
        if code != 200 {
            return Err(format!("daemon sessions 查询失败 ({code})"));
        }
        return Ok(v);
    }
    let rows = tokio::task::spawn_blocking(dtcloud_code_core::session_store::list_sessions)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    // 手工映射（SessionInfo 无 Serialize）：字段与 daemon `/api/sessions`
    // 的持久化部分同构（task_summary = title 或 preview；in_process 无运行
    // 态注册表，status 恒为 "saved"）。
    let sessions: Vec<serde_json::Value> = rows
        .iter()
        .map(|s| {
            serde_json::json!({
                "id": s.id,
                "task_summary": if s.title.is_empty() { s.preview.clone() } else { s.title.clone() },
                "status": "saved",
                "model": s.model,
                "updated_at": s.updated_at,
                "message_count": s.message_count,
                "turn_count": s.turn_count,
                "recovery_point": s.recovery_point,
            })
        })
        .collect();
    Ok(serde_json::json!({ "sessions": sessions }))
}

/// 共享模式的 chat 事件载荷映射：wire 事件 → 与本地 `stream_event_payload`
/// 完全相同的 (event_type, data) 形状——前端零改动（M4 传输层骨架的衔接点）。
pub(crate) fn attach_event_payload(event: &AttachEvent) -> Option<(&'static str, String)> {
    match event {
        AttachEvent::TextDelta(text) => Some(("text", text.clone())),
        AttachEvent::ReasoningDelta(text) => Some(("reasoning", text.clone())),
        AttachEvent::ToolCall { name, id, .. } => Some((
            "tool_call",
            serde_json::json!({ "id": id, "name": name }).to_string(),
        )),
        AttachEvent::ToolResult {
            name,
            id,
            success,
            result,
        } => {
            // 按字符截断（中文/emoji UTF-8 边界），与本地路径同一策略。
            let summary: String = result.chars().take(80).collect();
            Some((
                "tool_result",
                serde_json::json!({
                    "id": id,
                    "name": name,
                    "success": success,
                    "summary": summary,
                })
                .to_string(),
            ))
        }
        AttachEvent::TurnSummary(summary) => Some((
            "turn_summary",
            serde_json::to_string(summary).unwrap_or_else(|_| "{}".to_string()),
        )),
        AttachEvent::Done => Some(("done", String::new())),
        AttachEvent::Error(error) => Some(("error", error.clone())),
        AttachEvent::Failover { from, to, reason } => Some((
            "failover",
            serde_json::json!({"from": from, "to": to, "reason": reason}).to_string(),
        )),
        AttachEvent::Routed { to, tier, gate } => Some((
            "routed",
            serde_json::json!({"to": to, "tier": tier, "gate": gate}).to_string(),
        )),
    }
}

/// 共享模式的 chat_send：turn 经 daemon `/api/chat/stream`（SSE over IPC），
/// 事件以与本地路径相同的 Tauri 事件形状转发（前端零改动）。
///
/// 会话语义（RFC §D3 约束 3）：Desktop 单会话——同一 session_id 在 daemon
/// 侧加载同一份持久化历史（同一 `~/.dtcloud-code`），首个 turn 换取新 id。
pub(crate) async fn daemon_chat_send(
    app: &tauri::AppHandle,
    state: &State<'_, AppState>,
    message: &str,
    mode: Option<&str>,
) -> Result<(), String> {
    let client = ensure_daemon_available().await?;

    let mut session_id = state.session_id.lock().await.clone();
    if session_id.is_empty() {
        session_id = client
            .new_session()
            .await
            .map_err(|e| format!("[daemon_off] {e}"))?;
        *state.session_id.lock().await = session_id.clone();
    }

    // plan/build 与 daemon 侧 gate 对齐（serve `/api/mode` 同一契约）。
    // best-effort：失败不阻断 turn（daemon 缺省 gate 仍可用），stderr 留诊断。
    if let Some(mode) = mode.filter(|m| !m.is_empty()) {
        let body = serde_json::json!({ "mode": mode }).to_string();
        if let Err(e) = client
            .request_json_with_headers(
                "POST",
                "/api/mode",
                Some(&body),
                &[("x-session-id", session_id.as_str())],
            )
            .await
        {
            eprintln!("[daemon_chat] /api/mode({mode}) 应用失败（不阻断）: {e}");
        }
    }

    let mut rx = client
        .stream_turn(&session_id, message)
        .await
        .map_err(|e| format!("[daemon_off] {e}"))?;

    let mut done_seen = false;
    let mut errored = false;
    while let Some(event) = rx.recv().await {
        match &event {
            AttachEvent::Done => done_seen = true,
            AttachEvent::Error(_) => errored = true,
            _ => {}
        }
        if let Some((event_type, data)) = attach_event_payload(&event) {
            let _ = app.emit(
                "chat-event",
                ToolEvent {
                    event_type: event_type.into(),
                    data,
                },
            );
        }
        if done_seen || errored {
            break;
        }
    }
    // 流关闭但无 Done（daemon abort/连接断开）且未发过 error：补 done 让
    // 前端退出加载态（与本地取消路径同一语义；error 已发则不重复）。
    if !done_seen && !errored {
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "done".into(),
                data: String::new(),
            },
        );
    }
    Ok(())
}

/// 共享模式的 chat_cancel：daemon 侧 abort（与 WebUI cancel 同语义）。
pub(crate) async fn daemon_chat_cancel(state: &State<'_, AppState>) -> Result<(), String> {
    let client = ensure_daemon_available().await?;
    let session_id = state.session_id.lock().await.clone();
    if session_id.is_empty() {
        return Ok(()); // 无活动会话，无 turn 可取消
    }
    client
        .cancel_turn(&session_id)
        .await
        .map_err(|e| e.to_string())
}

/// 当前是否共享模式（配置读取；chat.rs 的分支判定用）。
pub(crate) async fn is_shared_mode() -> bool {
    tokio::task::spawn_blocking(|| {
        dtcloud_code_config::loader::load_or_auto(None).daemon.mode == DaemonMode::Shared
    })
    .await
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_mode_toml_roundtrip_preserves_other_fields() {
        let existing =
            "# 注释保留\n[tools]\nenabled = [\"read_file\"]\n\n[daemon]\nmode = \"in_process\"\n";
        let out = set_daemon_mode_in_toml(existing, "shared").unwrap();
        assert!(out.contains("mode = \"shared\""), "mode 已更新: {out}");
        assert!(out.contains("[tools]"), "其它段保留: {out}");
        assert!(out.contains("# 注释保留"), "注释保留: {out}");
        // 再改回：幂等。
        let back = set_daemon_mode_in_toml(&out, "in_process").unwrap();
        assert!(back.contains("mode = \"in_process\""));
    }

    #[test]
    fn daemon_mode_toml_creates_section_on_empty_config() {
        let out = set_daemon_mode_in_toml("", "shared").unwrap();
        // 不变量：输出可解析回 daemon.mode == shared（toml_edit 0.20 对空文档
        // 建表的序列化形态不承诺表头文本，锚定语义而非字节）。
        let doc = out.parse::<toml_edit::Document>().expect("parse back");
        let mode = doc["daemon"]["mode"].as_str().expect("daemon.mode 存在");
        assert_eq!(mode, "shared");
        assert!(out.contains("shared"), "输出含模式值: {out}");
    }

    #[test]
    fn daemon_mode_toml_rejects_corrupt_config() {
        // 现有文件损坏 → 显式报错，不静默改坏（与 write_config_toml 同纪律）。
        assert!(set_daemon_mode_in_toml("][ not toml ][", "shared").is_err());
    }

    #[test]
    fn attach_event_payload_matches_local_wire_shape() {
        use dtcloud_code_core::daemon_client::AttachEvent as E;
        // 与 chat.rs stream_event_payload 的形状逐字段对齐（前端零改动的前提）。
        let (t, d) = attach_event_payload(&E::TextDelta("你好".into())).unwrap();
        assert_eq!(t, "text");
        assert_eq!(d, "你好");

        let (t, d) = attach_event_payload(&E::ToolCall {
            name: "read_file".into(),
            id: "t1".into(),
            arguments: "{}".into(),
        })
        .unwrap();
        assert_eq!(t, "tool_call");
        assert_eq!(d, r#"{"id":"t1","name":"read_file"}"#);

        let (t, d) = attach_event_payload(&E::ToolResult {
            name: "read_file".into(),
            id: "t1".into(),
            success: true,
            result: "内容".repeat(50), // 100 字符 → 截 80
        })
        .unwrap();
        assert_eq!(t, "tool_result");
        let v: serde_json::Value = serde_json::from_str(&d).unwrap();
        assert_eq!(v["success"], true);
        let summary = v["summary"].as_str().unwrap();
        assert_eq!(summary.chars().count(), 80, "按字符截断 80");

        let (t, _) = attach_event_payload(&E::Done).unwrap();
        assert_eq!(t, "done");
        let (t, d) = attach_event_payload(&E::Error("boom".into())).unwrap();
        assert_eq!(t, "error");
        assert_eq!(d, "boom");

        let (t, d) = attach_event_payload(&E::Failover {
            from: "a".into(),
            to: "b".into(),
            reason: "rate_limited".into(),
        })
        .unwrap();
        assert_eq!(t, "failover");
        assert!(d.contains("rate_limited"));
    }
}
