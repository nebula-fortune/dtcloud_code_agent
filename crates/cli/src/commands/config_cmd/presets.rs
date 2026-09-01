use super::interaction::{confirm, read_line, select};

/// 子菜单 4：更新 preset 能力卡覆盖文件。
///
/// 展示当前覆盖文件状态（本地内置 vs 覆盖差异），支持：
/// - 从远程 URL 拉取最新覆盖（解决供应商更新模型导致 preset 过时）
/// - 查看覆盖文件内容
/// - 清空覆盖（回退到代码内置 preset）
pub(crate) async fn update_preset_overrides() {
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
    let current = match tokio::fs::read_to_string(&path).await {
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
            match tokio::fs::read_to_string(&path).await {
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
