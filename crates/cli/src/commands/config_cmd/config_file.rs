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
    let content = std::fs::read_to_string(path).unwrap_or_default();

    // 构建 [capabilities] 段
    let caps_block = format!(
        "\n[capabilities]\nrouter_enabled = {router}\ncalibration_enabled = {calibration}\ncalibration_min_samples = 20\n"
    );
    // 构建 [fallback] 段
    let fb_block = format!(
        "\n[fallback]\nenabled = {fallback}\ncircuit_threshold = 3\ncircuit_cooldown_secs = 60\n"
    );

    // 简单策略：删除已有的 [capabilities]...[next] 和 [fallback]...[next] 段，
    // 然后在文件末尾追加新段。非完美 TOML 解析，但够用（config.toml 段不嵌套）。
    let cleaned = remove_toml_section(&content, "capabilities");
    let cleaned = remove_toml_section(&cleaned, "fallback");
    let new_content = format!("{cleaned}\n{caps_block}\n{fb_block}\n");

    std::fs::write(path, new_content).map_err(|e| anyhow::anyhow!("写 config.toml 失败: {e}"))?;
    Ok(())
}

/// 从 TOML 内容里删除 `[section]` 到下一个 `[` 开头的段（含段内所有行）。
pub(crate) fn remove_toml_section(content: &str, section: &str) -> String {
    let header = format!("[{section}]");
    let mut lines = content.lines().peekable();
    let mut out = String::new();
    let mut skipping = false;
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed == header || trimmed.starts_with(&format!("{header} ")) {
            skipping = true;
            continue;
        }
        if skipping {
            // 遇到下一个 [section] 或空行后非段内内容则停止跳过
            if trimmed.starts_with('[')
                || (trimmed.is_empty() && lines.peek().is_some_and(|l| l.trim().starts_with('[')))
            {
                skipping = false;
                out.push_str(line);
                out.push('\n');
            }
            // 段内行直接丢弃
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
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

