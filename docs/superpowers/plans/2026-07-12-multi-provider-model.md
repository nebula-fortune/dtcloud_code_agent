# Multi-Provider & Multi-Model Management Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Allow users to manage multiple AI providers (DeepSeek, OpenAI, Claude, etc.), each with multiple models, and switch between them from the desktop UI with persistent selection.

**Architecture:** Extend the existing Tauri backend commands to return full provider+model data and persist the active model selection. Rebuild `SettingsPanel` into a multi-provider management UI with provider CRUD and per-provider model selection. Update TitleBar to display the actual active model.

**Tech Stack:** Rust (Tauri commands), React 18, TypeScript 5, Tailwind CSS 3

## Global Constraints

- `noUnusedLocals: true` in both tsconfigs
- Tauri `invoke()` auto-converts camelCase ↔ snake_case
- `decorations: false` (custom TitleBar)
- Design tokens from `packages/design-tokens/`
- Branch: `master`

---

## Current Architecture (for reference)

```
config.toml:
  default_model = "deepseek"          ← matched against provider NAME
  [[providers]]
    name = "deepseek"                 ← provider identifier
    kind = "openai"                   ← factory type
    model = "deepseek-chat"           ← default model ID sent to API
    models = ["deepseek-coder", ...]  ← additional models (shown in /model CLI)
    base_url = "https://api.deepseek.com"
    api_key = "sk-..."
```

**Key insight:** `default_model` matches provider **name**, not model name. The actual model sent to API is `ProviderEntry.model` or `agent.model_override`.

---

### Task 1: Backend — Extend `get_model_config` to return full provider data

**Files:**
- Modify: `desktop/src-tauri/src/commands/all.rs:286-302`
- Modify: `desktop/src/lib/tauri.ts:187-191`

**Interfaces:**
- Consumes: `Config.providers` (from `dtcloud_code_config`)
- Produces: `get_model_config` returns `{ defaultModel, activeModel, providers: [{ name, kind, baseUrl, apiKey, model, models }] }`

- [ ] **Step 1: Update `get_model_config` in `all.rs`**

Replace the existing function (lines 286-302) with:

```rust
/// 获取模型配置（完整版：包含每个 provider 的 models 列表）。
#[tauri::command]
pub async fn get_model_config() -> Result<serde_json::Value, String> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    let providers: Vec<serde_json::Value> = config.providers.iter().map(|p| {
        serde_json::json!({
            "name": p.name,
            "kind": p.kind,
            "apiKey": if p.api_key.is_empty() { String::new() } else { "****".to_string() },
            "baseUrl": p.base_url,
            "model": p.model,
            "models": p.models,
        })
    }).collect();
    Ok(serde_json::json!({
        "defaultModel": config.default_model,
        "activeModel": config.default_model,
        "providers": providers,
    }))
}
```

- [ ] **Step 2: Update TypeScript type in `tauri.ts`**

In `desktop/src/lib/tauri.ts`, update the `tauriGetModelConfig` return type (line 187):

```typescript
export const tauriGetModelConfig = () =>
  invoke<{
    defaultModel: string;
    activeModel: string;
    providers: Array<{
      name: string;
      kind: string;
      baseUrl: string;
      apiKey: string;
      model: string;
      models: string[];
    }>;
  }>("get_model_config");
```

- [ ] **Step 3: Verify TypeScript compiles**

Run: `cd desktop && npx tsc --noEmit`
Expected: 0 errors

- [ ] **Step 4: Commit**

```bash
git add desktop/src-tauri/src/commands/all.rs desktop/src/lib/tauri.ts
git commit -m "feat: get_model_config returns full provider+model data"
```

---

### Task 2: Backend — Extend `set_model_config` to save multiple providers

**Files:**
- Modify: `desktop/src-tauri/src/commands/all.rs:304-321`

**Interfaces:**
- Consumes: `{ defaultModel, providers: [{ name, kind, baseUrl, apiKey, model, models }] }`
- Produces: Writes to `~/.dtcloud-code/config.toml`

