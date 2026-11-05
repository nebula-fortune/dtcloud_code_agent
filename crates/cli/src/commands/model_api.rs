//! 模型/Provider 配置 HTTP API（`/api/model/*`）——WebUI 设置中心「模型」分区后端。
//!
//! 与 desktop 端 Tauri 命令（`desktop/src-tauri/src/commands/config.rs`）语义一一对应：
//! get / set / switch 三端点共享同一套「掩码只读 + toml_edit 保注释写回 + 切换热替换」
//! 逻辑，两端的设置组件（shared-ui `SettingsModelSection`）因此可以按同一份
//! ModelTransport 契约分别接 HTTP 与 Tauri。
//!
//! 安全要点：
//! - 明文 api_key 永不出后端——GET 返回「首4位 + **** + 尾4位」掩码；
//! - POST 收到的 apiKey 若仍是掩码值（含 `****` 标记，密钥字符集不含 `*`），
//!   从现有配置回填真实 key，绝不把掩码当真值落盘；
//! - 写回基底来自 `load_user_layer`——env 探测条目（携带明文 key）与内置免费
//!   通道注入条目遵守「绝不落盘」约定；
//! - `[[providers]]` 用 toml_edit 结构化读写，保留用户文件里的注释和未知段落
//!   （[tools]/[permissions] 等），损坏的 TOML 直接报错而不是静默改坏。

use crate::commands::serve::{internal_api_error, ApiError, AppState};
use axum::extract::State;
use std::path::PathBuf;
use std::sync::Arc;

/// ApiError 的 JSON 形态（`(StatusCode, Json<Value>)` 别名）需要 String 错误
/// 消息上下文化；本模块的纯函数统一返回 `Result<_, String>`，handler 处再包装。
type ApiResult<T> = Result<T, ApiError>;

// ────────────────────────────── 掩码 ──────────────────────────────

/// 明文 key 掩码为「首4位 + **** + 尾4位」（如 `sk-ab****wxyz`）；≤8 字符的
/// 短 key 整体掩码为 "****"（首末即暴露过半）。空串原样返回（表示未配置）。
fn mask_api_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() > 8 {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}****{tail}")
    } else {
        "****".to_string()
    }
}

/// 由已加载配置生成 GET 响应的 providers 数组。
///
/// `apiKeyResolved`：provider 既没存明文 key、但配了 env 时，实际能否从环境
/// 读到 key——让前端能显示"已从环境变量自动识别"而不必让用户手动粘贴。
fn providers_json(config: &dtcloud_code_config::Config) -> Vec<serde_json::Value> {
    config
        .providers
        .iter()
        .map(|p| {
            let has_plain = !p.api_key.is_empty();
            let env_resolved = !p.api_key_env.is_empty()
                && std::env::var(&p.api_key_env)
                    .map(|v| !v.is_empty())
                    .unwrap_or(false);
            serde_json::json!({
                "name": p.name,
                "kind": p.kind,
                "apiKey": if has_plain { mask_api_key(&p.api_key) } else { String::new() },
                "apiKeyEnv": p.api_key_env,
                "apiKeyResolved": has_plain || env_resolved,
                "baseUrl": p.base_url,
                "model": p.model,
                "models": p.models,
                "contextWindow": p.context_window,
                "thinking": p.thinking,
            })
        })
        .collect()
}

// ────────────────────────────── 写回 ──────────────────────────────

/// 用户层 config.toml 路径（`~/.dtcloud-code/config.toml`）。
/// home 解析与 config crate 的 `load_or_auto` 读取路径保持一致
/// （`core::util::home_dir`：$HOME 优先，Windows 回退 %USERPROFILE%）。
fn user_config_path() -> Result<PathBuf, String> {
    let home = dtcloud_code_core::util::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();
    if home.is_empty() {
        return Err("无法确定用户主目录（$HOME / %USERPROFILE% 均未设置）".into());
    }
    Ok(PathBuf::from(home)
        .join(".dtcloud-code")
        .join("config.toml"))
}

