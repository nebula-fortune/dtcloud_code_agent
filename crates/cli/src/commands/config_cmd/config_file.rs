use super::interaction::{read_line, select};

pub(crate) fn toggle_feature_switches(config: &dtcloud_code_config::Config) -> anyhow::Result<()> {
    eprintln!("\n\x1b[1m── 一键开关 ──\x1b[0m");
    eprintln!("  这三个开关控制智能模型选择体系的全部行为。\n");

    let router_on = config.capabilities.router_enabled;
    let fallback_on = config.fallback.enabled;
    let calibration_on = config.capabilities.calibration_enabled;

    eprintln!(
        "  [1] 能力漏斗路由:     {}",
        if router_on { "✅ 开" } else { "❌ 关" }
    );
    eprintln!("      按 vision/tool_use/long_context 硬门控 + 擅长打分 + 难度匹配选模型");
    eprintln!(
        "  [2] 失败降级链:       {}",
        if fallback_on { "✅ 开" } else { "❌ 关" }
    );
    eprintln!("      首选失败自动换备选（防误杀：瞬态错误不记能力卡）");
    eprintln!(
        "  [3] 运行时校准:       {}",
        if calibration_on { "✅ 开" } else { "❌ 关" }
    );
    eprintln!("      每 20 turn 自动 recalibrate + 写 preset_overrides");
    eprintln!("  [4] 一键全开（推荐：配了 ≥2 个 provider 时）");
    eprintln!("  [5] 一键全关（回退旧的单模型行为）");
    eprintln!("  [6] 返回主菜单");

    let sub = select(
        "操作",
        &["路由", "降级链", "校准", "全开", "全关", "返回"],
        6,
    );

    let (new_router, new_fallback, new_calibration) = match sub {
        0 => (!router_on, fallback_on, calibration_on),
        1 => (router_on, !fallback_on, calibration_on),
        2 => (router_on, fallback_on, !calibration_on),
        3 => (true, true, true),
        4 => (false, false, false),
        _ => return Ok(()),
    };

    // 写回 config.toml 的对应段
    update_config_toggles(new_router, new_fallback, new_calibration)?;
    eprintln!("\n  ✅ 已更新 config.toml（重启后生效）");
    eprintln!(
        "     路由={} 降级={} 校准={}",
        if new_router { "开" } else { "关" },
        if new_fallback { "开" } else { "关" },
        if new_calibration { "开" } else { "关" }
    );
    eprint!("\n  按回车返回主菜单...");
    let _ = read_line("");
    Ok(())
}

/// 把开关状态写回 config.toml 的 [capabilities] / [fallback] 段。
/// 原子写（先读全文 → 替换/追加段 → 写回）。
fn update_config_toggles(router: bool, fallback: bool, calibration: bool) -> anyhow::Result<()> {
    let path = std::path::Path::new("dtcloud-code.toml");
    write_feature_toggles(path, router, fallback, calibration)
}

/// 结构化更新功能开关，保留其它字段与注释，并通过临时文件原子替换。
pub(super) fn write_feature_toggles(
    path: &std::path::Path,
    router: bool,
    fallback: bool,
    calibration: bool,
) -> anyhow::Result<()> {
    use anyhow::Context;
    use toml_edit::{value, DocumentMut};

    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(error).with_context(|| format!("读取 {} 失败", path.display()));
        }
    };
    let mut document = if content.trim().is_empty() {
        DocumentMut::new()
    } else {
        content
            .parse::<DocumentMut>()
            .with_context(|| format!("解析 {} 失败，原文件未修改", path.display()))?
    };

    document["capabilities"]["router_enabled"] = value(router);
    document["capabilities"]["calibration_enabled"] = value(calibration);
    document["capabilities"]["calibration_min_samples"] = value(20);
    document["fallback"]["enabled"] = value(fallback);
    document["fallback"]["circuit_threshold"] = value(3);
    document["fallback"]["circuit_cooldown_secs"] = value(60);

    dtcloud_code_core::util::atomic_write(path, document.to_string().as_bytes())
        .with_context(|| format!("原子写入 {} 失败", path.display()))
}

/// 子菜单 4：显示配置文件路径。
pub(crate) fn show_config_path(config: &dtcloud_code_config::Config) {
    eprintln!("\n\x1b[1m── 配置文件位置 ──\x1b[0m");
    // 项目级
    let cwd_config = std::path::Path::new("dtcloud-code.toml");
    eprintln!(
        "  项目级（cwd）: {}",
        if cwd_config.exists() {
            cwd_config.display().to_string()
        } else {
            "（不存在）".into()
        }
    );
    // 用户级
    let user_config = std::env::var_os("HOME").map(|h| {
        std::path::PathBuf::from(h)
            .join(".dtcloud-code")
            .join("config.toml")
    });
    match &user_config {
        Some(p) => eprintln!(
            "  用户级:       {} {}",
            p.display(),
            if p.exists() { "" } else { "（不存在）" }
        ),
        None => eprintln!("  用户级:       （$HOME 未设置）"),
    }
    // 当前生效的 provider 数
    eprintln!("\n  当前加载到 {} 个 provider。", config.providers.len());
    eprintln!("  编辑 toml 后重启生效，或部分项（如 allow 规则）运行时即更新。");
    eprint!("\n  按回车返回主菜单...");
    let _ = read_line("");
}