- [ ] **Step 1: Add config write helper in `all.rs`**

Add this helper function before `set_model_config`:

```rust
/// 将 provider 配置写入 config.toml。
fn write_config_toml(default_model: &str, providers: &[serde_json::Value]) -> Result<(), String> {
    let config_dir = dirs::home_dir()
        .ok_or("无法获取 home 目录")?
        .join(".dtcloud-code");
    std::fs::create_dir_all(&config_dir).map_err(|e| format!("创建目录失败: {e}"))?;
    let config_path = config_dir.join("config.toml");

    // 读取现有配置（保留 tools/permissions 等其他字段）
    let mut content = if config_path.exists() {
        std::fs::read_to_string(&config_path).unwrap_or_default()
    } else {
        String::new()
    };

    // 替换或追加 default_model
    if content.contains("default_model") {
        content = regex_replace(&content, r#"default_model\s*=\s*"[^"]*""#, &format!("default_model = \"{default_model}\""));
    } else {
        content.insert_str(0, &format!("default_model = \"{default_model}\"\n\n"));
    }

    // 替换 providers 块
    let providers_block = build_providers_toml(providers);
    if content.contains("[[providers]]") {
        // 删除旧的 providers 块，插入新的
        let before_providers = content.split("[[providers]]").next().unwrap_or("").trim_end();
        content = format!("{before_providers}\n\n{providers_block}");
    } else {
        content.push_str(&format!("\n\n{providers_block}"));
    }

    std::fs::write(&config_path, content).map_err(|e| format!("写入配置失败: {e}"))?;
    Ok(())
}

fn build_providers_toml(providers: &[serde_json::Value]) -> String {
    let mut lines = Vec::new();
    for p in providers {
        let name = p["name"].as_str().unwrap_or("");
        let kind = p["kind"].as_str().unwrap_or("openai");
        let base_url = p["baseUrl"].as_str().unwrap_or("");
        let model = p["model"].as_str().unwrap_or("");
        let api_key = p["apiKey"].as_str().unwrap_or("");
        let models = p["models"].as_array().map(|a| {
            a.iter().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>()
        }).unwrap_or_default();

        lines.push(format!("[[providers]]"));
        lines.push(format!("name     = \"{name}\""));
        lines.push(format!("kind     = \"{kind}\""));
        lines.push(format!("base_url = \"{base_url}\""));
        if !model.is_empty() {
            lines.push(format!("model    = \"{model}\""));
        }
        if !api_key.is_empty() && api_key != "****" {
            lines.push(format!("api_key  = \"{api_key}\""));
        }
        if !models.is_empty() {
            lines.push(format!("models   = [{}]", models.iter().map(|m| format!("\"{m}\"")).collect::<Vec<_>>().join(", ")));
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

fn regex_replace(text: &str, pattern: &str, replacement: &str) -> String {
    let re = regex::Regex::new(pattern).unwrap_or_else(|_| regex::Regex::new("x^").unwrap());
    re.replace(text, replacement).to_string()
}
```

- [ ] **Step 2: Update `set_model_config`**

Replace the existing function:

```rust
/// 保存模型配置（支持多个 provider）。
#[tauri::command]
pub async fn set_model_config(config: serde_json::Value) -> Result<(), String> {
    let default_model = config["defaultModel"].as_str().unwrap_or("").to_string();
    let providers = config["providers"].as_array().cloned().unwrap_or_default();

    // 写入 config.toml
    write_config_toml(&default_model, &providers)?;

    // 同时设置环境变量供当前进程使用
    std::env::set_var("DTCLOUD_DEFAULT_MODEL", &default_model);
    for p in &providers {
        if let (Some(name), Some(api_key)) = (p["name"].as_str(), p["apiKey"].as_str()) {
            if !api_key.is_empty() && api_key != "****" {
                let env_key = format!("{}_API_KEY", name.to_uppercase().replace('-', "_"));
                std::env::set_var(&env_key, api_key);
            }
        }
    }
    Ok(())
}
```