/// 将 provider 配置写入 config.toml（toml_edit 往返保留注释/格式/未知字段；
/// 现有文件损坏时报错，不静默改坏）。
fn write_config_toml(default_model: &str, providers: &[serde_json::Value]) -> Result<(), String> {
    let config_path = user_config_path()?;
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }

    // 读取现有配置（保留 tools/permissions 等其他字段）
    let existing = if config_path.exists() {
        std::fs::read_to_string(&config_path).unwrap_or_default()
    } else {
        String::new()
    };

    let content = render_config_toml(&existing, default_model, providers)?;
    std::fs::write(&config_path, content).map_err(|e| format!("写入配置失败: {e}"))?;
    Ok(())
}

/// 在现有 TOML 文本上更新 `default_model` 与 `[[providers]]`，返回完整新文本。
fn render_config_toml(
    existing: &str,
    default_model: &str,
    providers: &[serde_json::Value],
) -> Result<String, String> {
    let mut doc = existing
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("解析现有配置失败: {e}"))?;

    doc["default_model"] = toml_edit::value(default_model);
    doc["providers"] = build_providers_item(providers);

    Ok(doc.to_string())
}

/// 由前端传来的 provider JSON 列表构建 TOML `[[providers]]` 数组。
/// 跳过空 / 掩码（含 "****" 标记）的 api_key，避免把掩码当真 key 落盘。
fn build_providers_item(providers: &[serde_json::Value]) -> toml_edit::Item {
    let mut aot = toml_edit::ArrayOfTables::new();
    for p in providers {
        let mut t = toml_edit::Table::new();
        t["name"] = toml_edit::value(p["name"].as_str().unwrap_or(""));
        t["kind"] = toml_edit::value(p["kind"].as_str().unwrap_or("openai"));
        t["base_url"] = toml_edit::value(p["baseUrl"].as_str().unwrap_or(""));

        let model = p["model"].as_str().unwrap_or("");
        if !model.is_empty() {
            t["model"] = toml_edit::value(model);
        }
        let api_key = p["apiKey"].as_str().unwrap_or("");
        if !api_key.is_empty() && !api_key.contains("****") {
            t["api_key"] = toml_edit::value(api_key);
        }
        // 环境变量名（如 DEEPSEEK_API_KEY）：保留写入，避免下次启动丢配置
        let api_key_env = p["apiKeyEnv"].as_str().unwrap_or("");
        if !api_key_env.is_empty() {
            t["api_key_env"] = toml_edit::value(api_key_env);
        }
        let models = p["models"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !models.is_empty() {
            let mut arr = toml_edit::Array::new();
            for m in models {
                arr.push(m.as_str());
            }
            t["models"] = toml_edit::value(arr);
        }
        if let Some(cw) = p["contextWindow"].as_u64() {
            if cw > 0 {
                t["context_window"] = toml_edit::value(cw as i64);
            }
        }
        if let Some(thinking) = p["thinking"].as_str() {
            if !thinking.is_empty() {
                t["thinking"] = toml_edit::value(thinking);
            }
        }
        aot.push(t);
    }
    toml_edit::Item::ArrayOfTables(aot)
}

/// 全量写回用户层配置（`Config` → toml；保留 tools/permissions 等全部字段）。
/// 基底必须来自 `load_user_layer`——禁止直接落盘 `load_or_auto` 的内存态。
fn write_full_user_config(config: &dtcloud_code_config::Config) -> Result<(), String> {
    let config_path = user_config_path()?;
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let content = toml::to_string_pretty(config).map_err(|e| format!("序列化配置失败: {e}"))?;
    std::fs::write(&config_path, content).map_err(|e| format!("写入配置失败: {e}"))?;
    Ok(())
}

// ────────────────────────────── handlers ──────────────────────────────

/// `GET /api/model/config` → `{defaultModel, activeModel, providers[]}`。
///
/// activeModel 与 desktop 端一致取 `config.default_model`（本项目的
/// default_model 语义就是"默认 provider 名"，如 `deepseek-flash`）。
pub async fn get_model_config_handler(
    _state: State<AppState>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let json = tokio::task::spawn_blocking(|| -> Result<_, String> {
        let config = dtcloud_code_config::loader::load_or_auto(None);
        Ok(serde_json::json!({
            "defaultModel": config.default_model,
            "activeModel": config.default_model,
            "providers": providers_json(&config),
        }))
    })
    .await
    .map_err(|e| internal_api_error("读取模型配置任务异常", e))?
    .map_err(|e| internal_api_error("读取模型配置失败", e))?;
    Ok(axum::Json(json))
}

/// `POST /api/model/config` body `{defaultModel, providers[]}` → 全量保存。
///
/// 掩码回填：前端把 GET 拿到的掩码 apiKey 原样传回时，从现有配置按 provider
/// 名回填真实 key / env 名，避免掩码落盘清掉既有密钥。内置免费通道由运行时
/// 动态注入（绝不落盘），保存时剔除；下次加载注入照常生效，设置面板仍能看到。
pub async fn set_model_config_handler(
    _state: State<AppState>,
    axum::Json(body): axum::Json<serde_json::Value>,
) -> ApiResult<axum::Json<serde_json::Value>> {
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut providers = body["providers"].as_array().cloned().unwrap_or_default();
        let default_model = body["defaultModel"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                providers
                    .first()
                    .and_then(|p| p["name"].as_str().map(String::from))
            })
            .unwrap_or_default();

        let existing = dtcloud_code_config::loader::load_or_auto(None);
        let existing_keys: std::collections::HashMap<String, String> = existing
            .providers
            .iter()
            .map(|p| (p.name.clone(), p.api_key.clone()))
            .collect();
        let existing_envs: std::collections::HashMap<String, String> = existing
            .providers
            .iter()
            .map(|p| (p.name.clone(), p.api_key_env.clone()))
            .collect();
        for p in providers.iter_mut() {
            let masked = p["apiKey"]
                .as_str()
                .map(|s| s.is_empty() || s.contains("****"))
                .unwrap_or(true);
            if masked {
                if let Some(name) = p["name"].as_str() {
                    if let Some(real_key) = existing_keys.get(name) {
                        if !real_key.is_empty() {
                            p["apiKey"] = serde_json::Value::from(real_key.clone());
                        }
                    }
                }
            }
            if p["apiKeyEnv"]
                .as_str()
                .map(|s| s.is_empty())
                .unwrap_or(true)
            {
                if let Some(name) = p["name"].as_str() {
                    if let Some(env) = existing_envs.get(name) {
                        if !env.is_empty() {
                            p["apiKeyEnv"] = serde_json::Value::from(env.clone());
                        }
                    }
                }
            }
        }

        // 内置免费通道由运行时动态注入（绝不落盘），列表保存时剔除。
        providers.retain(|p| {
            p["name"].as_str() != Some(dtcloud_code_config::BUILTIN_FREE_PROVIDER_NAME)
        });

        write_config_toml(&default_model, &providers)
    })
    .await
    .map_err(|e| internal_api_error("保存模型配置任务异常", e))?
    .map_err(|e| internal_api_error("保存模型配置失败", e))?;
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

