use super::interaction::{confirm, read_line, select};

/// 子菜单 1：列出/管理模型（含交互式添加：填→查→测→预览）。
pub(crate) async fn manage_models(config: &dtcloud_code_config::Config) -> anyhow::Result<()> {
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
            // 交互式一次性查询：无上层取消源，用永不取消的令牌
            // （进程级 Ctrl-C 由 CLI 入口处理）。
            &tokio_util::sync::CancellationToken::new(),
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
            compat: entry.compat.clone(),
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
        compat: None,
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
