//! `/daemon/automation/*` 端点与 daemon 侧执行器（Batch 7.2 M2，RFC
//! batch7_rfc_daemon_automations.md §D4/§D5）。
//!
//! 权限模型（§D4，对标 OpenHands view/manage 分离）：
//! - 端点分两面挂载（见 `daemon::start`）：IPC 面（named pipe/UDS，DACL 仅
//!   当前用户）直通——CLI/TUI 薄客户端无需凭据；TCP 面（`--http` loopback）
//!   叠加 `webui::require_session`——本地任意进程都能连 loopback TCP，
//!   automation 管理（可触发任意 prompt 的无人值守执行）不能裸露。
//! - automation 运行期绑定 mode preset，缺省 `plan`（RFC 的 restricted 缺省
//!   落在现有最严格 posture：只读 + ask 即拒）；gate 无交互 approver，ask
//!   类请求 fail-closed 并计数，写进 run log（`denied_count`），不弹交互。

use dtcloud_code_core::automation::{
    AutomationExecutor, RunOutcome, RunStatus, SchedulerControl, SchedulerEndpoints,
};
use dtcloud_code_core::automation_store::{
    new_id, now_iso, Automation, AutomationRun, AutomationStore, MissedPolicy, SessionPolicy,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

type ApiError = (axum::http::StatusCode, axum::Json<serde_json::Value>);

/// automation 子系统的运行态：store 句柄 + 调度器控制面。
/// 挂在 `/daemon/automation/*` 路由的 Extension 上。
pub(crate) struct AutomationState {
    pub repo: Arc<AutomationStore>,
    pub control: SchedulerControl,
}

/// daemon start 装配：打开 automations.db，返回运行态与调度器消费端。
/// 打开失败由调用方降级处理（daemon 继续跑、automation 面不挂载、错误可诊断）。
pub(crate) async fn open_store() -> Result<(Arc<AutomationState>, SchedulerEndpoints), String> {
    let (control, endpoints) = SchedulerControl::new();
    let repo = tokio::task::spawn_blocking(dtcloud_code_core::automation_store::open_default)
        .await
        .map_err(|e| format!("automation store task failed: {e}"))?
        .map_err(|e| format!("failed to open automations.db: {e}"))?;
    Ok((
        Arc::new(AutomationState {
            repo: Arc::new(repo),
            control,
        }),
        endpoints,
    ))
}

/// 挂载 automation 端点。`tcp_face` 决定是否叠加 session 鉴权
/// （TCP 面 = true，IPC 面 = false——见模块注释的权限模型）。
pub(crate) fn automation_routes(st: Arc<AutomationState>, tcp_face: bool) -> axum::Router {
    let router = axum::Router::new()
        .route(
            "/daemon/automation",
            axum::routing::get(list_automations_handler).post(create_automation_handler),
        )
        .route(
            "/daemon/automation/{id}",
            axum::routing::patch(patch_automation_handler).delete(delete_automation_handler),
        )
        .route(
            "/daemon/automation/{id}/runs",
            axum::routing::get(list_runs_handler),
        )
        .layer(axum::Extension(st));
    if tcp_face {
        router.layer(axum::middleware::from_fn(crate::webui::require_session))
    } else {
        router
    }
}

fn bad_request(msg: impl Into<String>) -> ApiError {
    (
        axum::http::StatusCode::BAD_REQUEST,
        axum::Json(serde_json::json!({ "error": msg.into() })),
    )
}

fn internal_error(op: &'static str, e: impl std::fmt::Display) -> ApiError {
    tracing::error!(op = %op, error = %e, "automation store op failed");
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        axum::Json(serde_json::json!({ "error": format!("automation {op} failed") })),
    )
}

fn join_error(op: &'static str, e: impl std::fmt::Display) -> ApiError {
    tracing::error!(op = %op, error = %e, "automation blocking task failed");
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        axum::Json(serde_json::json!({ "error": format!("automation {op} task failed") })),
    )
}

/// 创建/更新的请求体。所有字段可选（PATCH 语义）；缺省值落在 restricted
/// posture（mode_preset=plan、missed_policy=run_once、session_policy=shared）。
#[derive(Debug, serde::Deserialize)]
struct AutomationBody {
    name: Option<String>,
    cron: Option<String>,
    prompt: Option<String>,
    enabled: Option<bool>,
    session_policy: Option<String>,
    mode_preset: Option<String>,
    missed_policy: Option<String>,
}

