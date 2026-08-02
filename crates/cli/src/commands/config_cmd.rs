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

use std::io::{self, BufRead, Write};

/// 读一行输入，trim 后返回。空回车返回默认值。
fn read_line(default: &str) -> String {
    let mut input = String::new();
    let _ = io::stderr().flush();
    if io::stdin().lock().read_line(&mut input).is_err() {
        return default.to_string();
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        default.to_string()
    } else {
        trimmed.to_string()
    }
}

/// 数字选择：打印选项，读入序号。越界/非数字返回 default。
fn select(prompt: &str, options: &[&str], default: usize) -> usize {
    eprintln!("\n\x1b[1m{prompt}\x1b[0m");
    for (i, opt) in options.iter().enumerate() {
        let marker = if i + 1 == default { " *" } else { "" };
        eprintln!("  {i}) {opt}{marker}");
    }
    eprint!("\n  选择 [{default}]: ");
    let input = read_line(&default.to_string());
    input.parse::<usize>().ok().filter(|&n| n > 0 && n <= options.len()).unwrap_or(default) - 1
}

fn confirm(prompt: &str, default_yes: bool) -> bool {
    let hint = if default_yes { "[Y/n]" } else { "[y/N]" };
    eprint!("\x1b[1m{prompt}\x1b[0m {hint}: ");
    let input = read_line(if default_yes { "y" } else { "n" }).to_lowercase();
    input.starts_with('y')
}

/// 入口：`dtcode config`。
pub fn run() -> anyhow::Result<()> {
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
                "查看 / 编辑 toml 配置文件路径",
                "退出",
            ],
            5,
        );

        match choice {
            0 => manage_models(&config)?,
            1 => route_preview(&config),
            2 => calibration_report()?,
            3 => show_config_path(&config),
            _ => {
                eprintln!("\n再见 👋");
                return Ok(());
            }
        }
    }
}

/// 子菜单 1：列出/管理模型。
fn manage_models(config: &dtcloud_code_config::Config) -> anyhow::Result<()> {
    eprintln!("\n\x1b[1m── 已配置模型 ──\x1b[0m");
    if config.providers.is_empty() {
        eprintln!("  （无，请先运行 `dtcode setup` 添加首个模型）");
        return Ok(());
    }
    for (i, p) in config.providers.iter().enumerate() {
        let caps = dtcloud_code_core::capabilities::preset_capabilities(&p.model);
        let tier = caps.as_ref().map(|c| c.max_tier.to_string()).unwrap_or_else(|| "?".into());
        let vision = caps.as_ref().map(|c| c.hard.vision).unwrap_or(false);
        let cost = caps.as_ref().map(|c| c.cost_tier).unwrap_or(3);
        let vision_tag = if vision { " [vision]" } else { "" };
        eprintln!(
            "  {i}) {name:<20} model={model:<25} tier={tier} cost={cost}{vision}",
            i = i + 1,
            name = p.name,
            model = p.model,
            tier = tier,
            cost = cost,
            vision = vision_tag
        );
    }
    eprintln!("\n  提示：添加/删除模型请直接编辑 toml 配置文件（菜单 4 查看路径）。");
    eprintln!("  交互式添加模型的能力发现（AI 查询 + 探针实测）将在后续版本集成。");
    eprint!("\n  按回车返回主菜单...");
    let _ = read_line("");
    Ok(())
}