/// `POST /api/model/switch` body `{"model": "provider-name" | "provider/model"}`。
///
/// 流程（与 desktop `switch_model` 一致）：
/// 1. 解析目标 provider / 模型（支持大小写不敏感的 provider 名或兄弟模型名）；
/// 2. fail-fast——目标 provider 构造失败（如选了无 key 的预置模板）则不落盘、
///    不热切换，直接把原因返回给前端；
/// 3. 写回用户层配置（`load_user_layer` 基底，免费通道写净化形态）；
/// 4. **热切换**（serve 特有，desktop 靠 `model-changed` 事件重建）：重走
///    `build_provider_with_fallback` 构建新 provider（含降级链/免费通道设备
///    身份注入），写入共享 provider cell（新会话 + 面板复用点），并把池内
///    既有会话逐个 `set_provider`——当前轮次结束后下一条消息即走新模型。
pub async fn switch_model_handler(
    state: State<AppState>,
    axum::Json(body): axum::Json<serde_json::Value>,
) -> ApiResult<axum::Json<serde_json::Value>> {
    let model_name = body["model"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| internal_api_error("切换模型失败", "缺少 model 字段"))?
        .to_string();

    // 阶段 1+2+3+4a 全部在 blocking 线程完成（config 读写 + provider 构建）。
    let (message, new_provider) = tokio::task::spawn_blocking(
        move || -> Result<(String, Arc<dyn dtcloud_code_core::provider::Provider>), String> {
            let mut config = dtcloud_code_config::loader::load_or_auto(None);

            let (provider_name, model_id) = if let Some((p, m)) = model_name.split_once('/') {
                (p.to_string(), Some(m.to_string()))
            } else {
                let found_provider = config
                    .providers
                    .iter()
                    .find(|p| p.name.to_lowercase() == model_name.to_lowercase());
                if let Some(p) = found_provider {
                    (p.name.clone(), None)
                } else {
                    let mut found = None;
                    for p in &config.providers {
                        if p.models
                            .iter()
                            .any(|m| m.to_lowercase() == model_name.to_lowercase())
                        {
                            found = Some((p.name.clone(), Some(model_name.clone())));
                            break;
                        }
                        if p.model.to_lowercase() == model_name.to_lowercase() {
                            found = Some((p.name.clone(), Some(model_name.clone())));
                            break;
                        }
                    }
                    match found {
                        Some((name, model)) => (name, model),
                        None => {
                            let available: Vec<String> = config
                                .providers
                                .iter()
                                .flat_map(|p| {
                                    let mut names = vec![p.name.clone()];
                                    if !p.model.is_empty() {
                                        names.push(p.model.clone());
                                    }
                                    names.extend(p.models.iter().cloned());
                                    names
                                })
                                .collect();
                            return Err(format!(
                                "未找到模型 '{model_name}'. 可用: {}",
                                available.join(", ")
                            ));
                        }
                    }
                }
            };

            if let Some(model_id) = &model_id {
                if let Some(provider) = config
                    .providers
                    .iter_mut()
                    .find(|p| p.name == provider_name)
                {
                    provider.model = model_id.clone();
                }
            }

            // fail-fast：目标 provider 构造失败（如选了无 key 的预置模板）则
            // 不落盘、不重建，直接把原因返回给前端。
            let target_entry = config
                .providers
                .iter()
                .find(|p| p.name == provider_name)
                .ok_or_else(|| format!("未找到 provider '{provider_name}'"))?;
            let probe_cfg = dtcloud_code_core::provider::provider_config_from_entry(target_entry);
            if let Err(e) = dtcloud_code_core::provider::new_provider(probe_cfg) {
                return Err(format!("目标 provider 不可用: {e}"));
            }

            // ── 写回走用户文件层（load → modify → save）──
            let mut persist = dtcloud_code_config::load_user_layer();
            if let Some(model_id) = &model_id {
                if let Some(provider) = persist
                    .providers
                    .iter_mut()
                    .find(|p| p.name == provider_name)
                {
                    provider.model = model_id.clone();
                }
            }
            persist.default_model = provider_name.clone();
            // 目标是内置免费通道且用户层尚未固化：写入净化形态（设备身份由
            // 装配时动态注入），下次加载同名条目存在，注入自动跳过。
            if provider_name == dtcloud_code_config::BUILTIN_FREE_PROVIDER_NAME
                && !persist.providers.iter().any(|p| p.name == provider_name)
            {
                persist
                    .providers
                    .push(dtcloud_code_config::free_channel_persisted_entry(None));
            }
            write_full_user_config(&persist)?;

            // 构建新 provider：重走启动装配同款链路（含 FallbackProvider 降级
            // 链与免费通道设备身份注入），避免裸 new_provider 漏注入。
            let fresh = dtcloud_code_config::loader::load_or_auto(None);
            let (provider, _) =
                dtcloud_code_core::provider_fallback::build_provider_with_fallback(&fresh)
                    .map_err(|e| format!("provider init failed: {e}"))?;

            let display_model = model_id.unwrap_or_else(|| {
                config
                    .providers
                    .iter()
                    .find(|p| p.name == provider_name)
                    .map(|p| p.model.clone())
                    .unwrap_or_default()
            });
            Ok((
                format!("已切换到: {provider_name}/{display_model}"),
                provider,
            ))
        },
    )
    .await
    .map_err(|e| internal_api_error("切换模型任务异常", e))?
    .map_err(|e| internal_api_error("切换模型失败", e))?;

    // 阶段 4b（异步侧）：热替换——共享 cell（新会话工厂 + 面板）+ 池内既有会话。
    *state.provider.write().unwrap_or_else(|e| e.into_inner()) = Arc::clone(&new_provider);
    state.manager.swap_provider(new_provider).await;

    Ok(axum::Json(serde_json::json!({ "message": message })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_api_key_shows_head_and_tail() {
        assert_eq!(mask_api_key("sk-abcdef1234567890"), "sk-a****7890");
        // ≤8 字符的短 key 泄露首末即暴露过半，整体掩码
        assert_eq!(mask_api_key("12345678"), "****");
        assert_eq!(mask_api_key("short"), "****");
    }

    #[test]
    fn build_providers_item_renders_full_block() {
        // 模拟前端 set 传来的 provider 结构。
        let providers = vec![serde_json::json!({
            "name": "deepseek",
            "kind": "openai",
            "baseUrl": "https://api.deepseek.com",
            "model": "deepseek-chat",
            "apiKey": "sk-test-123",
            "models": ["deepseek-chat", "deepseek-reasoner"],
        })];
        let out = render_config_toml("", "deepseek", &providers).unwrap();
        assert!(out.contains("[[providers]]"), "缺 [[providers]] 头: {out}");
        assert!(out.contains("name = \"deepseek\""), "name 行错误: {out}");
        assert!(out.contains("base_url = \"https://api.deepseek.com\""));
        assert!(
            out.contains("api_key = \"sk-test-123\""),
            "api_key 未写入: {out}"
        );
        assert!(
            out.contains("\"deepseek-chat\", \"deepseek-reasoner\""),
            "models 列表错误: {out}"
        );
    }

    #[test]
    fn build_providers_item_skips_masked_key() {
        // 前端回传掩码值（"****" 或 "sk-a****7890" 首末形式）时不应写 api_key
        // （避免把掩码当真 key 落盘）。
        for masked in ["****", "sk-a****7890"] {
            let providers = vec![serde_json::json!({
                "name": "deepseek",
                "kind": "openai",
                "baseUrl": "https://api.deepseek.com",
                "model": "deepseek-chat",
                "apiKey": masked,
            })];
            let out = render_config_toml("", "deepseek", &providers).unwrap();
            assert!(!out.contains("api_key"), "掩码 key 不应写入: {out}");
        }
    }

    #[test]
    fn render_config_toml_preserves_comments_and_other_sections() {
        // 含注释、注释掉的 default_model、以及 [tools]/[permissions] 段落的配置，
        // 写入后注释与无关段落必须保留，目标键被正确更新。
        let existing = r#"# 顶部用户注释
default_model = "old"

[[providers]]
name = "old"
kind = "openai"
base_url = "https://old.example.com"

# tools 段注释（下方注释行含 default_model 字样，旧实现会误改）
[tools]
# default_model = "commented-out"
shell = true

[permissions]
allow_all = false
"#;
        let providers = vec![serde_json::json!({
            "name": "deepseek",
            "kind": "openai",
            "baseUrl": "https://api.deepseek.com",
            "model": "deepseek-chat",
            "apiKey": "sk-new-key",
            "apiKeyEnv": "DEEPSEEK_API_KEY",
            "models": ["deepseek-chat"],
            "contextWindow": 64000,
            "thinking": "low",
        })];
        let out = render_config_toml(existing, "deepseek", &providers).unwrap();

        // 注释与无关段落保留
        assert!(out.contains("# 顶部用户注释"), "顶部注释丢失: {out}");
        assert!(out.contains("# tools 段注释"), "tools 注释丢失: {out}");
        assert!(
            out.contains("# default_model = \"commented-out\""),
            "注释行被误改: {out}"
        );
        assert!(out.contains("[tools]"), "tools 段丢失: {out}");
        assert!(out.contains("shell = true"), "tools 段内容丢失: {out}");
        assert!(out.contains("[permissions]"), "permissions 段丢失: {out}");
        // 旧 provider 被整体替换
        assert!(
            !out.contains("old.example.com"),
            "旧 provider 未替换: {out}"
        );

        // 结构化解析回读：键值落在正确位置
        let doc = out.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(doc["default_model"].as_str(), Some("deepseek"));
        assert_eq!(doc["tools"]["shell"].as_bool(), Some(true));
        assert_eq!(doc["permissions"]["allow_all"].as_bool(), Some(false));
        let arr = doc["providers"]
            .as_array_of_tables()
            .expect("providers 应为表数组");
        assert_eq!(arr.len(), 1);
        let p = arr.get(0).unwrap();
        assert_eq!(p["name"].as_str(), Some("deepseek"));
        assert_eq!(p["api_key"].as_str(), Some("sk-new-key"));
        assert_eq!(p["api_key_env"].as_str(), Some("DEEPSEEK_API_KEY"));
        assert_eq!(p["context_window"].as_integer(), Some(64000));
        assert_eq!(p["thinking"].as_str(), Some("low"));
    }

    #[test]
    fn render_config_toml_rejects_broken_toml() {
        // 现有文件损坏时返回错误，而不是静默改坏配置。
        let err = render_config_toml("default_model = [unclosed", "x", &[]).unwrap_err();
        assert!(err.contains("解析现有配置失败"), "错误信息不符: {err}");
    }

    #[test]
    fn write_config_toml_appends_providers_on_first_write() {
        // 首次写入：config.toml 原本不存在 [[providers]]，应追加完整块。
        // 用临时 HOME 隔离，避免污染真实配置。
        let tmp = tempfile::TempDir::new().unwrap();
        // SAFETY: 测试隔离，保存恢复。
        let prev_home = std::env::var_os("HOME");
        let prev_userprofile = std::env::var_os("USERPROFILE");
        unsafe {
            std::env::set_var("HOME", tmp.path());
            std::env::remove_var("USERPROFILE");
        }
        let providers = vec![serde_json::json!({
            "name": "deepseek",
            "kind": "openai",
            "baseUrl": "https://api.deepseek.com",
            "model": "deepseek-chat",
            "apiKey": "sk-real-key",
        })];
        let result = write_config_toml("deepseek", &providers);
        // 恢复环境变量
        unsafe {
            if let Some(h) = prev_home {
                std::env::set_var("HOME", h);
            }
            if let Some(u) = prev_userprofile {
                std::env::set_var("USERPROFILE", u);
            }
        }
        assert!(result.is_ok(), "write_config_toml 失败: {:?}", result.err());
        let written =
            std::fs::read_to_string(tmp.path().join(".dtcloud-code/config.toml")).unwrap();
        assert!(
            written.contains("default_model = \"deepseek\""),
            "缺 default_model: {written}"
        );
        assert!(
            written.contains("[[providers]]"),
            "缺 providers 块: {written}"
        );
        assert!(
            written.contains("api_key = \"sk-real-key\""),
            "缺 api_key: {written}"
        );
    }
}
