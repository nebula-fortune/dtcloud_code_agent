use super::interaction::{read_line, select};

/// 子菜单 2：路由预览——输入 prompt，展示能力漏斗会选哪个模型。
pub(crate) fn route_preview(config: &dtcloud_code_config::Config) {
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
pub(crate) fn calibration_report() -> anyhow::Result<()> {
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

