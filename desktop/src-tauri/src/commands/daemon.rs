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
        .parse::<toml_edit::DocumentMut>()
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
        AttachEvent::Phase { phase } => {
            Some(("phase", serde_json::json!({"phase": phase}).to_string()))
        }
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

    apply_daemon_mode(&client, &session_id, mode).await?;

    let rx = client
        .stream_turn(&session_id, message)
        .await
        .map_err(|e| format!("[daemon_off] {e}"))?;
    pump_turn_events(app, rx).await;
    Ok(())
}

/// 共享模式的 chat_regenerate：daemon 侧 `/api/chat/regenerate`（就地回滚到
/// 最后一个持久化 user 行并重跑），事件形状与 send 完全一致。
pub(crate) async fn daemon_chat_regenerate(
    app: &tauri::AppHandle,
    state: &State<'_, AppState>,
    mode: Option<&str>,
) -> Result<(), String> {
    let client = ensure_daemon_available().await?;
    let session_id = state.session_id.lock().await.clone();
    if session_id.is_empty() {
        return Err("当前会话尚无消息，无法重新生成".into());
    }
    apply_daemon_mode(&client, &session_id, mode).await?;
    let rx = client
        .regenerate_turn(&session_id)
        .await
        .map_err(|e| format!("[daemon_off] {e}"))?;
    pump_turn_events(app, rx).await;
    Ok(())
}

/// plan/build 与 daemon 侧 gate 对齐（serve `/api/mode` 同一契约）。
/// 评审 C2①：应用失败必须 fail-closed——放行会让计划轮以 daemon 会话
/// 当前 gate（缺省 build/WorkspaceWrite）执行，可能产生写操作；前端
/// 据 [daemon_mode_fail] 前缀机器判读（与 [daemon_off]/[plan_stale] 同范式）。
async fn apply_daemon_mode(
    client: &AttachClient,
    session_id: &str,
    mode: Option<&str>,
) -> Result<(), String> {
    let Some(mode) = mode.filter(|m| !m.is_empty()) else {
        return Ok(());
    };
    let body = serde_json::json!({ "mode": mode }).to_string();
    match client
        .request_json_with_headers(
            "POST",
            "/api/mode",
            Some(&body),
            &[("x-session-id", session_id)],
        )
        .await
    {
        Ok((200, _)) => Ok(()),
        Ok((code, v)) => {
            let detail = v
                .get("error")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            eprintln!("[daemon_chat] /api/mode({mode}) 失败 ({code}){detail}，fail-closed");
            Err(daemon_mode_failure_message(mode, Some(code), detail))
        }
        Err(e) => {
            eprintln!("[daemon_chat] /api/mode({mode}) 不可达: {e}，fail-closed");
            Err(daemon_mode_failure_message(mode, None, &e.to_string()))
        }
    }
}

/// 将 daemon 侧 turn 事件泵成前端 `chat-event`；流关闭但无终止事件时补
/// done，让前端退出加载态（与本地取消路径同一语义；error 已发则不重复）。
async fn pump_turn_events(
    app: &tauri::AppHandle,
    mut rx: tokio::sync::mpsc::Receiver<AttachEvent>,
) {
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
    if !done_seen && !errored {
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "done".into(),
                data: String::new(),
            },
        );
    }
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

/// `/bg` 斜杠参数解析结果（子命令语义与终端 REPL /bg 对齐，
/// crates/cli/src/commands/chat/handlers/background.rs；cancel 为
/// daemon BgManager 独有能力，AttachClient 直接可用）。
#[derive(Debug)]
pub(crate) enum BgAction {
    /// 无参 / 非法子命令：回用法说明。
    Help,
    /// `/bg list`：列出 daemon 后台任务。
    List,
    /// `/bg cancel <N>`：协作取消。
    Cancel(usize),
    /// `/bg drop <N>`：从列表移除。
    Drop(usize),
    /// 其余整体作为后台 prompt 提交。
    Spawn(String),
}

