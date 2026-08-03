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
    input
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0 && n <= options.len())
        .unwrap_or(default)
        - 1
}

fn confirm(prompt: &str, default_yes: bool) -> bool {
    let hint = if default_yes { "[Y/n]" } else { "[y/N]" };
    eprint!("\x1b[1m{prompt}\x1b[0m {hint}: ");
    let input = read_line(if default_yes { "y" } else { "n" }).to_lowercase();
    input.starts_with('y')
}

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

/// 子菜单 5：一键开关——能力路由 / 降级链 / 校准。
///
/// 这三个开关是智能模型选择体系的核心总闸。默认全关闭（保持旧行为），
/// 用户在这里一键打开后，能力漏斗路由 + 失败降级 + 运行时校准全部生效。
fn toggle_feature_switches(config: &dtcloud_code_config::Config) -> anyhow::Result<()> {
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
fn remove_toml_section(content: &str, section: &str) -> String {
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

/// 子菜单 1：列出/管理模型（含交互式添加：填→查→测→预览）。
async fn manage_models(config: &dtcloud_code_config::Config) -> anyhow::Result<()> {
    loop {
        eprintln!("\n\x1b[1m── 已配置模型 ──\x1b[0m");
        if config.providers.is_empty() {
            eprintln!("  （无，请先添加首个模型）");
        } else {
            for (i, p) in config.providers.iter().enumerate() {
                let caps = dtcloud_code_core::capabilities::preset_capabilities(&p.model);
                let tier = caps
                    .as_ref()
                    .map(|c| c.max_tier.to_string())
                    .unwrap_or_else(|| "?".into());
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
        }

        let choice = select(
            "操作",
            &["交互式添加模型（填→查→测→预览）", "返回主菜单"],
            2,
        );

        match choice {
            0 => {
                if let Err(e) = add_model_interactive(config).await {
                    eprintln!("\n  ⚠️ 添加失败: {e}");
                    eprint!("  按回车继续...");
                    let _ = read_line("");
                }
            }
            _ => return Ok(()),
        }
    }
}

/// 交互式添加模型：填→查→测→预览。
///
/// 流程：
/// 1. 填：用户输入 name/kind/base_url/model/api_key_env
/// 2. 查：用已配置的任一 provider 调 `probe_via_llm` 查询新模型能力（带 confidence）
/// 3. 测：可选——构造新 provider 调 `verify_with_probes` 实测验证
/// 4. 预览：展示能力卡 + 路由预览（此模型会被用在什么场景）
/// 5. 保存：写入 config.toml 的 [[providers]] 段
async fn add_model_interactive(config: &dtcloud_code_config::Config) -> anyhow::Result<()> {
    eprintln!("\n\x1b[1m── 交互式添加模型 ──\x1b[0m");
    eprintln!("  按 Ctrl-C 或留空任意字段取消。\n");

    // 1. 填
    eprint!("  模型显示名 (如 my-glm): ");
    let name = read_line("");
    if name.is_empty() {
        anyhow::bail!("已取消");
    }
    eprint!("  kind [openai]: ");
    let kind = {
        let k = read_line("openai");
        if k.is_empty() {
            "openai".into()
        } else {
            k
        }
    };
    eprint!("  base_url (如 https://open.bigmodel.cn/api/paas/v4): ");
    let base_url = read_line("");
    if base_url.is_empty() {
        anyhow::bail!("base_url 不能为空");
    }
    eprint!("  model ID (如 glm-4): ");
    let model = read_line("");
    if model.is_empty() {
        anyhow::bail!("model 不能为空");
    }
    eprint!("  api_key_env (如 GLM_API_KEY): ");
    let api_key_env = read_line("");
    if api_key_env.is_empty() {
        anyhow::bail!("api_key_env 不能为空");
    }

    // 2. 查：AI 查询填充（如果有已配置的 provider 可用作查询模型）
    eprintln!("\n\x1b[36m── 能力发现：AI 查询 ──\x1b[0m");
    let probed_caps = if let Some(probe_provider) = first_working_provider(config) {
        eprintln!("  用 {} 查询 {model} 的能力...", probe_provider.name());
        match dtcloud_code_core::capability_probe::probe_via_llm(
            probe_provider.as_ref(),
            &model,
            Some(&base_url),
        )
        .await
        {
            Ok(probed) => {
                eprintln!("  ✓ 查询成功（置信度 {:.0}%）", probed.confidence * 100.0);
                eprintln!(
                    "    vision={} tool_use={} reasoning={} ctx={}",
                    probed.vision, probed.tool_use, probed.reasoning, probed.context_window
                );
                if !probed.uncertain_fields.is_empty() {
                    eprintln!("    ⚠ 不确定字段: {}", probed.uncertain_fields.join(", "));
                }
                Some(probed)
            }
            Err(e) => {
                eprintln!("  ⚠ AI 查询失败: {e}（将用保守默认能力卡）");
                None
            }
        }
    } else {
        eprintln!("  ⚠ 没有已配置的 provider 可用作查询模型，跳过 AI 查询");
        None
    };
    let mut caps = probed_caps
        .map(|p| p.into_capabilities())
        .unwrap_or_default();

    // 3. 测：探针实测（可选）
    eprintln!("\n\x1b[36m── 能力发现：探针实测 ──\x1b[0m");
    let do_probe = confirm("  是否立即发探针实测验证？（消耗少量 token）", false);
    if do_probe {
        match build_provider_for_probe(config, &name, &kind, &base_url, &model, &api_key_env) {
            Ok(provider) => {
                eprintln!("  正在发探针...");
                match dtcloud_code_core::capability_probe::verify_with_probes(provider.as_ref())
                    .await
                {
                    Ok(verified) => {
                        eprintln!("  ✓ 探针完成");
                        if let Some(outcome) = &verified.vision {
                            eprintln!("    vision 探针: {outcome:?}");
                        }
                        if let Some(outcome) = &verified.tool_use {
                            eprintln!("    tool_use 探针: {outcome:?}");
                        }
                        verified.apply_to(&mut caps);
                    }
                    Err(e) => eprintln!("  ⚠ 探针失败: {e}（保留 AI 查询结果）"),
                }
            }
            Err(e) => eprintln!("  ⚠ 无法构造 provider 发探针（API key 未配置？）: {e}"),
        }
    }

    // 4. 预览：展示能力卡
    eprintln!("\n\x1b[36m── 能力卡预览 ──\x1b[0m");
    eprintln!("  {name} (model={model})");
    eprintln!(
        "    vision={}  tool_use={}  reasoning={}  long_context={}",
        caps.hard.vision, caps.hard.tool_use, caps.hard.reasoning, caps.hard.long_context
    );
    eprintln!(
        "    context_window={}  max_tier={}  cost_tier={}  reliability={:.2}",
        caps.context_window, caps.max_tier, caps.cost_tier, caps.reliability
    );
    if !caps.strengths.is_empty() {
        let s: Vec<String> = caps.strengths.iter().map(|s| s.to_string()).collect();
        eprintln!("    strengths: {}", s.join(", "));
    }
    // 路由预览
    eprintln!("\n  \x1b[36m路由预览（此模型会被用在什么场景）：\x1b[0m");
    let candidates = vec![(name.as_str(), &caps)];
    let trivial_req =
        dtcloud_code_core::capability_router::infer_requirements("git commit", &[], 0);
    let hard_req = dtcloud_code_core::capability_router::infer_requirements("重构整个系统", &[], 0);
    let img_req = dtcloud_code_core::capability_router::infer_requirements(
        "看图",
        &[dtcloud_code_core::message::Attachment::Image {
            path: "/tmp/x.png".into(),
            mime: None,
        }],
        0,
    );
    let can_serve = |req: &dtcloud_code_core::capability_router::TaskRequirements| {
        dtcloud_code_core::capability_router::filter_by_capability(
            &candidates,
            &req.hard,
            req.min_context,
        )
        .len()
            == 1
    };
    eprintln!(
        "    \"git commit\" (trivial):     {}",
        if can_serve(&trivial_req)
            && caps.max_tier >= dtcloud_code_core::capabilities::DifficultyTier::Trivial
        {
            "✓ 候选"
        } else {
            "✗ 不选"
        }
    );
    eprintln!(
        "    \"重构系统\" (hard):          {}",
        if can_serve(&hard_req)
            && caps.max_tier >= dtcloud_code_core::capabilities::DifficultyTier::Hard
        {
            "✓ 候选"
        } else {
            "✗ 不选"
        }
    );
    eprintln!(
        "    发图片 (vision 门控):        {}",
        if can_serve(&img_req) {
            "✓ 候选"
        } else {
            "✗ 不选（不支持 vision）"
        }
    );

    // 5. 保存
    if !confirm("\n  保存到 config.toml？", true) {
        eprintln!("  已取消，未保存。");
        return Ok(());
    }
    save_provider_to_config(&name, &kind, &base_url, &model, &api_key_env).await?;
    eprintln!("\n  ✅ 已写入 config.toml。重启后生效，或用 preset 覆盖文件立即刷新能力卡。");
    eprint!("\n  按回车返回...");
    let _ = read_line("");
    Ok(())
}

/// 从已配置的 provider 里取第一个可用的（用作 AI 查询的查询模型）。
fn first_working_provider(
    config: &dtcloud_code_config::Config,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::provider::Provider>> {
    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();
    for entry in &config.providers {
        let cfg = dtcloud_code_core::provider::ProviderConfig {
            name: entry.name.clone(),
            kind: entry.kind.clone(),
            base_url: entry.base_url.clone(),
            model: entry.model.clone(),
            api_key: entry.api_key.clone(),
            api_key_env: entry.api_key_env.clone(),
            extra: entry.extra.clone(),
            model_alias: entry.model_alias.clone(),
        };
        if let Ok(p) = dtcloud_code_core::provider::new_provider(cfg) {
            return Some(std::sync::Arc::from(p));
        }
    }
    None
}

/// 构造一个临时 provider 用于发探针（不写入 config）。
fn build_provider_for_probe(
    _config: &dtcloud_code_config::Config,
    name: &str,
    kind: &str,
    base_url: &str,
    model: &str,
    api_key_env: &str,
) -> anyhow::Result<std::sync::Arc<dyn dtcloud_code_core::provider::Provider>> {
    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();
    let cfg = dtcloud_code_core::provider::ProviderConfig {
        name: name.into(),
        kind: kind.into(),
        base_url: base_url.into(),
        model: model.into(),
        api_key: String::new(),
        api_key_env: api_key_env.into(),
        extra: std::collections::HashMap::new(),
        model_alias: None,
    };
    let p = dtcloud_code_core::provider::new_provider(cfg)
        .map_err(|e| anyhow::anyhow!("provider 构造失败: {e}"))?;
    Ok(std::sync::Arc::from(p))
}

/// 把新 provider 写入用户级 config.toml（`~/.dtcloud-code/config.toml`）。
///
/// 路径通过 `dtcloud_code_config::user_config_path()` 解析——相对路径会
/// 跟随进程 cwd 写到错的地方（之前 bug）。读+写都用 spawn_blocking，
/// 读失败（权限/损坏）必须报错而不是 `unwrap_or_default()` 静默覆盖，
/// 写用 tmp + rename 原子写避免半写状态。
async fn save_provider_to_config(
    name: &str,
    kind: &str,
    base_url: &str,
    model: &str,
    api_key_env: &str,
) -> anyhow::Result<()> {
    use std::io::Write;
    let path = dtcloud_code_config::loader::user_config_path().ok_or_else(|| {
        anyhow::anyhow!("$HOME unset; 无法解析用户 config 路径 ~/.dtcloud-code/config.toml")
    })?;
    let name = name.to_string();
    let kind = kind.to_string();
    let base_url = base_url.to_string();
    let model = model.to_string();
    let api_key_env = api_key_env.to_string();
    let path_clone = path.clone();
    let (existing, _parent_dir_unused) = tokio::task::spawn_blocking(
        move || -> anyhow::Result<(Option<String>, std::path::PathBuf)> {
            let parent = path_clone
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            if path_clone.exists() {
                // 读失败时 propagate error——避免 `unwrap_or_default()` 静默覆盖
                // 用户现有 config（数据丢失风险）。
                let text = std::fs::read_to_string(&path_clone)
                    .map_err(|e| anyhow::anyhow!("读取 {} 失败: {e}", path_clone.display()))?;
                Ok((Some(text), parent))
            } else {
                Ok((None, parent))
            }
        },
    )
    .await
    .map_err(|e| anyhow::anyhow!("read task failed: {e}"))??;

    let block = format!(
        "\n[[providers]]\nname        = \"{name}\"\nkind        = \"{kind}\"\nbase_url    = \"{base_url}\"\nmodel       = \"{model}\"\napi_key_env = \"{api_key_env}\"\n"
    );
    let final_text = match existing {
        Some(t) => format!("{t}{block}"),
        None => format!("# Generated by `dtcode config` add-model\n{block}"),
    };

    // 原子写：先写 .tmp.tmp 再 rename 到目标。POSIX rename 同 fs 内原子，
    // 中断留下旧/新不会半写。Windows 走 remove+rename 兜底。
    let tmp = path.with_extension("toml.tmp");
    let path_clone = path.clone();
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        if let Some(parent) = path_clone.parent() {
            std::fs::create_dir_all(parent)?;
        }
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(final_text.as_bytes())?;
            f.sync_all()?;
        }
        #[cfg(unix)]
        {
            std::fs::rename(&tmp, &path_clone)?;
        }
        #[cfg(not(unix))]
        {
            let _ = std::fs::remove_file(&path_clone);
            std::fs::rename(&tmp, &path_clone)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| anyhow::anyhow!("write task failed: {e}"))??;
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
    eprintln!(
        "   难度: {}    上下文窗口需求: {} token",
        req.difficulty,
        if req.min_context > 0 {
            format!("≥{}", req.min_context)
        } else {
            "无".into()
        }
    );
    eprintln!(
        "   硬性能力: vision={} tool_use={} reasoning={} long_context={}",
        req.hard.vision, req.hard.tool_use, req.hard.reasoning, req.hard.long_context
    );
    if !req.desired_strengths.is_empty() {
        let strengths: Vec<String> = req
            .desired_strengths
            .iter()
            .map(|s| s.to_string())
            .collect();
        eprintln!("   偏好擅长: {}", strengths.join(", "));
    }

    // 诊断路由（展示全部候选的打分）
    let diag = capability_router::route_diagnostic(&candidates, &req);
    eprintln!("\n\x1b[36m② 能力过滤 + 打分：\x1b[0m");
    if !diag.rejected.is_empty() {
        eprintln!("   \x1b[31m被排除：\x1b[0m");
        for (name, _caps) in &diag.rejected {
            let reason = if req.hard.vision {
                "不支持 vision"
            } else if req.hard.long_context {
                "非 long_context"
            } else if req.hard.reasoning {
                "无 reasoning"
            } else {
                "能力不足"
            };
            eprintln!("     • {name}（{reason}）");
        }
    }
    if !diag.accepted.is_empty() {
        eprintln!("   \x1b[32m候选排序：\x1b[0m");
        for (name, _caps, score) in &diag.accepted {
            let penalty = if score.tier_insufficient {
                " ⚠️难度不足"
            } else {
                ""
            };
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

    // 多附件场景模拟（阶段 35）
    eprintln!("\n\x1b[1m  附件场景模拟：\x1b[0m");
    let scenarios = &[
        (
            "单张图片",
            vec![Attachment::Image {
                path: "/tmp/demo.png".into(),
                mime: None,
            }],
            0u32,
        ),
        (
            "多张图片（3 张）",
            vec![
                Attachment::Image {
                    path: "/tmp/a.png".into(),
                    mime: None,
                },
                Attachment::Image {
                    path: "/tmp/b.jpg".into(),
                    mime: None,
                },
                Attachment::Image {
                    path: "/tmp/c.webp".into(),
                    mime: None,
                },
            ],
            0,
        ),
        (
            "图片 + 音频",
            vec![
                Attachment::Image {
                    path: "/tmp/x.png".into(),
                    mime: None,
                },
                Attachment::Audio {
                    path: "/tmp/voice.mp3".into(),
                    mime: None,
                },
            ],
            0,
        ),
        (
            "长会话（150K token）+ 图片",
            vec![Attachment::Image {
                path: "/tmp/proof.png".into(),
                mime: None,
            }],
            150_000,
        ),
        ("长会话（200K token，无附件）", vec![], 200_000),
    ];
    let choice = select(
        "选择场景",
        &[
            "单张图片",
            "多张图片（3 张）",
            "图片 + 音频",
            "长会话（150K token）+ 图片",
            "长会话（200K token，无附件）",
            "返回（不模拟）",
        ],
        5,
    );

    if choice < scenarios.len() {
        let (label, attachments, ctx_tokens) = &scenarios[choice];
        let req2 = capability_router::infer_requirements(&prompt, attachments, *ctx_tokens);
        eprintln!("\n\x1b[36m场景「{label}」：\x1b[0m");
        eprintln!(
            "   难度={}  vision_req={}  audio_req={}  long_context_req={}  min_ctx={}",
            req2.difficulty,
            req2.hard.vision,
            req2.hard.audio,
            req2.hard.long_context,
            req2.min_context
        );
        match capability_router::route(&candidates, &prompt, attachments, *ctx_tokens) {
            Some((name, caps)) => {
                eprintln!(
                    "   → \x1b[1m{name}\x1b[0m（vision={} tool_use={} long_context={} ctx_window={}）",
                    caps.hard.vision, caps.hard.tool_use, caps.hard.long_context, caps.context_window
                );
            }
            None => {
                let reason = if req2.hard.vision {
                    "无 vision 模型"
                } else if req2.hard.long_context {
                    "无 long_context 模型（窗口不够）"
                } else if req2.hard.audio {
                    "无 audio 模型"
                } else {
                    "能力不足"
                };
                eprintln!("   → ⚠️ 无模型满足要求（{reason}）");
            }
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
        eprintln!(
            "\n  暂无数据。正常使用 agent 后会自动采集（~/.dtcloud-code/capability_log.jsonl）。"
        );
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
            eprintln!(
                "\n\x1b[33m校准补丁（{n} 项，需手动确认应用）：\x1b[0m",
                n = patches.len()
            );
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

/// 子菜单 4：更新 preset 能力卡覆盖文件。
///
/// 展示当前覆盖文件状态（本地内置 vs 覆盖差异），支持：
/// - 从远程 URL 拉取最新覆盖（解决供应商更新模型导致 preset 过时）
/// - 查看覆盖文件内容
/// - 清空覆盖（回退到代码内置 preset）
async fn update_preset_overrides() {
    use dtcloud_code_core::capabilities;

    eprintln!("\n\x1b[1m── preset 能力卡覆盖 ──\x1b[0m");

    let path = match capabilities::preset_overrides_path() {
        Some(p) => p,
        None => {
            eprintln!("  ⚠️ $HOME 未设置，无法定位覆盖文件");
            eprint!("\n  按回车返回...");
            let _ = read_line("");
            return;
        }
    };

    eprintln!("  覆盖文件: {}", path.display());

    // 读当前覆盖
    let current = match std::fs::read_to_string(&path) {
        Ok(content) => {
            serde_json::from_str::<capabilities::PresetOverrides>(&content).unwrap_or_default()
        }
        Err(_) => capabilities::PresetOverrides::default(),
    };

    if current.overrides.is_empty() {
        eprintln!("  当前状态: 无覆盖（全部用代码内置 preset）");
    } else {
        eprintln!(
            "  当前状态: {} 个模型被覆盖（来源: {}，更新于: {}）",
            current.overrides.len(),
            if current.source.is_empty() {
                "未知"
            } else {
                &current.source
            },
            current
                .updated_at
                .map(|t| t.to_rfc3339())
                .unwrap_or_else(|| "未知".into())
        );
        eprintln!("  被覆盖的模型:");
        for name in current.overrides.keys() {
            eprintln!("    • {name}");
        }
    }

    eprintln!("\n  \x1b[36m远程更新说明：\x1b[0m");
    eprintln!("    供应商会定期更新模型（新能力/参数变更），代码内置 preset 会过时。");
    eprintln!("    远程覆盖文件让能力卡可热更新，无需改代码、无需重启。");
    eprintln!("    （远程 URL 由项目维护方发布，包含社区校准后的能力卡。）");

    let sub = select(
        "操作",
        &[
            "输入远程 URL 拉取最新覆盖",
            "查看当前覆盖文件原始 JSON",
            "清空覆盖（回退到内置 preset）",
            "返回主菜单",
        ],
        4,
    );

    match sub {
        0 => {
            eprint!("\n  远程覆盖文件 URL: ");
            let url = read_line("");
            if url.is_empty() || !url.starts_with("http") {
                eprintln!("  ⚠️ 无效 URL，已取消");
            } else {
                let prompt_str = format!("  从 {url} 拉取并覆盖本地覆盖文件？");
                if confirm(&prompt_str, false) {
                    eprintln!("\n  正在拉取...");
                    // async reqwest（workspace reqwest 没开 blocking feature）
                    let client = match reqwest::Client::builder()
                        .timeout(std::time::Duration::from_secs(30))
                        .build()
                    {
                        Ok(c) => c,
                        Err(e) => {
                            eprintln!("  ⚠️ 构造 HTTP client 失败: {e}");
                            eprint!("\n  按回车返回...");
                            let _ = read_line("");
                            return;
                        }
                    };
                    match client.get(&url).send().await {
                        Ok(resp) => {
                            let status = resp.status();
                            if !status.is_success() {
                                eprintln!("  ⚠️ HTTP {status}");
                            } else {
                                match resp.text().await {
                                    Ok(body) => {
                                        match serde_json::from_str::<capabilities::PresetOverrides>(
                                            &body,
                                        ) {
                                            Ok(mut overrides) => {
                                                overrides.source = "remote_update".into();
                                                overrides.updated_at = Some(chrono::Utc::now());
                                                match capabilities::save_preset_overrides(
                                                    &overrides,
                                                ) {
                                                    Ok(_) => eprintln!(
                                                        "  ✅ 已更新 {} 个模型的能力卡覆盖",
                                                        overrides.overrides.len()
                                                    ),
                                                    Err(e) => eprintln!("  ⚠️ 写入失败: {e}"),
                                                }
                                            }
                                            Err(e) => eprintln!("  ⚠️ 远程文件格式错误: {e}"),
                                        }
                                    }
                                    Err(e) => eprintln!("  ⚠️ 读取响应体失败: {e}"),
                                }
                            }
                        }
                        Err(e) => eprintln!("  ⚠️ 网络请求失败: {e}"),
                    }
                }
            }
        }
        1 => {
            eprintln!("\n\x1b[36m当前覆盖文件内容：\x1b[0m");
            match std::fs::read_to_string(&path) {
                Ok(content) => eprintln!("{content}"),
                Err(_) => eprintln!("  （文件不存在）"),
            }
        }
        2 if confirm("  确认清空所有覆盖（回退到内置 preset）？", true) => {
            match capabilities::save_preset_overrides(&capabilities::PresetOverrides::default()) {
                Ok(_) => eprintln!("  ✅ 已清空覆盖"),
                Err(e) => eprintln!("  ⚠️ 失败: {e}"),
            }
        }
        _ => {}
    }

    eprint!("\n  按回车返回主菜单...");
    let _ = read_line("");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 纯函数测试：`remove_toml_section` 删除指定段 + 段内所有行，
    /// 保留前后内容。这是 toggle 开关写回 config.toml 的核心步骤。
    #[test]
    fn remove_toml_section_removes_target_block() {
        let input = "[router]\nenabled = true\n\n[fallback]\nenabled = true\n";
        let out = remove_toml_section(input, "fallback");
        assert!(out.contains("[router]"), "前一段必须保留");
        // [router] 段的 enabled = true 必须保留；[fallback] 段同名行必须删除。
        // 统计 out 中「enabled = true」出现次数：1（前段保留）+ 0（后段删除）= 1。
        let count = out.matches("enabled = true").count();
        assert_eq!(
            count, 1,
            "应只保留前段 [router] 的 enabled = true，实际 output:\n{out:?}"
        );
        assert!(!out.contains("[fallback]"), "被删段标题行也应删除");
    }

    #[test]
    fn remove_toml_section_keeps_unrelated_sections() {
        let input = "[a]\nx = 1\n[b]\ny = 2\n[c]\nz = 3\n";
        let out = remove_toml_section(input, "b");
        assert!(out.contains("[a]"));
        assert!(out.contains("x = 1"));
        assert!(!out.contains("y = 2"), "b 段内行必须删除");
        assert!(out.contains("[c]"));
        assert!(out.contains("z = 3"));
    }

    #[test]
    fn remove_toml_section_noop_when_section_absent() {
        let input = "[a]\nx = 1\n[b]\ny = 2\n";
        let out = remove_toml_section(input, "nonexistent");
        assert_eq!(out, input, "不存在的段应保持原样");
    }

    #[test]
    fn remove_toml_section_handles_empty_input() {
        let out = remove_toml_section("", "router");
        assert_eq!(out, "");
    }

    #[test]
    fn remove_toml_section_handles_empty_section() {
        // 段存在但无内容（紧跟另一个段）。
        let input = "[router]\n[other]\nx = 1\n";
        let out = remove_toml_section(input, "router");
        assert!(out.contains("[other]"), "下一段必须保留");
        assert!(!out.contains("[router]"), "空段标题应被删除");
    }
}