/// 把请求体合并进 `existing`（创建时为缺省骨架）。cron 变化即重算
/// `next_run_at`（启动扫描与调度唤醒依据）。校验失败返回 400 带诊断。
fn apply_body(body: &AutomationBody, existing: &mut Automation) -> Result<(), ApiError> {
    if let Some(name) = &body.name {
        let name = name.trim();
        if name.is_empty() {
            return Err(bad_request("name must not be empty"));
        }
        existing.name = name.to_string();
    }
    if let Some(prompt) = &body.prompt {
        if prompt.trim().is_empty() {
            return Err(bad_request("prompt must not be empty"));
        }
        existing.prompt = prompt.clone();
    }
    if let Some(raw) = &body.session_policy {
        let policy = SessionPolicy::parse(raw).ok_or_else(|| {
            bad_request(format!(
                "unknown session_policy '{raw}' (expected one of: shared, fresh)"
            ))
        })?;
        existing.session_policy = policy;
    }
    if let Some(raw) = &body.mode_preset {
        let raw = raw.trim();
        if raw.is_empty() {
            // 空 = 回落缺省 restricted posture（plan）。
            existing.mode_preset = "plan".to_string();
        } else if dtcloud_code_permission::ModePreset::by_name(raw).is_none() {
            let known = dtcloud_code_permission::ModePreset::all()
                .iter()
                .map(|p| p.name)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(bad_request(format!(
                "unknown mode_preset '{raw}' (expected one of: {known})"
            )));
        } else {
            existing.mode_preset = raw.to_string();
        }
    }
    if let Some(raw) = &body.missed_policy {
        let policy = MissedPolicy::parse(raw).ok_or_else(|| {
            bad_request(format!(
                "unknown missed_policy '{raw}' (expected run_once | skip | catchup)"
            ))
        })?;
        existing.missed_policy = policy;
    }
    if let Some(enabled) = body.enabled {
        existing.enabled = enabled;
    }
    // cron 最后处理：变化则重算 next_run_at。
    if let Some(raw) = &body.cron {
        let raw = raw.trim();
        let next = dtcloud_code_core::automation::compute_next_run_at(raw, chrono::Utc::now())
            .map_err(bad_request)?;
        existing.cron = raw.to_string();
        existing.next_run_at = next;
    }
    Ok(())
}

async fn list_automations_handler(
    axum::Extension(st): axum::Extension<Arc<AutomationState>>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let repo = Arc::clone(&st.repo);
    let items = tokio::task::spawn_blocking(move || repo.list_automations())
        .await
        .map_err(|e| join_error("list", e))?
        .map_err(|e| internal_error("list", e))?;
    Ok(axum::Json(serde_json::json!({ "automations": items })))
}

async fn create_automation_handler(
    axum::Extension(st): axum::Extension<Arc<AutomationState>>,
    axum::Json(body): axum::Json<AutomationBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let mut automation = Automation {
        id: new_id(),
        name: String::new(),
        cron: String::new(),
        prompt: String::new(),
        session_policy: SessionPolicy::default(),
        mode_preset: "plan".to_string(),
        enabled: body.enabled.unwrap_or(true),
        created_at: now_iso(),
        last_fired_at: None,
        next_run_at: None,
        missed_policy: MissedPolicy::default(),
    };
    apply_body(&body, &mut automation)?;
    if automation.name.is_empty() {
        return Err(bad_request("name is required"));
    }
    if automation.prompt.is_empty() {
        return Err(bad_request("prompt is required"));
    }
    if automation.cron.is_empty() {
        return Err(bad_request("cron is required"));
    }
    let repo = Arc::clone(&st.repo);
    let a = automation.clone();
    tokio::task::spawn_blocking(move || repo.upsert_automation(&a))
        .await
        .map_err(|e| join_error("create", e))?
        .map_err(|e| internal_error("create", e))?;
    st.control.notify_reload();
    Ok(axum::Json(serde_json::json!({ "automation": automation })))
}