- [ ] **Step 3: Add `regex` dependency if not present**

Check `desktop/src-tauri/Cargo.toml` for `regex`. If missing, add:

```toml
regex = "1"
```

- [ ] **Step 4: Verify Rust compiles**

Run: `cd desktop && cargo check`
Expected: success

- [ ] **Step 5: Commit**

```bash
git add desktop/src-tauri/src/commands/all.rs desktop/src-tauri/Cargo.toml
git commit -m "feat: set_model_config saves multiple providers to config.toml"
```

---

### Task 3: Backend — Fix `switch_model` to persist active model selection

**Files:**
- Modify: `desktop/src-tauri/src/commands/all.rs:323-338`

**Interfaces:**
- Consumes: model name string
- Produces: Updates `default_model` in config.toml

- [ ] **Step 1: Update `switch_model`**

Replace the existing function:

```rust
/// 切换当前使用的模型（持久化到 config.toml）。
#[tauri::command]
pub async fn switch_model(model_name: String) -> Result<String, String> {
    let mut config = dtcloud_code_config::loader::load_or_auto(None);

    // 支持 "provider/model" 格式（如 "deepseek/deepseek-coder"）
    let (provider_name, model_id) = if let Some((p, m)) = model_name.split_once('/') {
        (p.to_string(), Some(m.to_string()))
    } else {
        // 纯名称：先按 provider 名匹配，再按 model 名匹配
        let found_provider = config.providers.iter().find(|p| {
            p.name.to_lowercase() == model_name.to_lowercase()
        });
        if let Some(p) = found_provider {
            (p.name.clone(), None)
        } else {
            // 尝试在所有 provider 的 models 中查找
            let mut found = None;
            for p in &config.providers {
                if p.models.iter().any(|m| m.to_lowercase() == model_name.to_lowercase()) {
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
                    let available: Vec<String> = config.providers.iter().flat_map(|p| {
                        let mut names = vec![p.name.clone()];
                        if !p.model.is_empty() { names.push(p.model.clone()); }
                        names.extend(p.models.iter().cloned());
                        names
                    }).collect();
                    return Err(format!("未找到模型 '{model_name}'. 可用: {}", available.join(", ")));
                }
            }
        }
    };

    // 如果指定了具体 model，更新 provider 的 model 字段
    if let Some(model_id) = &model_id {
        if let Some(provider) = config.providers.iter_mut().find(|p| p.name == provider_name) {
            provider.model = model_id.clone();
        }
    }

    // 更新 default_model 为 provider 名称
    config.default_model = provider_name.clone();

    // 持久化
    let providers_json: Vec<serde_json::Value> = config.providers.iter().map(|p| {
        serde_json::json!({
            "name": p.name,
            "kind": p.kind,
            "baseUrl": p.base_url,
            "apiKey": p.api_key,
            "model": p.model,
            "models": p.models,
        })
    }).collect();
    write_config_toml(&config.default_model, &providers_json)?;

    let display_model = model_id.unwrap_or_else(|| config.providers.iter().find(|p| p.name == provider_name).map(|p| p.model.clone()).unwrap_or_default());
    Ok(format!("已切换到: {provider_name}/{display_model}"))
}
```

- [ ] **Step 2: Verify Rust compiles**

Run: `cd desktop && cargo check`
Expected: success

- [ ] **Step 3: Commit**

```bash
git add desktop/src-tauri/src/commands/all.rs
git commit -m "feat: switch_model persists selection to config.toml"
```

---

### Task 4: Frontend — Define shared types for provider/model data

**Files:**
- Modify: `desktop/src/types/index.ts`

**Interfaces:**
- Produces: `ProviderConfig`, `ModelConfig` types used by SettingsPanel and TitleBar

- [ ] **Step 1: Add types to `types/index.ts`**

Append these types:

```typescript
export interface ProviderConfig {
  name: string;
  kind: string;
  baseUrl: string;
  apiKey: string;
  model: string;       // 当前选中的模型 ID
  models: string[];    // 该 provider 可用的所有模型
}

export interface ModelConfig {
  defaultModel: string;  // 当前 provider 名称
  activeModel: string;   // 当前激活的模型
  providers: ProviderConfig[];
}
```

- [ ] **Step 2: Verify TypeScript compiles**

Run: `cd desktop && npx tsc --noEmit`
Expected: 0 errors

- [ ] **Step 3: Commit**

```bash
git add desktop/src/types/index.ts
git commit -m "feat: add ProviderConfig and ModelConfig types"
```

---

### Task 5: Frontend — Rebuild SettingsPanel with multi-provider UI

**Files:**
- Rewrite: `desktop/src/components/panels/SettingsPanel.tsx`

**Interfaces:**
- Consumes: `ModelConfig` type, `tauriGetModelConfig`, `tauriSetModelConfig`, `tauriSwitchModel`
- Produces: Provider list with CRUD, per-provider model selection

- [ ] **Step 1: Rewrite `SettingsPanel.tsx`**

Replace the entire file:

```tsx
import { useState, useEffect } from "react";
import { Icon } from "../common/Icons";
import { tauriGetModelConfig, tauriSetModelConfig, tauriSwitchModel } from "../../lib/tauri";
import type { ProviderConfig, ModelConfig } from "../../types";

interface Settings {
  fontSize: number;
  tabSize: number;
  wordWrap: boolean;
  minimap: boolean;
  language: string;
}

const DEFAULT_SETTINGS: Settings = {
  fontSize: 14,
  tabSize: 4,
  wordWrap: false,
  minimap: true,
  language: "zh-CN",
};

const PROVIDER_PRESETS: Record<string, { kind: string; baseUrl: string; models: string[] }> = {
  deepseek: { kind: "openai", baseUrl: "https://api.deepseek.com", models: ["deepseek-chat", "deepseek-coder", "deepseek-reasoner"] },
  openai: { kind: "openai", baseUrl: "https://api.openai.com/v1", models: ["gpt-4o", "gpt-4o-mini", "gpt-4.1", "o3"] },
  claude: { kind: "claude", baseUrl: "https://api.anthropic.com/v1", models: ["claude-sonnet-4-20250514", "claude-3-5-sonnet-20241022"] },
  qwen: { kind: "openai", baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1", models: ["qwen-max", "qwen-plus", "qwen-turbo"] },
  glm: { kind: "openai", baseUrl: "https://open.bigmodel.cn/api/paas/v4", models: ["glm-4-plus", "glm-4-flash", "glm-4v-plus"] },
};

export function SettingsPanel() {
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [modelConfig, setModelConfig] = useState<ModelConfig>({ defaultModel: "", activeModel: "", providers: [] });
  const [selectedProviderIdx, setSelectedProviderIdx] = useState(0);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    const saved = localStorage.getItem("dtcloud-settings");
    if (saved) {
      try { setSettings({ ...DEFAULT_SETTINGS, ...JSON.parse(saved) }); } catch {}
    }
    loadModelConfig();
  }, []);

  const loadModelConfig = async () => {
    try {
      const config = await tauriGetModelConfig();
      setModelConfig(config);
      if (config.providers.length > 0) {
        const idx = config.providers.findIndex((p) => p.name === config.defaultModel);
        setSelectedProviderIdx(idx >= 0 ? idx : 0);
      }
    } catch {}
  };

  const updateSettings = (key: keyof Settings, value: unknown) => {
    const next = { ...settings, [key]: value };
    setSettings(next);
    localStorage.setItem("dtcloud-settings", JSON.stringify(next));
  };

  const currentProvider = modelConfig.providers[selectedProviderIdx];

  const handleAddProvider = (presetName?: string) => {
    const preset = presetName ? PROVIDER_PRESETS[presetName] : null;
    const newProvider: ProviderConfig = {
      name: presetName || `provider-${Date.now()}`,
      kind: preset?.kind || "openai",
      baseUrl: preset?.baseUrl || "",
      apiKey: "",
      model: preset?.models[0] || "",
      models: preset?.models || [],
    };
    const next = {
      ...modelConfig,
      providers: [...modelConfig.providers, newProvider],
    };
    setModelConfig(next);
    setSelectedProviderIdx(next.providers.length - 1);
  };

  const handleDeleteProvider = (idx: number) => {
    const next = {
      ...modelConfig,
      providers: modelConfig.providers.filter((_, i) => i !== idx),
    };
    setModelConfig(next);
    setSelectedProviderIdx(Math.min(selectedProviderIdx, next.providers.length - 1));
  };

  const handleProviderChange = (field: keyof ProviderConfig, value: string | string[]) => {
    if (!currentProvider) return;
    const updated = { ...currentProvider, [field]: value };
    const providers = [...modelConfig.providers];
    providers[selectedProviderIdx] = updated;
    setModelConfig({ ...modelConfig, providers });
  };

  const handleModelSelect = (modelName: string) => {
    handleProviderChange("model", modelName);
  };

  const handleAddCustomModel = (modelName: string) => {
    if (!currentProvider || !modelName.trim()) return;
    if (currentProvider.models.includes(modelName.trim())) return;
    handleProviderChange("models", [...currentProvider.models, modelName.trim()]);
  };

  const saveConfig = async () => {
    setSaving(true);
    setTestResult("");
    try {
      // 如果当前 provider 有 apiKey 且不是掩码，传给 set_model_config
      const providers = modelConfig.providers.map((p) => ({
        ...p,
        apiKey: p.apiKey === "****" ? "" : p.apiKey, // 掩码不传回
      }));
      await tauriSetModelConfig({
        defaultModel: modelConfig.defaultModel || (providers[0]?.name ?? ""),
        providers,
      });
      setTestResult("✓ 配置已保存");
    } catch (e) {
      setTestResult(`✗ 保存失败: ${e}`);
    } finally {
      setSaving(false);
    }
  };

  const handleSwitchModel = async () => {
    if (!currentProvider) return;
    setTesting(true);
    setTestResult("");
    try {
      const result = await tauriSwitchModel(`${currentProvider.name}/${currentProvider.model}`);
      setTestResult(`✓ ${result}`);
    } catch (e) {
      setTestResult(`✗ ${e}`);
    } finally {
      setTesting(false);
    }
  };

  const handleSetDefault = () => {
    if (!currentProvider) return;
    setModelConfig({ ...modelConfig, defaultModel: currentProvider.name });
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="settings" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">设置</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4 space-y-6">
        {/* Editor settings */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">编辑器</h3>
          <div className="space-y-2">
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">字体大小</span>
              <input type="number" value={settings.fontSize}
                onChange={(e) => updateSettings("fontSize", parseInt(e.target.value) || 14)}
                className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Tab 大小</span>
              <input type="number" value={settings.tabSize}
                onChange={(e) => updateSettings("tabSize", parseInt(e.target.value) || 4)}
                className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">自动换行</span>
              <input type="checkbox" checked={settings.wordWrap}
                onChange={(e) => updateSettings("wordWrap", e.target.checked)} />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">小地图</span>
              <input type="checkbox" checked={settings.minimap}
                onChange={(e) => updateSettings("minimap", e.target.checked)} />
            </label>
          </div>
        </section>

        {/* AI Provider/Model settings */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">AI 模型</h3>

          {/* Provider list */}
          <div className="mb-3">
            <div className="flex items-center justify-between mb-2">
              <span className="text-xs text-muted">Provider 列表</span>
              <div className="flex gap-1">
                {Object.keys(PROVIDER_PRESETS).map((name) => (
                  <button key={name} onClick={() => handleAddProvider(name)}
                    className="px-1.5 py-0.5 text-xs rounded border border-border text-muted hover:text-content hover:border-primary transition-colors"
                    title={`添加 ${name}`}>
                    +{name}
                  </button>
                ))}
                <button onClick={() => handleAddProvider()}
                  className="px-1.5 py-0.5 text-xs rounded border border-border text-muted hover:text-content hover:border-primary transition-colors">
                  +自定义
                </button>
              </div>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {modelConfig.providers.map((p, idx) => (
                <button key={p.name} onClick={() => setSelectedProviderIdx(idx)}
                  className={`px-2 py-1 text-xs rounded border transition-colors flex items-center gap-1.5 ${
                    idx === selectedProviderIdx
                      ? "border-primary text-white"
                      : "border-border text-muted hover:text-content hover:border-primary"
                  }`}
                  style={idx === selectedProviderIdx ? { background: "var(--color-primary)" } : undefined}>
                  {p.name}
                  {modelConfig.defaultModel === p.name && (
                    <span className="text-[10px] opacity-70">(默认)</span>
                  )}
                  <button onClick={(e) => { e.stopPropagation(); handleDeleteProvider(idx); }}
                    className="ml-1 opacity-50 hover:opacity-100">
                    <Icon name="close" size={10} />
                  </button>
                </button>
              ))}
              {modelConfig.providers.length === 0 && (
                <span className="text-xs text-muted">点击上方按钮添加 Provider</span>
              )}
            </div>
          </div>

          {/* Selected provider details */}
          {currentProvider && (
            <div className="space-y-2 p-3 rounded border border-border bg-surface-2">
              <label className="flex items-center gap-3 text-sm">
                <span className="w-20 text-content-2">名称</span>
                <input value={currentProvider.name} onChange={(e) => handleProviderChange("name", e.target.value)}
                  className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
              </label>
              <label className="flex items-center gap-3 text-sm">
                <span className="w-20 text-content-2">类型</span>
                <select value={currentProvider.kind} onChange={(e) => handleProviderChange("kind", e.target.value)}
                  className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm">
                  <option value="openai">OpenAI Compatible</option>
                  <option value="claude">Claude (Anthropic)</option>
                </select>
              </label>
              <label className="flex items-center gap-3 text-sm">
                <span className="w-20 text-content-2">Base URL</span>
                <input value={currentProvider.baseUrl} onChange={(e) => handleProviderChange("baseUrl", e.target.value)}
                  className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
              </label>
              <label className="flex items-center gap-3 text-sm">
                <span className="w-20 text-content-2">API Key</span>
                <input type="password" value={currentProvider.apiKey}
                  onChange={(e) => handleProviderChange("apiKey", e.target.value)}
                  placeholder="sk-..."
                  className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
              </label>

              {/* Model selection */}
              <div className="mt-3">
                <span className="text-xs text-muted mb-2 block">选择模型：</span>
                <div className="flex flex-wrap gap-1.5 mb-2">
                  {currentProvider.models.map((m) => (
                    <button key={m} onClick={() => handleModelSelect(m)}
                      className={`px-2 py-1 text-xs rounded border transition-colors ${
                        currentProvider.model === m
                          ? "border-primary text-white"
                          : "border-border text-muted hover:text-content hover:border-primary"
                      }`}
                      style={currentProvider.model === m ? { background: "var(--color-primary)" } : undefined}>
                      {m}
                    </button>
                  ))}
                </div>
                <div className="flex gap-2">
                  <input id="custom-model" placeholder="添加自定义模型..."
                    className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
                  <button onClick={() => {
                    const input = document.getElementById("custom-model") as HTMLInputElement;
                    if (input?.value) { handleAddCustomModel(input.value); input.value = ""; }
                  }}
                    className="px-2 py-1 text-xs rounded border border-border text-muted hover:text-content">
                    添加
                  </button>
                </div>
              </div>

              {/* Actions */}
              <div className="flex items-center gap-2 mt-3 pt-3 border-t border-border">
                <button onClick={handleSetDefault}
                  className={`px-3 py-1 rounded text-xs border transition-colors ${
                    modelConfig.defaultModel === currentProvider.name
                      ? "border-primary text-primary bg-primary/10"
                      : "border-border text-muted hover:text-content"
                  }`}>
                  {modelConfig.defaultModel === currentProvider.name ? "✓ 当前默认" : "设为默认"}
                </button>
                <button onClick={saveConfig} disabled={saving}
                  className="px-3 py-1 text-white rounded text-xs disabled:opacity-50"
                  style={{ background: "var(--color-primary)" }}>
                  {saving ? "保存中..." : "保存配置"}
                </button>
                <button onClick={handleSwitchModel} disabled={testing}
                  className="px-3 py-1 text-white rounded text-xs disabled:opacity-50"
                  style={{ background: "var(--color-success, #10b981)" }}>
                  {testing ? "切换中..." : "切换到此模型"}
                </button>
                {testResult && (
                  <span className={`text-xs ${testResult.startsWith("✓") ? "text-success" : ""}`}
                    style={!testResult.startsWith("✓") ? { color: "var(--color-danger)" } : undefined}>
                    {testResult}
                  </span>
                )}
              </div>
            </div>
          )}
        </section>

        {/* Interface */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">界面</h3>
          <label className="flex items-center gap-3 text-sm">
            <span className="w-24 text-content-2">语言</span>
            <select value={settings.language} onChange={(e) => updateSettings("language", e.target.value)}
              className="px-2 py-1 bg-base border border-border rounded text-content text-sm">
              <option value="zh-CN">简体中文</option>
              <option value="en-US">English</option>
            </select>
          </label>
        </section>
      </div>
    </div>
  );
}
```