/// 解析 `/bg ...` 斜杠命令（纯函数，可测；入参已 trim，以 `/bg` 开头）。
/// 与 REPL 的差异：bare `cancel`/`drop`（无 id）回用法说明而非当 prompt
/// 提交——REPL 会把 "/bg drop" 当后台任务文本，属于明显误触，桌面端不做。
pub(crate) fn parse_bg_command(trimmed: &str) -> BgAction {
    let rest = trimmed.strip_prefix("/bg").unwrap_or("").trim();
    let (head, tail) = match rest.split_once(' ') {
        Some((h, t)) => (h, t.trim()),
        None => (rest, ""),
    };
    match head {
        "" => BgAction::Help,
        "list" if tail.is_empty() => BgAction::List,
        "cancel" => match tail.parse::<usize>() {
            Ok(id) => BgAction::Cancel(id),
            Err(_) => BgAction::Help,
        },
        "drop" => match tail.parse::<usize>() {
            Ok(id) => BgAction::Drop(id),
            Err(_) => BgAction::Help,
        },
        // 其余整体作为 prompt（与 REPL 相同：拿整个 rest，不做关键词猜测）。
        _ => BgAction::Spawn(rest.to_string()),
    }
}

/// shared 模式的 `/bg` 斜杠命令（评审 C4）：路由 daemon `/daemon/bg` 族，
/// 事件形状与本地斜杠命令一致（text + done），前端零改动。
pub(crate) async fn daemon_bg_command(app: &tauri::AppHandle, trimmed: &str) -> Result<(), String> {
    let client = ensure_daemon_available().await?;
    let text = match parse_bg_command(trimmed) {
        BgAction::Help => {
            "用法：`/bg <prompt>` 提交后台任务 | `/bg list` 查看列表 | `/bg cancel <N>` 取消 | `/bg drop <N>` 移除"
                .to_string()
        }
        BgAction::List => match client.bg_list().await {
            Ok(rows) if rows.is_empty() => "没有后台任务。".to_string(),
            Ok(rows) => {
                let mut s = format!("**后台任务 ({})**\n\n", rows.len());
                for (id, prompt, status, error) in rows {
                    let status_zh = match status.as_str() {
                        "running" => "运行中",
                        "done" => "已完成",
                        "error" => "错误",
                        other => other,
                    };
                    s.push_str(&format!("- `#{id}` **{status_zh}** {prompt}"));
                    if let Some(e) = error {
                        s.push_str(&format!("（{e}）"));
                    }
                    s.push('\n');
                }
                s.push_str("\n`/bg cancel <N>` 取消，`/bg drop <N>` 移除。");
                s
            }
            Err(e) => format!("[daemon_off] {e}"),
        },
        BgAction::Spawn(prompt) => match client.bg_spawn(&prompt).await {
            Ok(id) => format!(
                "✅ 后台任务已提交 `#{id}`：{prompt}\n\n`/bg list` 查看进度，`/bg cancel {id}` 取消。"
            ),
            Err(e) => format!("❌ 后台任务提交失败：{e}"),
        },
        BgAction::Cancel(id) => match client.bg_cancel(id).await {
            Ok(true) => format!("✅ 已请求取消 `#{id}`（协作取消，终态以 `/bg list` 为准）。"),
            Ok(false) => format!("⚠️ `#{id}` 未处于可取消状态（可能已完成）。"),
            Err(e) => format!("❌ 取消失败：{e}"),
        },
        BgAction::Drop(id) => match client.bg_drop(id).await {
            Ok(true) => format!("✅ 已移除 `#{id}`。"),
            Ok(false) => format!("⚠️ 没有后台任务 `#{id}`。"),
            Err(e) => format!("❌ 移除失败：{e}"),
        },
    };
    let _ = app.emit(
        "chat-event",
        ToolEvent {
            event_type: "text".into(),
            data: text,
        },
    );
    let _ = app.emit(
        "chat-event",
        ToolEvent {
            event_type: "done".into(),
            data: String::new(),
        },
    );
    Ok(())
}

/// `/api/mode` 应用失败的统一报错（fail-closed，评审 C2①）。前端可据
/// `[daemon_mode_fail]` 前缀机器判读（与 [daemon_off]/[plan_stale] 同范式）。
fn daemon_mode_failure_message(mode: &str, code: Option<u16>, detail: &str) -> String {
    let where_ = match code {
        Some(c) => format!("HTTP {c}"),
        None => "IPC 不可达".to_string(),
    };
    let suffix = if detail.is_empty() {
        String::new()
    } else {
        format!("：{detail}")
    };
    format!(
        "[daemon_mode_fail] 无法为本轮建立 {mode} 模式预设（{where_}{suffix}），已取消本轮。请确认 daemon 正常运行（`dtcode daemon start`）后重试。"
    )
}