/// 子菜单 2：路由预览——输入 prompt，展示能力漏斗会选哪个模型。
fn route_preview(config: &dtcloud_code_config::Config) {
    use dtcloud_code_core::capability_router;
    use dtcloud_code_core::message::Attachment;

    eprintln!("\n\x1b[1m── 路由预览 ──\x1b[0m");
    eprintln!("  输入一段 prompt（或空回车返回），系统会展示：");
    eprintln!("  ① 推断的任务要求（vision/tool_use/难度/擅长）");
    eprintln!("  ② 能力过滤后存活的候选");
    eprintln!("  ③ 最终选中的模型 + 打分明细");
    eprint!("\n  prompt: ");
    let prompt = read_line("");
    if prompt.is_empty() {
        return;
    }

    // 构造候选列表（从已配置的 provider 映射到能力卡）。
    // preset_capabilities 返回 owned ModelCapabilities——先收集成 owned Vec，
    // 再借引用给路由器（借用检查要求生命周期对齐）。
    let owned_caps: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)> = config
        .providers
        .iter()
        .filter_map(|p| {
            dtcloud_code_core::capabilities::preset_capabilities(&p.model)
                .map(|c| (p.name.clone(), c))
        })
        .collect();
    let candidates: Vec<(&str, &dtcloud_code_core::capabilities::ModelCapabilities)> = owned_caps
        .iter()
        .map(|(name, c)| (name.as_str(), c))
        .collect();

    if candidates.is_empty() {
        eprintln!("\n  ⚠️ 没有候选模型有能力卡（preset 未覆盖）。请先为模型配置能力卡。");
        eprint!("  按回车返回...");
        let _ = read_line("");
        return;
    }

    // 推断要求
    let req = capability_router::infer_requirements(&prompt, &[], 0);
    eprintln!("\n\x1b[36m① 任务要求：\x1b[0m");
    eprintln!("   难度: {}    上下文窗口需求: {} token", req.difficulty, if req.min_context > 0 { format!("≥{}", req.min_context) } else { "无".into() });
    eprintln!("   硬性能力: vision={} tool_use={} reasoning={} long_context={}",
        req.hard.vision, req.hard.tool_use, req.hard.reasoning, req.hard.long_context);
    if !req.desired_strengths.is_empty() {
        let strengths: Vec<String> = req.desired_strengths.iter().map(|s| s.to_string()).collect();
        eprintln!("   偏好擅长: {}", strengths.join(", "));
    }

    // 诊断路由（展示全部候选的打分）
    let diag = capability_router::route_diagnostic(&candidates, &req);
    eprintln!("\n\x1b[36m② 能力过滤 + 打分：\x1b[0m");
    if !diag.rejected.is_empty() {
        eprintln!("   \x1b[31m被排除：\x1b[0m");
        for (name, _caps) in &diag.rejected {
            let reason = if req.hard.vision { "不支持 vision" }
                else if req.hard.long_context { "非 long_context" }
                else if req.hard.reasoning { "无 reasoning" }
                else { "能力不足" };
            eprintln!("     • {name}（{reason}）");
        }
    }
    if !diag.accepted.is_empty() {
        eprintln!("   \x1b[32m候选排序：\x1b[0m");
        for (name, _caps, score) in &diag.accepted {
            let penalty = if score.tier_insufficient { " ⚠️难度不足" } else { "" };
            eprintln!(
                "     • {name:<20} 总分={total:.2} (擅长命中={hits}, 成本+{cost:.1}, 稳定+{rel:.2}){pen}",
                name = name,
                total = score.total,
                hits = score.strength_hits,
                cost = score.cost_bonus,
                rel = score.reliability_bonus,
                pen = penalty
            );
        }
    }

    // 最终选择
    eprintln!("\n\x1b[32m③ 选中：\x1b[0m");
    match diag.best {
        Some((name, _)) => eprintln!("   → \x1b[1m{name}\x1b[0m"),
        None => eprintln!("   ⚠️ 无模型满足能力要求（需要配置支持该能力的模型）"),
    }

    // 附件模拟
    eprint!("\n  模拟带图片附件吗？[y/N]: ");
    if confirm("", false) {
        let img = vec![Attachment::Image { path: "/tmp/demo.png".into(), mime: None }];
        let req2 = capability_router::infer_requirements(&prompt, &img, 0);
        eprintln!("\n\x1b[36m带图片附件后：\x1b[0m vision_required = {}", req2.hard.vision);
        match capability_router::route(&candidates, &prompt, &img, 0) {
            Some((name, caps)) => {
                eprintln!("   → \x1b[1m{name}\x1b[0m（vision={}）", caps.hard.vision);
            }
            None => eprintln!("   → ⚠️ 没有配置 vision 模型，无法处理图片任务"),
        }
    }

    eprint!("\n  按回车返回主菜单...");
    let _ = read_line("");
}

