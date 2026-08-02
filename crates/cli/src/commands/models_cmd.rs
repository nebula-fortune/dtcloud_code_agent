//! `dtcode models` —— 列出 preset 能力卡 / 查询指定模型能力（阶段 36）。
//!
//! 用法：
//! - `dtcode models`          列出全部 preset 能力卡（表格）
//! - `dtcode models glm-4`    查询指定模型的完整能力卡
//!
//! 与 `dtcode config` 的"列出模型"区别：本命令只读、非交互、聚焦 preset 能力卡
//! （含覆盖文件的合并结果），适合脚本/CI 快速检查。

use dtcloud_code_core::capabilities;

/// 入口：`dtcode models [model_name]`。
pub fn run(model_name: Option<&str>) -> anyhow::Result<()> {
    match model_name {
        Some(name) => print_single_model(name),
        None => print_all_presets(),
    }
    Ok(())
}

/// 打印单个模型的完整能力卡（preset 内置 + 覆盖文件合并结果）。
fn print_single_model(name: &str) {
    match capabilities::preset_capabilities(name) {
        Some(caps) => {
            println!("\n\x1b[1m{name}\x1b[0m");
            println!("  ── 硬性能力 ──");
            println!("    vision:          {}", caps.hard.vision);
            println!("    tool_use:        {}", caps.hard.tool_use);
            println!("    reasoning:       {}", caps.hard.reasoning);
            println!("    code_interpreter:{}", caps.hard.code_interpreter);
            println!("    audio:           {}", caps.hard.audio);
            println!("    long_context:    {}", caps.hard.long_context);
            println!("  ── 规格 ──");
            println!("    context_window:  {} tokens", caps.context_window);
            println!("    max_output:      {} tokens", caps.max_output);
            println!("    max_tier:        {}", caps.max_tier);
            println!("    cost_tier:       {} ({})", caps.cost_tier, cost_label(caps.cost_tier));
            println!("    reliability:     {:.2}", caps.reliability);
            if !caps.strengths.is_empty() {
                let s: Vec<String> = caps.strengths.iter().map(|s| s.to_string()).collect();
                println!("    strengths:       {}", s.join(", "));
            }
            // Evidence 摘要（有运行时观察才显示）
            if !caps.evidence.points.is_empty() {
                println!("  ── Evidence（运行时观察）──");
                for (key, ev) in &caps.evidence.points {
                    println!(
                        "    {key}: success={} failure={} conf={:.2} source={} flip_at={}",
                        ev.success_count, ev.failure_count, ev.confidence, ev.source, ev.flip_threshold
                    );
                }
            }
            // 覆盖文件来源提示
            if let Some(path) = capabilities::preset_overrides_path() {
                if path.exists() {
                    println!("\n  \x1b[2m（能力卡可能被 {} 覆盖）\x1b[0m", path.display());
                }
            }
        }
        None => {
            println!("\n\x1b[33m⚠ 模型 '{name}' 不在 preset 库中。\x1b[0m");
            println!("  preset 库覆盖的模型可用 `dtcode models`（无参数）查看。");
            println!("  自定义模型可用 `dtcode config` → 交互式添加（含 AI 查询 + 探针实测）。");
        }
    }
}

/// 打印全部 preset 能力卡表格。
fn print_all_presets() {
    use dtcloud_code_core::provider_presets::list_presets;
    let presets = list_presets();
    println!("\n\x1b[1m── Preset 能力卡（{} 个）──\x1b[0m\n", presets.len());
    // 表头
    println!(
        "  {:<20} {:<8} {:<6} {:<6} {:<6} {:<8} {:<8} {:<4} {}",
        "模型", "tier", "vision", "tool", "reason", "ctx_win", "cost", "rel", "擅长"
    );
    println!("  {}", "─".repeat(90));
    for (name, _desc) in &presets {
        if let Some(caps) = capabilities::preset_capabilities(name) {
            let strengths: Vec<String> =
                caps.strengths.iter().map(|s| s.to_string()).collect();
            println!(
                "  {:<20} {:<8} {:<6} {:<6} {:<6} {:<8} {:<8} {:<4.2} {}",
                name,
                caps.max_tier,
                if caps.hard.vision { "✓" } else { "—" },
                if caps.hard.tool_use { "✓" } else { "—" },
                if caps.hard.reasoning { "✓" } else { "—" },
                format!("{}K", caps.context_window / 1000),
                caps.cost_tier,
                caps.reliability,
                strengths.join(",")
            );
        } else {
            println!("  {:<20} \x1b[33m（无能力卡）\x1b[0m", name);
        }
    }
    println!("\n  \x1b[2m详细能力卡：dtcode models <模型名>（含 Evidence 运行时观察）\x1b[0m");
    println!("  \x1b[2m成本档 1=最便宜(flash) … 5=最贵(opus)；rel=reliability 0-1\x1b[0m");
}

fn cost_label(tier: u8) -> &'static str {
    match tier {
        1 => "¥",
        2 => "¥¥",
        3 => "¥¥¥",
        4 => "¥¥¥¥",
        _ => "¥¥¥¥¥",
    }
}