/// 当前是否共享模式（配置读取；chat.rs 的分支判定用）。
pub(crate) async fn is_shared_mode() -> bool {
    tokio::task::spawn_blocking(|| {
        dtcloud_code_config::loader::load_or_auto(None).daemon.mode == DaemonMode::Shared
    })
    .await
    .unwrap_or(false)
}

// ── 登录自启（平台矩阵缺口 G1；opt-in，D6-1）────────────────────

/// 平台不支持登录自启时 `get_daemon_autostart` 的取值。`enabled` / `disabled`
/// 来自 `AutostartState::as_str`；三者合起来是前端的 `DaemonAutostartState`。
pub const AUTOSTART_UNSUPPORTED: &str = "unsupported";

/// `set_daemon_autostart` 在「没有可登记的工作区」时的错误前缀——前端可机器
/// 判读（与 `[daemon_off]` 同范式）。
pub(crate) const AUTOSTART_NO_PROJECT: &str = "[no_project]";

/// 把 `AutostartError` 转成给用户看的中文文案。core 的错误文案是英文；需要
/// 用户做决定的三条（找不到 CLI、工作区是主目录 / 文件系统根）单独给出指引。
fn autostart_error(action: &str, error: dtcloud_code_core::autostart::AutostartError) -> String {
    use dtcloud_code_core::autostart::AutostartError as E;
    let detail = match error {
        E::NotFoundOnPath => "未在 PATH 中找到 dtcode CLI。请先安装 CLI，或在该 CLI 里执行 \
             `dtcode daemon autostart enable`"
            .to_string(),
        E::WorkspaceIsHome(_) | E::WorkspaceIsRoot(_) => {
            "不能以主目录或文件系统根作为 daemon 的工作区（它就是会话的沙箱根），\
             请打开一个具体的项目目录"
                .to_string()
        }
        other => other.to_string(),
    };
    format!("{action}失败: {detail}")
}

/// 读取 daemon 登录自启状态。以 OS 启动项为准——不读配置，两处状态会漂移。
#[tauri::command]
pub async fn get_daemon_autostart() -> Result<String, String> {
    tokio::task::spawn_blocking(|| {
        if !dtcloud_code_core::autostart::supported() {
            return Ok(AUTOSTART_UNSUPPORTED.to_string());
        }
        dtcloud_code_core::autostart::state().map(|state| state.as_str().to_string())
    })
    .await
    .map_err(|e| format!("读取登录自启状态失败: {e}"))?
    .map_err(|e| autostart_error("读取登录自启状态", e))
}