/// 子菜单 3：能力校准报告。
fn calibration_report() -> anyhow::Result<()> {
    use dtcloud_code_core::capability_log;

    eprintln!("\n\x1b[1m── 能力校准报告 ──\x1b[0m");

    let log_path = match capability_log::CapabilityLog::default_path() {
        Some(p) => p,
        None => {
            eprintln!("  ⚠️ $HOME 未设置，无法定位 capability_log.jsonl");
            eprint!("  按回车返回...");
            let _ = read_line("");
            return Ok(());
        }
    };

    let log = capability_log::CapabilityLog::open(&log_path);
    let entries = match log.read_all() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("  ⚠️ 读取日志失败: {e}");
            eprint!("  按回车返回...");
            let _ = read_line("");
            return Ok(());
        }
    };

    eprintln!("  日志: {}", log_path.display());
    eprintln!("  样本数: {}", entries.len());

    if entries.is_empty() {
        eprintln!("\n  暂无数据。正常使用 agent 后会自动采集（~/.dtcloud-code/capability_log.jsonl）。");
    } else {
        let min_samples = 20; // 与配置默认值一致
        let (report, patches) = capability_log::recalibrate(&entries, min_samples);

        // 按模型打印统计表
        eprintln!("\n\x1b[36m每模型统计：\x1b[0m");
        eprintln!(
            "  {:<18} {:>6} {:>6} {:>6} {:>8} {:>8} {:>8}",
            "模型", "样本", "成功", "失败", "中位轮", "切换率", "降级率"
        );
        for (model, cal) in &report.per_model {
            eprintln!(
                "  {:<18} {:>6} {:>6} {:>6} {:>8} {:>7.0}% {:>7.0}%",
                model,
                cal.sample_count,
                cal.success_count,
                cal.failure_count,
                cal.median_rounds,
                cal.override_rate * 100.0,
                cal.failover_rate * 100.0
            );
        }

        // 建议
        if !report.suggestions.is_empty() {
            eprintln!("\n\x1b[33m建议：\x1b[0m");
            for s in &report.suggestions {
                eprintln!("  • {s}");
            }
        }
        if !patches.is_empty() {
            eprintln!("\n\x1b[33m校准补丁（{n} 项，需手动确认应用）：\x1b[0m", n = patches.len());
            for p in &patches {
                eprintln!("  • {p:?}");
            }
        }
        if report.suggestions.is_empty() && patches.is_empty() {
            eprintln!("\n  ✅ 暂无需校准项。");
        }
    }

    eprint!("\n  按回车返回主菜单...");
    let _ = read_line("");
    Ok(())
}

/// 子菜单 4：显示配置文件路径。
fn show_config_path(config: &dtcloud_code_config::Config) {
    eprintln!("\n\x1b[1m── 配置文件位置 ──\x1b[0m");
    // 项目级
    let cwd_config = std::path::Path::new("dtcloud-code.toml");
    eprintln!("  项目级（cwd）: {}", if cwd_config.exists() {
        cwd_config.display().to_string()
    } else {
        "（不存在）".into()
    });
    // 用户级
    let user_config = std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".dtcloud-code").join("config.toml"));
    match &user_config {
        Some(p) => eprintln!("  用户级:       {} {}", p.display(), if p.exists() { "" } else { "（不存在）" }),
        None => eprintln!("  用户级:       （$HOME 未设置）"),
    }
    // 当前生效的 provider 数
    eprintln!("\n  当前加载到 {} 个 provider。", config.providers.len());
    eprintln!("  编辑 toml 后重启生效，或部分项（如 allow 规则）运行时即更新。");
    eprint!("\n  按回车返回主菜单...");
    let _ = read_line("");
}