/// 把调用方输入的 id（完整 UUID 或唯一前缀）解析为库内完整 id。
/// 唯一前缀是 TUI/CLI 的正常操作形态（列表展示截断 id）；歧义前缀 409，
/// 未命中 404。
async fn resolve_id(st: &AutomationState, input: &str) -> Result<String, ApiError> {
    let repo = Arc::clone(&st.repo);
    let input_owned = input.to_string();
    match tokio::task::spawn_blocking(move || repo.resolve_automation_id(&input_owned))
        .await
        .map_err(|e| join_error("resolve", e))?
        .map_err(|e| internal_error("resolve", e))?
    {
        Some((id, false)) => Ok(id),
        Some((_, true)) => Err((
            axum::http::StatusCode::CONFLICT,
            axum::Json(serde_json::json!({
                "error": format!("id prefix '{input}' matches multiple automations; use a longer prefix or the full id")
            })),
        )),
        None => Err((
            axum::http::StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "error": format!("automation '{input}' not found") })),
        )),
    }
}

async fn patch_automation_handler(
    axum::Extension(st): axum::Extension<Arc<AutomationState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(body): axum::Json<AutomationBody>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let resolved = resolve_id(&st, &id).await?;
    let repo = Arc::clone(&st.repo);
    let lookup = resolved.clone();
    let existing = tokio::task::spawn_blocking(move || repo.get_automation(&lookup))
        .await
        .map_err(|e| join_error("get", e))?
        .map_err(|e| internal_error("get", e))?
        .ok_or_else(|| {
            (
                axum::http::StatusCode::NOT_FOUND,
                axum::Json(serde_json::json!({ "error": format!("automation '{id}' not found") })),
            )
        })?;
    let mut updated = existing;
    let cron_changed = body.cron.as_deref().map(str::trim) != Some(updated.cron.as_str());
    let enabling = body.enabled == Some(true) && !updated.enabled;
    apply_body(&body, &mut updated)?;
    // 启用而 cron 未变时，若指针停在过去的陈旧位置则重算，避免一启用就被
    // 启动扫描按 missed 策略处置（cron 变化的重算已在 apply_body 内完成）。
    if enabling && !cron_changed && updated.enabled {
        let stale = updated
            .next_run_at
            .as_deref()
            .map(|t| t <= now_iso().as_str())
            .unwrap_or(true);
        if stale {
            let next = dtcloud_code_core::automation::compute_next_run_at(
                &updated.cron,
                chrono::Utc::now(),
            )
            .map_err(bad_request)?;
            updated.next_run_at = next;
        }
    }
    let repo = Arc::clone(&st.repo);
    let a = updated.clone();
    tokio::task::spawn_blocking(move || repo.upsert_automation(&a))
        .await
        .map_err(|e| join_error("patch", e))?
        .map_err(|e| internal_error("patch", e))?;
    st.control.notify_reload();
    Ok(axum::Json(serde_json::json!({ "automation": updated })))
}

async fn delete_automation_handler(
    axum::Extension(st): axum::Extension<Arc<AutomationState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let resolved = resolve_id(&st, &id).await?;
    let repo = Arc::clone(&st.repo);
    let lookup = resolved.clone();
    let deleted = tokio::task::spawn_blocking(move || repo.delete_automation(&lookup))
        .await
        .map_err(|e| join_error("delete", e))?
        .map_err(|e| internal_error("delete", e))?;
    if !deleted {
        return Err((
            axum::http::StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "error": format!("automation '{id}' not found") })),
        ));
    }
    st.control.notify_reload();
    // run 历史保留（审计轨迹），仅删除定义。
    Ok(axum::Json(serde_json::json!({ "deleted": true, "id": id })))
}

async fn list_runs_handler(
    axum::Extension(st): axum::Extension<Arc<AutomationState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let limit = query
        .as_deref()
        .and_then(|q| {
            q.split('&').find_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                (k == "limit").then(|| v.parse::<u32>().ok())?
            })
        })
        .unwrap_or(50)
        .clamp(1, 200);
    let resolved = resolve_id(&st, &id).await?;
    let repo = Arc::clone(&st.repo);
    let runs = tokio::task::spawn_blocking(move || repo.list_runs(&resolved, limit))
        .await
        .map_err(|e| join_error("runs", e))?
        .map_err(|e| internal_error("runs", e))?;
    Ok(axum::Json(serde_json::json!({ "runs": runs })))
}

// ── daemon 侧执行器 ─────────────────────────────────────────────

