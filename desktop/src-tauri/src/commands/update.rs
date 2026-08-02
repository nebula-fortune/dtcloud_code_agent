//! 桌面应用自更新命令（封装 `tauri-plugin-updater`）。
//!
//! 跨平台覆盖：Linux / Windows / macOS 均通过 Tauri 官方 updater 插件实现。
//! 移动端（Android / iOS）走应用商店更新通道，整个模块 `#[cfg(desktop)]` 关闭。

use serde::Serialize;
use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

/// 自更新检查结果（前端可序列化的扁平结构）。
#[derive(Serialize, Clone)]
pub struct UpdateInfoPayload {
    /// 当前应用版本（来自 tauri.conf.json / Cargo.toml）
    pub current_version: String,
    /// 是否发现新版本
    pub available: bool,
    /// 新版本号（available=false 时为空字符串）
    pub version: String,
    /// 发布日期 ISO 8601（available=false 时为空字符串）
    pub date: String,
    /// 更新说明（Markdown）
    pub body: String,
    /// 平台信息，便于诊断
    pub target: String,
}

/// 主动检查更新。
///
/// 返回当前版本与远端可用版本；调用方根据 `available` 决定是否提示用户。
/// 网络/解析/签名失败一律降级为 Ok(current_version, available=false) —
/// 检查更新的语义是「查询」，不应升级为错误阻塞前端。
#[tauri::command]
#[cfg(desktop)]
pub async fn manual_check_update(app: AppHandle) -> Result<UpdateInfoPayload, String> {
    let current_version = app.package_info().version.to_string();
    let target = format!(
        "{}-{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );

    // 调用官方 updater check；任何错误一律视为「无可用更新」返回。
    let result = match app.updater() {
        Ok(u) => u.check().await,
        Err(e) => Err(e),
    };
    match result {
        Ok(Some(update)) => Ok(UpdateInfoPayload {
            current_version,
            available: true,
            version: update.version.clone(),
            // tauri-plugin-updater 2.10 中 update.date 是 Option<time::OffsetDateTime>
            // （用于解析 Tauri update.json 的 ISO 8601 时间戳）；前端只关心字符串，
            // 失败时降级为空字符串而不是抛错。
            date: update
                .date
                .as_ref()
                .map(|d| d.to_string())
                .unwrap_or_default(),
            body: update.body.clone().unwrap_or_default(),
            target,
        }),
        Ok(None) => Ok(UpdateInfoPayload {
            current_version,
            available: false,
            version: String::new(),
            date: String::new(),
            body: String::new(),
            target,
        }),
        Err(e) => {
            // 网络失败 / 解析失败 / 签名失败 — 不抛，避免阻塞前端
            eprintln!("⚠ [updater] manual_check_update 失败（按无可用更新处理）: {e}");
            Ok(UpdateInfoPayload {
                current_version,
                available: false,
                version: String::new(),
                date: String::new(),
                body: String::new(),
                target,
            })
        }
    }
}

/// 主动触发下载并安装更新。
///
/// 安装成功后调用方（前端）应再调 `relaunch()` 重启应用；
/// 这里只负责把更新安装到 bundle 目录，relaunch 由前端决定时机
/// （避免在用户未确认时强制重启）。
#[tauri::command]
#[cfg(desktop)]
pub async fn manual_apply_update(app: AppHandle) -> Result<String, String> {
    let updater = app.updater().map_err(|e| format!("获取 updater 失败: {e}"))?;
    let update = updater
        .check()
        .await
        .map_err(|e| format!("检查更新失败: {e}"))?
        .ok_or_else(|| "当前已是最新版本，无需更新".to_string())?;
    let target_version = update.version.clone();
    // tauri-plugin-updater 2.10 的 download_and_install 签名：
    //   pub async fn download_and_install<C, D>(
    //       &self,
    //       on_chunk: C,         // FnMut(usize, Option<u64>)  // (已下载字节, 总字节)
    //       on_download_finished: D,  // FnOnce()
    //   ) -> Result<()>
    // 进度事件由前端 @tauri-apps/plugin-updater 监听；这里给个 no-op 即可。
    update
        .download_and_install(
            |_downloaded, _total| {
                // 兜底日志；生产 release 进 stderr，debug 模式可在终端观察。
            },
            || {
                // 下载完成回调：此处无需额外动作，install 紧随其后。
            },
        )
        .await
        .map_err(|e| format!("下载/安装更新失败: {e}"))?;
    Ok(target_version)
}

/// 移动端占位命令（不编译 updater，避免破坏 `generate_handler!`）。
#[cfg(not(desktop))]
#[tauri::command]
pub async fn manual_check_update() -> Result<UpdateInfoPayload, String> {
    Err("当前平台不支持自更新（应用商店通道）".to_string())
}

/// 移动端占位命令。
#[cfg(not(desktop))]
#[tauri::command]
pub async fn manual_apply_update() -> Result<String, String> {
    Err("当前平台不支持自更新（应用商店通道）".to_string())
}
