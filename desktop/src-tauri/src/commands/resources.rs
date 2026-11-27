//! 资源面板的数据源（平台矩阵缺口 G2；batch7 RFC §D6-4「资源占用透明」）。
//!
//! 共享连接模式下看的是 **daemon 进程**（经 IPC：`/daemon/status` 的 `resources`
//! 块 + `/api/admin/stats` 的会话池），本进程模式下看桌面应用自己。daemon 未
//! 运行时如实上报 `running: false`——不隐式拉起（D6-1）。

use crate::commands::state::AppState;
use dtcloud_code_core::daemon_client::AttachClient;
use tauri::State;

/// 把 daemon 的两个端点拼成面板要的快照。纯函数：IPC 的取数留在 handler 里。
pub(crate) fn daemon_snapshot(
    status: &serde_json::Value,
    sessions: Option<serde_json::Value>,
) -> serde_json::Value {
    serde_json::json!({
        "source": "daemon",
        "running": true,
        "pid": status.get("pid"),
        "uptime_secs": status.get("uptime_secs"),
        "draining": status.get("draining"),
        // 旧版 daemon 没有 resources 块：保持 null，面板各项显示为「—」而不是 0。
        "resources": status.get("resources"),
        "sessions": sessions,
    })
}

/// 资源面板的一次快照：`source` 是 `app`（本进程模式，看桌面应用自己）或
/// `daemon`（共享模式，看 daemon）；后者在 daemon 未运行时 `running: false`。
#[tauri::command]
pub async fn resource_stats(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    if crate::commands::daemon::is_shared_mode().await {
        let client = AttachClient;
        if !client.daemon_running().await {
            return Ok(serde_json::json!({ "source": "daemon", "running": false }));
        }
        let (code, status) = client
            .request_json("GET", "/daemon/status", None)
            .await
            .map_err(|e| format!("[daemon_off] {e}"))?;
        if code != 200 {
            return Err(format!("daemon status 查询失败 ({code})"));
        }
        // 会话池是次要信息：拿不到不拖垮整个面板（只是不显示那一行）。
        let sessions = match client.request_json("GET", "/api/admin/stats", None).await {
            Ok((200, stats)) => stats.get("sessions").cloned(),
            _ => None,
        };
        return Ok(daemon_snapshot(&status, sessions));
    }

    // 采样是同步的系统调用（psapi / /proc）：放 spawn_blocking。
    let resources = tokio::task::spawn_blocking(dtcloud_code_core::process_stats::sample)
        .await
        .map_err(|e| format!("资源采样任务失败: {e}"))?;
    Ok(serde_json::json!({
        "source": "app",
        "running": true,
        "pid": std::process::id(),
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "draining": null,
        "resources": resources,
        "sessions": null,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_snapshot_passes_resources_through_and_tolerates_an_old_daemon() {
        let status = serde_json::json!({
            "pid": 777,
            "uptime_secs": 90,
            "draining": false,
            "resources": { "rss_bytes": 1, "cpu_secs": 0.5, "cpu_cores": 8 },
        });
        let snapshot = daemon_snapshot(&status, Some(serde_json::json!({ "total": 3, "max": 32 })));
        assert_eq!(snapshot["source"], "daemon");
        assert_eq!(snapshot["running"], true);
        assert_eq!(snapshot["pid"], 777);
        assert_eq!(snapshot["uptime_secs"], 90);
        assert_eq!(snapshot["draining"], false);
        assert_eq!(snapshot["resources"]["rss_bytes"], 1);
        assert_eq!(snapshot["sessions"]["total"], 3);

        // 旧版 daemon：没有 resources 块 → null（面板显示「—」），其余照常。
        let old = daemon_snapshot(&serde_json::json!({ "pid": 1 }), None);
        assert!(old["resources"].is_null());
        assert!(old["sessions"].is_null());
        assert_eq!(old["pid"], 1);
    }
}