/// 统计 gate 拒绝次数的包装层：ask 类请求在无交互 approver 下 fail-closed
/// （builders::build_permission_gate 的非 yolo 路径），这里把每次 Err 计数，
/// 收尾写进 run log（denied_count）。
struct DenialCountingGate {
    inner: Arc<dyn dtcloud_code_core::agent::PermissionGate>,
    denied: Arc<AtomicU64>,
}

/// 注：core 的 PermissionGate 是 `#[async_trait]` 脱糖声明，实现侧必须同用
/// async_trait 宏展开，否则 check 的生命周期签名不匹配（E0195）。
#[async_trait::async_trait]
impl dtcloud_code_core::agent::PermissionGate for DenialCountingGate {
    async fn check(
        &self,
        tool_name: &str,
        read_only: bool,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        match self.inner.check(tool_name, read_only, args).await {
            Ok(()) => Ok(()),
            Err(reason) => {
                self.denied.fetch_add(1, Ordering::SeqCst);
                Err(reason)
            }
        }
    }
}

/// daemon 内的 automation 执行：与 chat 同一条 SessionManager 路径构造
/// automation 专属会话，绑定 mode preset（缺省 restricted posture），
/// 无人值守运行——gate 无交互 approver，ask 即拒。
pub(crate) struct DaemonAutomationExecutor {
    pub manager: Arc<dtcloud_code_core::session_manager::SessionManager>,
    pub config: Arc<dtcloud_code_config::Config>,
}