- [ ] **Step 2: Verify TypeScript compiles**

Run: `cd desktop && npx tsc --noEmit`
Expected: 0 errors

- [ ] **Step 3: Verify Vite builds**

Run: `cd desktop && npx vite build`
Expected: success

- [ ] **Step 4: Commit**

```bash
git add desktop/src/components/panels/SettingsPanel.tsx
git commit -m "feat: rebuild SettingsPanel with multi-provider management UI"
```

---

### Task 6: Frontend — Update TitleBar to show actual active model

**Files:**
- Modify: `desktop/src/components/layout/TitleBar.tsx:19-34`

**Interfaces:**
- Consumes: `ModelConfig` from `tauriGetModelConfig`
- Produces: TitleBar displays `provider/model` format

- [ ] **Step 1: Update TitleBar model display**

In `TitleBar.tsx`, update the `useEffect` that loads model config (around line 26-31):

```tsx
useEffect(() => {
  tauriGetProjectPath()
    .then((p) => { /* ... existing code ... */ })
    .catch(() => {});
  tauriGetModelConfig()
    .then((config) => {
      const provider = config.providers.find((p) => p.name === config.defaultModel);
      if (provider) {
        setCurrentModel(`${provider.name}/${provider.model}`);
      } else {
        setCurrentModel(config.defaultModel || "");
      }
    })
    .catch(() => {});
}, []);
```

