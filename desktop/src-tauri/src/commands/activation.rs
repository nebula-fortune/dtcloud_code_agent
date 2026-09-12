//! 公众号激活 Tauri 命令：透传调 core 激活客户端（网关契约与 serve 端
//! `/api/gateway/*` 一致，见 `crates/core/src/activation.rs` 模块文档）。
//! device-id 文件首读会生成并落盘（同步 fs），放 spawn_blocking 遵循
//! async 路径不做阻塞 IO 的约定。

use dtcloud_code_core::activation as core_activation;

/// 网关基地址（config `free_gateway_url` 经三级解析：env > config > 默认）。
fn gateway_base() -> Result<String, String> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    Ok(dtcloud_code_config::free_gateway_base_url(Some(
        &config.free_gateway_url,
    )))
}

async fn require_device_id() -> Result<String, String> {
    tokio::task::spawn_blocking(dtcloud_code_config::device_id)
        .await
        .map_err(|e| format!("设备 ID 任务异常：{e}"))?
        .ok_or_else(|| "无法获取设备 ID（~/.dtcloud-code/device-id 读写失败）".to_string())
}

/// 公众号带参二维码（scene = 本机 device_id）：SVG 供前端 data URL 内联。
#[tauri::command]
pub async fn fetch_gateway_qrcode() -> Result<GatewayQrDto, String> {
    let device_id = require_device_id().await?;
    let base = gateway_base()?;
    let qr = core_activation::fetch_qrcode(&base, &device_id)
        .await
        .map_err(|e| format!("获取公众号二维码失败：{e}"))?;
    let qr_svg =
        core_activation::render_qr_svg(&qr.url).map_err(|e| format!("二维码渲染失败：{e}"))?;
    Ok(GatewayQrDto {
        qr_svg,
        url: qr.url,
    })
}

/// 本机设备激活状态与今日额度（前端 3s 轮询）。
#[tauri::command]
pub async fn fetch_gateway_activation() -> Result<core_activation::GatewayActivation, String> {
    let device_id = require_device_id().await?;
    let base = gateway_base()?;
    core_activation::fetch_activation(&base, &device_id)
        .await
        .map_err(|e| format!("查询激活状态失败：{e}"))
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct GatewayQrDto {
    pub qr_svg: String,
    pub url: String,
}