#[async_trait::async_trait]
impl AutomationExecutor for DaemonAutomationExecutor {
    async fn execute(
        &self,
        automation: &Automation,
        run: &AutomationRun,
        cancel: CancellationToken,
    ) -> RunOutcome {
        let session_id = match automation.session_policy {
            SessionPolicy::Shared => format!("automation-{}", automation.id),
            SessionPolicy::Fresh => format!("automation-{}-{}", automation.id, run.id),
        };
        let agent = match self.manager.get_or_create(&session_id).await {
            Ok(agent) => agent,
            Err(e) => {
                return RunOutcome {
                    status: RunStatus::Failed,
                    session_id: Some(session_id),
                    error: Some(format!("session acquire failed: {e}")),
                    denied_count: 0,
                };
            }
        };
        // 缺省 restricted posture：mode_preset 非法/为空一律回落 plan
        // （只读 + ask 即拒）——不因存量脏数据放大无人值守权限。plan 是
        // 静态内置 preset，双保险仍落空时按 failed 记录而非 panic。
        let preset = match dtcloud_code_permission::ModePreset::by_name(&automation.mode_preset)
            .or_else(|| dtcloud_code_permission::ModePreset::by_name("plan"))
        {
            Some(preset) => preset,
            None => {
                return RunOutcome {
                    status: RunStatus::Failed,
                    session_id: Some(session_id),
                    error: Some(format!(
                        "unknown mode_preset '{}' and fallback 'plan' unavailable",
                        automation.mode_preset
                    )),
                    denied_count: 0,
                };
            }
        };
        let denied = Arc::new(AtomicU64::new(0));
        let mut agent = agent.lock().await;
        if let Some(gate) =
            super::build_permission_gate(&self.config, false, preset.approval, preset.sandbox)
        {
            agent.set_permission_gate(Some(Arc::new(DenialCountingGate {
                inner: gate,
                denied: Arc::clone(&denied),
            })));
        }
        agent.set_sandbox(super::build_sandbox(&self.config, preset.sandbox));
        agent.set_network_sandbox(super::build_network_sandbox(&self.config, preset.sandbox));
        let outcome = tokio::select! {
            result = agent.run(&automation.prompt) => match result {
                Ok(_) => RunOutcome {
                    status: RunStatus::Done,
                    session_id: Some(session_id),
                    error: None,
                    denied_count: denied.load(Ordering::SeqCst),
                },
                Err(e) => RunOutcome {
                    status: RunStatus::Failed,
                    session_id: Some(session_id),
                    error: Some(format!("agent run failed: {e}")),
                    denied_count: denied.load(Ordering::SeqCst),
                },
            },
            _ = cancel.cancelled() => RunOutcome {
                status: RunStatus::Interrupted,
                session_id: Some(session_id),
                error: Some("cancelled before completion".to_string()),
                denied_count: denied.load(Ordering::SeqCst),
            },
        };
        if outcome.denied_count > 0 {
            tracing::warn!(
                automation = %automation.id,
                run = %run.id,
                denied = outcome.denied_count,
                "automation run had auto-denied (ask) permission requests; unattended mode"
            );
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use dtcloud_code_core::automation_store::open_at;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn test_state() -> (tempfile::TempDir, Arc<AutomationState>) {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("automations.db");
        let repo = Arc::new(open_at(&path).expect("store"));
        let (control, _endpoints) = SchedulerControl::new();
        let st = Arc::new(AutomationState { repo, control });
        (dir, st)
    }

    fn automation_app(st: Arc<AutomationState>) -> axum::Router {
        automation_routes(st, false)
    }

    async fn send(
        app: axum::Router,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> (axum::http::StatusCode, serde_json::Value) {
        let builder = axum::http::Request::builder().method(method).uri(uri);
        let req = match body {
            Some(b) => builder
                .header("content-type", "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let res = app.oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = BodyExt::collect(res.into_body()).await.unwrap().to_bytes();
        let v = if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
        };
        (status, v)
    }

    const VALID_BODY: &str = r#"{
        "name": "nightly-report",
        "cron": "0 3 * * *",
        "prompt": "汇总昨日进展",
        "missed_policy": "run_once"
    }"#;

    #[tokio::test]
    async fn create_list_patch_delete_roundtrip() {
        let (_dir, st) = test_state().await;
        let app = automation_app(st);

        // 创建（5 字段 cron 归一化 + next_run_at 自动计算）。
        let (code, v) = send(
            app.clone(),
            "POST",
            "/daemon/automation",
            Some(serde_json::from_str(VALID_BODY).unwrap()),
        )
        .await;
        assert_eq!(code, 200, "create 应成功: {v}");
        let created = &v["automation"];
        assert_eq!(created["name"], "nightly-report");
        assert_eq!(created["mode_preset"], "plan", "缺省 restricted posture");
        assert_eq!(created["missed_policy"], "run_once");
        assert!(
            created["next_run_at"].as_str().is_some(),
            "next_run_at 已计算"
        );
        let id = created["id"].as_str().unwrap().to_string();

        // 列表。
        let (code, v) = send(app.clone(), "GET", "/daemon/automation", None).await;
        assert_eq!(code, 200);
        assert_eq!(v["automations"].as_array().unwrap().len(), 1);

        // PATCH：禁用 + 改名。
        let (code, v) = send(
            app.clone(),
            "PATCH",
            &format!("/daemon/automation/{id}"),
            Some(serde_json::json!({ "enabled": false, "name": "renamed" })),
        )
        .await;
        assert_eq!(code, 200, "patch 应成功: {v}");
        assert_eq!(v["automation"]["enabled"], false);
        assert_eq!(v["automation"]["name"], "renamed");

        // runs（空）。
        let (code, v) = send(
            app.clone(),
            "GET",
            &format!("/daemon/automation/{id}/runs"),
            None,
        )
        .await;
        assert_eq!(code, 200);
        assert_eq!(v["runs"].as_array().unwrap().len(), 0);

        // 删除 + 404 复删。
        let (code, _) = send(
            app.clone(),
            "DELETE",
            &format!("/daemon/automation/{id}"),
            None,
        )
        .await;
        assert_eq!(code, 200);
        let (code, v) = send(app, "DELETE", &format!("/daemon/automation/{id}"), None).await;
        assert_eq!(code, 404, "复删应 404: {v}");
    }

    #[tokio::test]
    async fn invalid_payloads_are_rejected_with_diagnostics() {
        let (_dir, st) = test_state().await;
        let app = automation_app(st);

        for (body, expect) in [
            (
                serde_json::json!({ "name": "x", "prompt": "p", "cron": "bogus" }),
                "invalid cron",
            ),
            (
                serde_json::json!({ "name": "x", "prompt": "p", "cron": "0 3 * * *", "mode_preset": "nonsense" }),
                "unknown mode_preset",
            ),
            (
                serde_json::json!({ "name": "x", "prompt": "p", "cron": "0 3 * * *", "missed_policy": "yolo" }),
                "unknown missed_policy",
            ),
            (
                serde_json::json!({ "name": "", "prompt": "p", "cron": "0 3 * * *" }),
                "name must not be empty",
            ),
            (
                serde_json::json!({ "name": "x", "cron": "0 3 * * *" }),
                "prompt is required",
            ),
        ] {
            let (code, v) = send(app.clone(), "POST", "/daemon/automation", Some(body)).await;
            assert_eq!(code, 400, "应 400: {v}");
            let err = v["error"].as_str().unwrap_or_default();
            assert!(err.contains(expect), "错误应含 '{expect}': {err}");
        }
    }

    #[tokio::test]
    async fn missing_automation_returns_404() {
        let (_dir, st) = test_state().await;
        let app = automation_app(st);
        let (code, _) = send(
            app.clone(),
            "PATCH",
            "/daemon/automation/nope",
            Some(serde_json::json!({ "enabled": true })),
        )
        .await;
        assert_eq!(code, 404);
        let (code, _) = send(app.clone(), "GET", "/daemon/automation/nope/runs", None).await;
        assert_eq!(code, 404, "未知 id 的 runs 统一 404（前缀解析收口）");
        let (code, _) = send(app, "DELETE", "/daemon/automation/nope", None).await;
        assert_eq!(code, 404);
    }

    /// 评审 2.2：TUI/CLI 列表展示截断 id，前缀唯一时必须可操作（否则 4/5
    /// 子命令不可用）；歧义前缀 409，未命中 404。
    #[tokio::test]
    async fn id_prefix_resolution_unique_ambiguous_missing() {
        let (_dir, st) = test_state().await;
        let app = automation_app(Arc::clone(&st));
        let (code, v) = send(
            app.clone(),
            "POST",
            "/daemon/automation",
            Some(serde_json::from_str(VALID_BODY).unwrap()),
        )
        .await;
        assert_eq!(code, 200, "create 应成功: {v}");
        let full_id = v["automation"]["id"].as_str().unwrap().to_string();
        let prefix: String = full_id.chars().take(8).collect();

        // 唯一前缀：PATCH / runs 均可操作。
        let (code, v) = send(
            app.clone(),
            "PATCH",
            &format!("/daemon/automation/{prefix}"),
            Some(serde_json::json!({ "name": "by-prefix" })),
        )
        .await;
        assert_eq!(code, 200, "唯一前缀应可操作: {v}");
        assert_eq!(v["automation"]["id"], full_id.as_str(), "返回完整 id");
        let (code, v) = send(
            app.clone(),
            "GET",
            &format!("/daemon/automation/{prefix}/runs"),
            None,
        )
        .await;
        assert_eq!(code, 200, "runs 也接受前缀: {v}");

        // 歧义前缀：再造一条同前缀 id 的 automation → 409。
        let repo = Arc::clone(&st.repo);
        let mut a2 = Automation {
            id: format!("{prefix}9999"),
            name: "same-prefix".to_string(),
            cron: "0 3 * * *".to_string(),
            prompt: "p".to_string(),
            session_policy: SessionPolicy::default(),
            mode_preset: "plan".to_string(),
            enabled: true,
            created_at: now_iso(),
            last_fired_at: None,
            next_run_at: None,
            missed_policy: MissedPolicy::default(),
        };
        a2.name = "same-prefix".to_string();
        tokio::task::spawn_blocking(move || repo.upsert_automation(&a2))
            .await
            .unwrap()
            .unwrap();
        let (code, v) = send(
            app.clone(),
            "PATCH",
            &format!("/daemon/automation/{prefix}"),
            Some(serde_json::json!({ "name": "ambiguous" })),
        )
        .await;
        assert_eq!(code, 409, "歧义前缀应 409: {v}");

        // 用更长前缀消歧后可操作。
        let longer: String = full_id.chars().take(10).collect();
        let (code, _) = send(app, "DELETE", &format!("/daemon/automation/{longer}"), None).await;
        assert_eq!(code, 200, "更长前缀可消歧删除");
    }

    /// TCP 面必须持 session 才能管理 automation（本地任意进程可连 loopback
    /// TCP——裸露的管理端点等于无人值守执行权外泄）。
    #[tokio::test]
    async fn tcp_face_requires_session() {
        let (_dir, st) = test_state().await;
        let app = automation_routes(st, true);
        let (code, v) = send(app, "GET", "/daemon/automation", None).await;
        assert_eq!(code, 401, "无 session 应 401: {v}");
    }
}
