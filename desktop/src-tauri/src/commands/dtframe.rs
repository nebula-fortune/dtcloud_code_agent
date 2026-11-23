//! dt_frame 专属命令：侧栏面板用的工作区检测、业务模块列表与骨架生成。
//!
//! 逻辑都在 `dtcloud_code_core::dtframe`，这里只做 Tauri 适配（阻塞线程 + 字符串错误），
//! 不再复制一份骨架生成器。

use dtcloud_code_core::dtframe::{
    current_workspace, detect_dtframe, generate, list_business_modules, toolchain_status,
    BusinessModule, ScaffoldSpec,
};
use dtcloud_code_core::util::normalize_display_path;
use serde::Serialize;

/// 面板顶栏要的环境信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DtframeEnvironment {
    /// 当前项目是否在 dt_frame 工作区内。
    pub in_workspace: bool,
    /// 是否为工作区检出：只有检出内才能在 crates/dtadmin 里新增业务模块。
    pub is_checkout: bool,
    /// 工作区根（展示用，已去掉 Windows verbatim 前缀）。
    pub workspace: Option<String>,
    pub version: Option<String>,
    pub cargo: Option<String>,
    pub rustc: Option<String>,
    /// 上游参考源码是否已克隆到 `~/.dtcloud-code/dtframe/`。
    pub reference_installed: bool,
}

fn require_workspace() -> Result<dtcloud_code_core::dtframe::DtFrameWorkspace, String> {
    current_workspace().ok_or_else(|| {
        "当前项目不是 dt_frame 工作区（未检测到 crates/dtadmin 或 dtframe-* 依赖）".to_string()
    })
}

fn require_checkout() -> Result<dtcloud_code_core::dtframe::DtFrameWorkspace, String> {
    let workspace = require_workspace()?;
    if workspace.is_checkout() {
        return Ok(workspace);
    }
    Err("当前项目只是依赖 dt_frame，没有 dtadmin 源码检出，不能在这里新增业务模块".to_string())
}

/// 检测当前项目的 dt_frame 工作区、工具链与参考源码状态。
#[tauri::command]
pub async fn dtframe_detect_workspace() -> Result<DtframeEnvironment, String> {
    tokio::task::spawn_blocking(|| {
        let workspace = current_workspace();
        let toolchain = toolchain_status();
        Ok(DtframeEnvironment {
            in_workspace: workspace.is_some(),
            is_checkout: workspace.as_ref().is_some_and(|w| w.is_checkout()),
            workspace: workspace.as_ref().map(|w| normalize_display_path(&w.root)),
            version: workspace.and_then(|w| w.version),
            cargo: toolchain.cargo,
            rustc: toolchain.rustc,
            reference_installed: detect_dtframe(),
        })
    })
    .await
    .map_err(|e| format!("检测 dt_frame 工作区失败: {e}"))?
}

/// 列出当前工作区 dtadmin 内的业务模块。
#[tauri::command]
pub async fn dtframe_list_modules() -> Result<Vec<BusinessModule>, String> {
    tokio::task::spawn_blocking(move || Ok(list_business_modules(&require_workspace()?)))
        .await
        .map_err(|e| format!("列出业务模块失败: {e}"))?
}

/// 生成业务模块骨架：写入 handler 新文件与“待应用片段”包。
///
/// 面板只收模块名与显示名；业务字段之后在对话里让 agent 用 `dtframe_scaffold` 补，
/// 或直接编辑生成的 handler。
#[tauri::command]
pub async fn dtframe_create_module(
    module_name: String,
    label: Option<String>,
) -> Result<serde_json::Value, String> {
    tokio::task::spawn_blocking(move || {
        let workspace = require_checkout()?;
        let spec = ScaffoldSpec {
            name: module_name,
            label: label.unwrap_or_default(),
            ..ScaffoldSpec::default()
        };
        let output = generate(&workspace, &spec).map_err(|e| e.to_string())?;
        serde_json::to_value(output).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("生成业务模块失败: {e}"))?
}

/// 删除业务模块：只移除 handler 源文件。
///
/// 一个业务模块还牵连 lib.rs、app.rs、static/app.js 与三套 SQL 里的插入，那些需要手动清理
/// （面板的确认框里会列明）。
#[tauri::command]
pub async fn dtframe_delete_module(module_name: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let workspace = require_checkout()?;
        // 只按扫描到的模块定位文件，不拿入参拼路径。
        list_business_modules(&workspace)
            .iter()
            .find(|m| m.name == module_name)
            .ok_or_else(|| format!("业务模块 '{module_name}' 不存在"))?;
        let path = workspace
            .dtadmin_dir
            .as_deref()
            .map(|dir| dir.join("src").join(format!("{module_name}.rs")));
        match path {
            Some(path) => std::fs::remove_file(path).map_err(|e| format!("删除失败: {e}")),
            None => Err("当前项目没有 dtadmin 源码检出".to_string()),
        }
    })
    .await
    .map_err(|e| format!("删除业务模块失败: {e}"))?
}

/// 克隆或更新上游参考源码（`~/.dtcloud-code/dtframe/`）。
#[tauri::command]
pub async fn dtframe_setup_reference() -> Result<String, String> {
    tokio::task::spawn_blocking(|| {
        if detect_dtframe() {
            dtcloud_code_core::dtcloud::update_dtframe(false)
                .map(|_| "✅ dt_frame 参考源码已是最新".to_string())
                .map_err(|e| e.to_string())
        } else {
            dtcloud_code_core::dtframe::clone_dtframe()
                .map(|_| "✅ dt_frame 参考源码已克隆".to_string())
        }
    })
    .await
    .map_err(|e| format!("准备 dt_frame 参考源码失败: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_payload_keeps_missing_values_explicit() {
        // 面板靠这些字段决定显示哪一条提示；缺失一律显式为空，而不是缺键。
        let env = DtframeEnvironment {
            in_workspace: false,
            is_checkout: false,
            workspace: None,
            version: None,
            cargo: None,
            rustc: None,
            reference_installed: false,
        };
        let json = serde_json::to_value(&env).unwrap();
        for key in [
            "in_workspace",
            "is_checkout",
            "workspace",
            "version",
            "cargo",
            "rustc",
            "reference_installed",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        assert_eq!(json["workspace"], serde_json::Value::Null);
    }
}