/// 开 / 关 daemon 登录自启。
///
/// daemon 是单工作区的——它的工作区就是它所服务会话的沙箱根——所以自启项必须
/// 钉住一个工作区：登记的是**桌面端当前打开的项目**（`project_path`）。登记的
/// 可执行文件是 **PATH 上的 `dtcode` CLI**（桌面应用自身不是 CLI）。只登记、
/// 不启动 daemon（不隐式拉起）。
#[tauri::command]
pub async fn set_daemon_autostart(
    enabled: bool,
    project_path: Option<String>,
) -> Result<(), String> {
    const ACTION: &str = "设置登录自启";
    tokio::task::spawn_blocking(move || {
        if !dtcloud_code_core::autostart::supported() {
            return Err(format!("{ACTION}失败: 当前平台不支持 daemon 登录自启"));
        }
        if !enabled {
            return dtcloud_code_core::autostart::disable().map_err(|e| autostart_error(ACTION, e));
        }
        let project = project_path
            .map(|path| path.trim().to_string())
            .filter(|path| !path.is_empty())
            .ok_or_else(|| {
                format!(
                    "{AUTOSTART_NO_PROJECT} {ACTION}失败: 需要先把 daemon 钉到一个工作区，请先打开项目"
                )
            })?;
        let workspace = dtcloud_code_core::autostart::daemon_workspace(std::path::Path::new(&project))
            .map_err(|e| autostart_error(ACTION, e))?;
        let path_env = std::env::var_os("PATH").unwrap_or_default();
        let command = dtcloud_code_core::autostart::AutostartCommand::daemon_from_path(
            &path_env,
            workspace,
        )
        .map_err(|e| autostart_error(ACTION, e))?;
        dtcloud_code_core::autostart::enable(&command).map_err(|e| autostart_error(ACTION, e))
    })
    .await
    .map_err(|e| format!("{ACTION}失败: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_error_keeps_machine_prefix_and_actionable_hints() {
        // [no_project] 前缀由 set_daemon_autostart 自己拼；这里钉住三类需要用户
        // 做决定的错误都带动作前缀与可操作指引。
        let missing_cli = autostart_error(
            "设置登录自启",
            dtcloud_code_core::autostart::AutostartError::NotFoundOnPath,
        );
        assert!(missing_cli.starts_with("设置登录自启失败: "));
        assert!(
            missing_cli.contains("dtcode daemon autostart enable"),
            "{missing_cli}"
        );

        let home = autostart_error(
            "设置登录自启",
            dtcloud_code_core::autostart::AutostartError::WorkspaceIsHome(
                std::path::PathBuf::from("/home/me"),
            ),
        );
        assert!(home.contains("请打开一个具体的项目目录"), "{home}");

        let other = autostart_error(
            "读取登录自启状态",
            dtcloud_code_core::autostart::AutostartError::UnsupportedPlatform,
        );
        assert!(other.contains("读取登录自启状态失败"), "{other}");
    }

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
        // 不变量：输出可解析回 daemon.mode == shared（toml_edit 对空文档
        // 建表的序列化形态不承诺表头文本，锚定语义而非字节）。
        let doc = out.parse::<toml_edit::DocumentMut>().expect("parse back");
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
    fn daemon_mode_failure_message_pins_machine_prefix() {
        // [daemon_mode_fail] 是前端机器判读契约（同 [daemon_off]/[plan_stale]）。
        let http = daemon_mode_failure_message("plan", Some(404), "session not found");
        assert!(http.starts_with("[daemon_mode_fail]"));
        assert!(http.contains("plan"));
        assert!(http.contains("HTTP 404"));
        assert!(http.contains("session not found"));
        let ipc = daemon_mode_failure_message("build", None, "pipe busy");
        assert!(ipc.starts_with("[daemon_mode_fail]"));
        assert!(ipc.contains("IPC 不可达"));
        // 空 detail 不留孤立的冒号。
        let bare = daemon_mode_failure_message("build", Some(500), "");
        assert!(bare.starts_with("[daemon_mode_fail]"));
        assert!(!bare.ends_with('：'));
    }

    #[test]
    fn parse_bg_command_matches_repl_subcommand_semantics() {
        use super::{parse_bg_command, BgAction};
        assert!(matches!(parse_bg_command("/bg"), BgAction::Help));
        assert!(matches!(parse_bg_command("/bg  "), BgAction::Help));
        assert!(matches!(parse_bg_command("/bg list"), BgAction::List));
        assert!(matches!(
            parse_bg_command("/bg cancel 3"),
            BgAction::Cancel(3)
        ));
        assert!(matches!(parse_bg_command("/bg drop 7"), BgAction::Drop(7)));
        // 非法子命令参数 → 用法说明（与 REPL 的用法回显一致）。
        assert!(matches!(parse_bg_command("/bg cancel x"), BgAction::Help));
        assert!(matches!(parse_bg_command("/bg drop"), BgAction::Help));
        // 其余整体作为 prompt（与 REPL 相同：不做关键词猜测）。
        match parse_bg_command("/bg 跑一遍测试并汇总") {
            BgAction::Spawn(p) => assert_eq!(p, "跑一遍测试并汇总"),
            other => panic!("应为 Spawn，实际 {other:?}"),
        }
        match parse_bg_command("/bg listxx") {
            BgAction::Spawn(p) => assert_eq!(p, "listxx"),
            other => panic!("listxx 不是子命令，应为 Spawn，实际 {other:?}"),
        }
        // prompt 保留完整 rest（含类似子命令的前缀词）。
        match parse_bg_command("/bg list extra") {
            BgAction::Spawn(p) => assert_eq!(p, "list extra"),
            other => panic!("应为 Spawn，实际 {other:?}"),
        }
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
