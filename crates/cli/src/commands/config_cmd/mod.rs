//! `dtcode config` —— 交互式配置命令（阶段 11）。
//!
//! 提供菜单式界面管理模型、查看路由预览、跑能力校准。复用 `wizard.rs`
//! 的 stdin/stderr 交互原语，不引入新依赖（如 dialoguer/inquire）。
//!
//! ## 子菜单
//!
//! 1. 模型管理（列出/添加/删除 provider）
//! 2. 路由预览（输入 prompt 看会选哪个模型）
//! 3. 能力校准报告（读 capability_log.jsonl 产出建议）
//! 4. 保存/退出

mod config_file;
mod diagnostics;
mod interaction;
mod models;
mod presets;

pub(super) use config_file::{show_config_path, toggle_feature_switches};
#[cfg(test)]
pub(super) use config_file::remove_toml_section;
pub(super) use diagnostics::{calibration_report, route_preview};
pub(super) use interaction::select;
pub(super) use models::manage_models;
pub(super) use presets::update_preset_overrides;

#[cfg(test)]
mod tests;

/// 入口：`dtcode config`。
pub async fn run() -> anyhow::Result<()> {
    loop {
        eprintln!("\n\x1b[1m╔═ DTCloud Code 配置 ═════════════════════════════╗\x1b[0m");
        // 当前状态概览
        let config = dtcloud_code_config::loader::load_or_auto(None);
        let n_models = config.providers.len();
        let fb_status = if config.fallback.enabled && n_models > 1 {
            "✅ 启用"
        } else {
            "❌ 未启用"
        };
        let router_status = if config.capabilities.router_enabled {
            "✅ 启用"
        } else {
            "❌ 未启用（用旧 plan/code/review 分类）"
        };
        eprintln!("║  模型数: {n_models:<3}  降级链: {fb_status:<20}           ║");
        eprintln!("║  路由: {router_status}                                        ║");
        eprintln!("╚══════════════════════════════════════════════════╝\x1b[0m");

        let choice = select(
            "主菜单",
            &[
                "列出 / 管理模型",
                "路由预览（输入 prompt 看选哪个模型）",
                "能力校准报告",
                "更新 preset 能力卡（远程 + 本地内置对比）",
                "一键开关：能力路由 + 降级链 + 校准",
                "查看 / 编辑 toml 配置文件路径",
                "退出",
            ],
            7,
        );

        match choice {
            0 => manage_models(&config).await?,
            1 => route_preview(&config),
            2 => calibration_report()?,
            3 => update_preset_overrides().await,
            4 => toggle_feature_switches(&config)?,
            5 => show_config_path(&config),
            _ => {
                eprintln!("\n再见 👋");
                return Ok(());
            }
        }
    }
}