- [ ] **Step 2: Verify TypeScript compiles**

Run: `cd desktop && npx tsc --noEmit`
Expected: 0 errors

- [ ] **Step 3: Commit**

```bash
git add desktop/src/components/layout/TitleBar.tsx
git commit -m "feat: TitleBar shows provider/model format"
```

---

### Task 7: Frontend — Update `/help` and InputArea with new model commands

**Files:**
- Modify: `desktop/src/hooks/useChat.ts:89-101`
- Modify: `desktop/src/components/chat/InputArea.tsx:10-19`

**Interfaces:**
- Consumes: `tauriGetModelConfig`, `tauriSwitchModel`
- Produces: `/model` command shows available providers and models

- [ ] **Step 1: Add `/model` handler in `useChat.ts`**

After the `/help` handler (around line 107), add:

```typescript
if (trimmed === "/model" || trimmed.startsWith("/model ")) {
  const args = trimmed.replace("/model", "").trim();
  if (!args) {
    // 显示当前模型和可用列表
    try {
      const config = await tauriGetModelConfig();
      const lines = config.providers.map((p) => {
        const marker = p.name === config.defaultModel ? " ●" : "";
        const models = [p.model, ...p.models.filter((m) => m !== p.model)].join(", ");
        return `- **${p.name}**${marker}: ${models}`;
      }).join("\n");
      setMessages((prev) => [...prev, {
        role: "assistant",
        content: `**当前模型:** ${config.defaultModel}\n\n**可用 Provider 及模型：**\n\n${lines}\n\n用法: \`/model <provider/model>\` 切换`,
        id: `sys-${++msgId.current}`,
      }]);
    } catch (e) {
      setMessages((prev) => [...prev, { role: "assistant", content: `获取模型信息失败: ${e}`, id: `sys-${++msgId.current}` }]);
    }
    return;
  }
  try {
    const result = await tauriSwitchModel(args);
    setMessages((prev) => [...prev, { role: "assistant", content: `✓ ${result}`, id: `sys-${++msgId.current}` }]);
  } catch (e) {
    setMessages((prev) => [...prev, { role: "assistant", content: `${e}`, id: `sys-${++msgId.current}` }]);
  }
  return;
}
```

- [ ] **Step 2: Update `/help` text**

Update the `/help` handler to reflect new commands:

```typescript
if (trimmed === "/help") {
  const helpText = `**可用命令：**

- \`/clear\` — 清空对话历史
- \`/help\` — 查看帮助信息
- \`/compact\` — 压缩对话历史（桌面端自动管理）
- \`/mode\` — 查看/切换执行模式 (plan/build/auto/yolo)
- \`/model\` — 查看/切换模型（支持 provider/model 格式）
- \`/bg <任务>\` — 后台执行任务（CLI 专属）
- \`/distill\` — 自动技能提炼（CLI 专属）
- \`/webui\` — 在浏览器中打开 WebUI
- \`/create-module <名称>\` — 创建 DTCloud 模块
- \`/delete-module <名称>\` — 删除 DTCloud 模块
- \`/list-modules\` — 列出所有 DTCloud 模块`;
  setMessages((prev) => [...prev, { role: "assistant", content: helpText, id: `sys-${++msgId.current}` }]);
  return;
}
```

- [ ] **Step 3: Add `/model` to InputArea COMMANDS**

In `InputArea.tsx`, update the `/model` entry:

```typescript
{ name: "/model", desc: "查看/切换模型（支持 provider/model 格式）", icon: "settings" as const },
```

- [ ] **Step 4: Verify TypeScript compiles**

Run: `cd desktop && npx tsc --noEmit`
Expected: 0 errors

- [ ] **Step 5: Commit**

```bash
git add desktop/src/hooks/useChat.ts desktop/src/components/chat/InputArea.tsx
git commit -m "feat: /model command supports provider/model switching"
```

---

### Task 8: Verify full build and tests

- [ ] **Step 1: TypeScript check**

Run: `cd desktop && npx tsc --noEmit`
Expected: 0 errors

- [ ] **Step 2: Vite build**

Run: `cd desktop && npx vite build`
Expected: success

- [ ] **Step 3: Rust check**

Run: `cd desktop && cargo check`
Expected: success

- [ ] **Step 4: Run all tests**

Run: `cargo test --workspace`
Expected: all tests pass

- [ ] **Step 5: Final commit if any fixes needed**

---

## Summary

| Task | What | Files |
|------|------|-------|
| 1 | `get_model_config` returns full provider+model data | `all.rs`, `tauri.ts` |
| 2 | `set_model_config` saves multiple providers to TOML | `all.rs`, `Cargo.toml` |
| 3 | `switch_model` persists selection | `all.rs` |
| 4 | Shared TypeScript types | `types/index.ts` |
| 5 | Multi-provider SettingsPanel UI | `SettingsPanel.tsx` |
| 6 | TitleBar shows `provider/model` | `TitleBar.tsx` |
| 7 | `/model` command with provider support | `useChat.ts`, `InputArea.tsx` |
| 8 | Final verification | all |
