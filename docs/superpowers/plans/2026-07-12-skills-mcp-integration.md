# Skills + MCP 集成实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将 Skills 兼容 OpenCode/Claude Code 生态 + MCP 运行时接线 + 修复 McpPanel + 实现 CLI `/skill` 命令

**Architecture:** 扩展 SkillRegistry 扫描路径兼容外部生态；新增 McpProcessManager 管理 MCP 子进程生命周期；在 build_agent_components() 中读取配置并注册 MCP 工具到 Registry；修复前端类型不匹配；补全 CLI `/skill` 处理器。

**Tech Stack:** Rust 1.88+, TypeScript/React 18, Tauri v2, serde_json, tokio, rust_embed

## Global Constraints

- 不破坏现有 1103 个测试
- 不修改 `crates/core/src/skills.rs` 的模板展开逻辑
- 不修改 `crates/plugin/src/client.rs`、`transport/`、`tool_adapter.rs` 的已有 API
- MCP 进程启动失败不影响内置工具
- 所有新代码遵循现有 code style（中文注释、snake_case）

---

## 文件结构

| 文件 | 操作 | 职责 |
|------|------|------|
| `crates/config/src/types.rs` | 修改 | 添加 `SkillCompatConfig`、`McpServersConfig` |
| `crates/config/src/loader.rs` | 修改 | 读取 `opencode.json` / `mcp.json` |
| `crates/core/src/skills.rs` | 修改 | 扩展 `load_all_from()` 扫描兼容目录 |
| `crates/plugin/src/lib.rs` | 修改 | 导出 `process` 模块 |
| `crates/plugin/src/process.rs` | 创建 | MCP 进程管理器 |
| `desktop/src-tauri/src/commands/all.rs` | 修改 | `build_agent_components()` 注册 MCP 工具 |
| `desktop/src/lib/tauri.ts` | 修改 | 修正 McpPanel 相关类型 |
| `desktop/src/components/panels/McpPanel.tsx` | 修改 | 修复 TS 类型、调整 UI |
| `crates/cli/src/commands/chat/handlers.rs` | 修改 | 添加 `/skill` 处理器 |
| `crates/cli/src/commands/chat/tui/app.rs` | 修改 | TUI `/skill` 支持 |

---

### Task 1: Config 扩展 — 添加 Skill 兼容和 MCP 配置字段

**Files:**
- Modify: `crates/config/src/types.rs:8-75` (Config struct)
- Modify: `crates/config/src/types.rs:321-348` (PluginEntry)

**Interfaces:**
- Consumes: 现有 `Config` struct
- Produces: `SkillCompatConfig`、`McpServerEntry`、更新后的 `Config`

- [ ] **Step 1: 在 types.rs 中添加 SkillCompatConfig**

在 `DistillConfig` 定义之后（line ~305）添加：

```rust
/// Skills 兼容性配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillCompatConfig {
    /// 是否扫描 .opencode/skills/ 目录
    #[serde(default = "default_true")]
    pub opencode: bool,
    /// 是否扫描 .claude/skills/ 目录
    #[serde(default = "default_true")]
    pub claude: bool,
    /// 是否扫描 .agents/skills/ 目录
    #[serde(default = "default_true")]
    pub agents: bool,
}

fn default_true() -> bool { true }

impl Default for SkillCompatConfig {
    fn default() -> Self {
        Self { opencode: true, claude: true, agents: true }
    }
}
```

- [ ] **Step 2: 添加 McpServerEntry**

在 `PluginEntry` 定义之后（line ~348）添加：

```rust
/// MCP 服务器配置（兼容 opencode.json / cursor 格式）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerEntry {
    pub name: String,
    #[serde(default = "default_stdio")]
    pub transport: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub call_timeout_seconds: Option<u64>,
}

fn default_stdio() -> String { "stdio".to_string() }
```

- [ ] **Step 3: 在 Config struct 中添加新字段**

在 `Config` struct 的 `plugins` 字段之后（line ~63）添加：

```rust
    pub plugins: Vec<PluginEntry>,
    /// Skills 兼容性配置
    #[serde(default)]
    pub skill_compat: SkillCompatConfig,
    /// MCP 服务器（从 opencode.json / mcp.json 读取）
    #[serde(default)]
    pub mcp_servers: Vec<McpServerEntry>,
```

- [ ] **Step 4: 运行 cargo check 验证编译**

Run: `cargo check 2>&1 | tail -5`
Expected: `Finished` without errors

- [ ] **Step 5: Commit**

```bash
git add crates/config/src/types.rs
git commit -m "feat(config): add SkillCompatConfig and McpServerEntry types"
```

---

### Task 2: Config 加载 — 读取 opencode.json / mcp.json

**Files:**
- Modify: `crates/config/src/loader.rs:22-60` (load function area)

**Interfaces:**
- Consumes: `Config.skill_compat`、`Config.mcp_servers` (Task 1)
- Produces: 从 JSON 文件填充的 `Config`

- [ ] **Step 1: 在 loader.rs 中添加 JSON 加载函数**

在 `merge_into()` 函数之后（line ~198）添加：

```rust
/// 从 opencode.json 或 mcp.json 读取 MCP 服务器配置
fn load_mcp_servers_from_json(project_dir: &Path) -> Vec<crate::types::McpServerEntry> {
    let json_names = ["opencode.json", "mcp.json"];
    for name in &json_names {
        let path = project_dir.join(name);
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(servers) = value.get("mcpServers").and_then(|v| v.as_object()) {
                    let mut entries = Vec::new();
                    for (name, config) in servers {
                        let command = config["command"].as_str().unwrap_or("").to_string();
                        let args: Vec<String> = config["args"]
                            .as_array()
                            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                            .unwrap_or_default();
                        let env: std::collections::HashMap<String, String> = config["env"]
                            .as_object()
                            .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|val| (k.clone(), val.to_string()))).collect())
                            .unwrap_or_default();
                        let url = config["url"].as_str().unwrap_or("").to_string();
                        let headers: std::collections::HashMap<String, String> = config["headers"]
                            .as_object()
                            .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|val| (k.clone(), val.to_string()))).collect())
                            .unwrap_or_default();
                        let call_timeout_seconds = config["callTimeoutSeconds"].as_u64();
                        entries.push(crate::types::McpServerEntry {
                            name: name.clone(),
                            transport: "stdio".to_string(),
                            command,
                            args,
                            env,
                            url,
                            headers,
                            call_timeout_seconds,
                        });
                    }
                    return entries;
                }
            }
        }
    }
    Vec::new()
}
```

- [ ] **Step 2: 在 load() 函数中调用 JSON 加载**

在 `load()` 函数的 return 语句之前（line ~60 附近），添加 JSON MCP 加载：

```rust
    // 从 opencode.json / mcp.json 加载 MCP 配置（如果 config 中未配置）
    if cfg.mcp_servers.is_empty() {
        let project_dir = project_config
            .and_then(|p| p.parent())
            .unwrap_or(Path::new("."));
        cfg.mcp_servers = load_mcp_servers_from_json(project_dir);
    }
```

- [ ] **Step 3: 运行 cargo check**

Run: `cargo check 2>&1 | tail -5`
Expected: `Finished` without errors

- [ ] **Step 4: Commit**

```bash
git add crates/config/src/loader.rs
git commit -m "feat(config): load MCP servers from opencode.json/mcp.json"
```

---

### Task 3: Skills 兼容 — 扩展扫描路径

**Files:**
- Modify: `crates/core/src/skills.rs:92-108` (load_all_from)

**Interfaces:**
- Consumes: `Config.skill_compat` (via function parameter)
- Produces: 扫描更多目录的 `SkillRegistry`

- [ ] **Step 1: 修改 load_all_from() 添加兼容目录**

将 `load_all_from()` 方法（line 92-108）改为：

```rust
    pub fn load_all_from(&mut self, home: &Path, cwd: &Path) {
        let project = cwd.join(".dtcloud-code").join("skills");
        let global = home.join(".dtcloud-code").join("skills");
        const LOOSE_NS: Option<&str> = Some("skills");

        // 始终扫描自有目录
        self.load_from_dir(&global, LOOSE_NS);
        self.load_from_dir(&project, LOOSE_NS);

        // 兼容 OpenCode/Claude Code 目录
        self.load_compat_dirs(home, cwd);
    }

    /// 加载兼容的外部 skill 目录
    fn load_compat_dirs(&mut self, home: &Path, cwd: &Path) {
        const LOOSE_NS: Option<&str> = Some("skills");

        // 项目级兼容目录
        let project_compat = [
            cwd.join(".opencode").join("skills"),
            cwd.join(".claude").join("skills"),
            cwd.join(".agents").join("skills"),
        ];
        for dir in &project_compat {
            self.load_from_dir(dir, LOOSE_NS);
        }

        // 全局兼容目录
        let global_compat = [
            home.join(".config").join("opencode").join("skills"),
            home.join(".claude").join("skills"),
            home.join(".agents").join("skills"),
        ];
        for dir in &global_compat {
            self.load_from_dir(dir, LOOSE_NS);
        }
    }
```

- [ ] **Step 2: 运行现有 skills 测试**

Run: `cargo test -p dtcloud-code-core -- skills 2>&1 | tail -10`
Expected: 所有现有测试通过

- [ ] **Step 3: Commit**

```bash
git add crates/core/src/skills.rs
git commit -m "feat(skills): scan OpenCode/Claude Code compatible directories"
```

---

### Task 4: MCP 进程管理器

**Files:**
- Create: `crates/plugin/src/process.rs`
- Modify: `crates/plugin/src/lib.rs`

**Interfaces:**
- Consumes: `McpClient`、`McpToolAdapter` (existing)
- Produces: `McpProcessManager`、`McpProcessInfo`

- [ ] **Step 1: 创建 process.rs**

```rust
//! MCP 进程管理器 — 管理 MCP 服务器子进程的生命周期。

use std::collections::HashMap;
use std::sync::Arc;
use tokio::process::{Child, Command};
use crate::client::McpClient;
use crate::tool_adapter::McpToolAdapter;
use crate::transport::stdio::StdioTransport;
use dtcloud_code_core::tool::Tool;

/// 单个 MCP 进程的信息
pub struct McpProcessInfo {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub tools_count: usize,
    pub running: bool,
}

/// MCP 进程管理器
pub struct McpProcessManager {
    processes: HashMap<String, McpProcess>,
}

struct McpProcess {
    #[allow(dead_code)]
    child: Child,
    client: Arc<McpClient>,
    tools: Vec<Arc<dyn Tool>>,
}

impl McpProcessManager {
    pub fn new() -> Self {
        Self { processes: HashMap::new() }
    }

    /// 启动一个 MCP 服务器并注册其工具
    pub async fn spawn(
        &mut self,
        name: &str,
        command: &str,
        args: &[String],
        env: &std::collections::HashMap<String, String>,
    ) -> Result<Vec<Arc<dyn Tool>>, String> {
        let mut cmd = Command::new(command);
        cmd.args(args);
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.kill_on_drop(true);

        let child = cmd.spawn().map_err(|e| format!("启动 MCP 服务器 {name} 失败: {e}"))?;
        let transport = StdioTransport::new(child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let transport = Arc::new(transport) as Arc<dyn crate::transport::Transport>;

        let client = Arc::new(McpClient::new(name, transport));
        client.initialize().await.map_err(|e| format!("初始化 MCP 服务器 {name} 失败: {e}"))?;

        let tools = McpToolAdapter::from_server(client.clone()).await
            .map_err(|e| format!("获取 MCP 服务器 {name} 工具失败: {e}"))?;

        let tools_count = tools.len();
        self.processes.insert(name.to_string(), McpProcess { child, client, tools: tools.iter().cloned().collect() });

        eprintln!("[mcp] {name}: 已启动，注册 {tools_count} 个工具");
        Ok(tools)
    }

    /// 关闭指定服务器
    pub async fn shutdown_one(&mut self, name: &str) -> Result<(), String> {
        if let Some(mut process) = self.processes.remove(name) {
            let _ = process.client.close().await;
            drop(process.child);
            eprintln!("[mcp] {name}: 已关闭");
        }
        Ok(())
    }

    /// 关闭所有服务器
    pub async fn shutdown_all(&mut self) {
        let names: Vec<String> = self.processes.keys().cloned().collect();
        for name in names {
            let _ = self.shutdown_one(&name).await;
        }
    }

    /// 列出运行中的服务器
    pub fn list_running(&self) -> Vec<McpProcessInfo> {
        self.processes.iter().map(|(name, p)| McpProcessInfo {
            name: name.clone(),
            command: String::new(),
            args: Vec::new(),
            tools_count: p.tools.len(),
            running: true,
        }).collect()
    }
}
```

- [ ] **Step 2: 在 lib.rs 中导出 process 模块**

将 `crates/plugin/src/lib.rs` 改为：

```rust
pub mod client;
pub mod process;
pub mod tool_adapter;
pub mod transport;
```

- [ ] **Step 3: 运行 cargo check**

Run: `cargo check -p dtcloud-code-plugin 2>&1 | tail -5`
Expected: `Finished` without errors

- [ ] **Step 4: Commit**

```bash
git add crates/plugin/src/process.rs crates/plugin/src/lib.rs
git commit -m "feat(plugin): add McpProcessManager for MCP server lifecycle"
```

---

### Task 5: Agent 构建 — 注册 MCP 工具

**Files:**
- Modify: `desktop/src-tauri/src/commands/all.rs:139-181` (build_agent_components)

**Interfaces:**
- Consumes: `Config.plugins`、`Config.mcp_servers` (Tasks 1-2)、`McpProcessManager` (Task 4)
- Produces: 含 MCP 工具的 `Registry`

- [ ] **Step 1: 修改 build_agent_components()**

在 `build_agent_components()` 中，注册 builtin 和 codegraph 工具之后（line ~175），添加 MCP 工具注册：

```rust
    // 注册 MCP 工具
    let mut mcp_manager = dtcloud_code_plugin::process::McpProcessManager::new();
    let mut mcp_servers = config.mcp_servers.clone();

    // 合并 config.toml 中的 plugins 为 MCP servers
    for plugin in &config.plugins {
        if plugin.r#type == "stdio" && !plugin.command.is_empty() {
            if !mcp_servers.iter().any(|s| s.name == plugin.name) {
                mcp_servers.push(dtcloud_code_config::types::McpServerEntry {
                    name: plugin.name.clone(),
                    transport: "stdio".to_string(),
                    command: plugin.command.clone(),
                    args: plugin.args.clone(),
                    env: plugin.env.clone(),
                    url: plugin.url.clone(),
                    headers: plugin.headers.clone(),
                    call_timeout_seconds: plugin.call_timeout_seconds,
                });
            }
        }
    }

    for server in &mcp_servers {
        match mcp_manager.spawn(&server.name, &server.command, &server.args, &server.env).await {
            Ok(tools) => {
                for tool in tools {
                    registry.register(tool);
                }
            }
            Err(e) => {
                eprintln!("[mcp] 跳过 {}: {}", server.name, e);
            }
        }
    }
```

- [ ] **Step 2: 将 mcp_manager 存入 AppState**

修改 `AppState` struct（line 35-51）添加字段：

```rust
pub struct AppState {
    pub provider: Mutex<Option<Arc<dyn dtcloud_code_core::provider::Provider>>>,
    pub registry: Mutex<Option<Arc<dtcloud_code_core::tool::Registry>>>,
    pub session_id: Mutex<String>,
    pub initialized: Mutex<bool>,
    pub mcp_manager: Mutex<dtcloud_code_plugin::process::McpProcessManager>,
}
```

在所有 `AppState { ... }` 构造处添加 `mcp_manager: Mutex::new(dtcloud_code_plugin::process::McpProcessManager::new())`。

- [ ] **Step 3: 运行 cargo check**

Run: `cargo check 2>&1 | tail -5`
Expected: `Finished` without errors

- [ ] **Step 4: Commit**

```bash
git add desktop/src-tauri/src/commands/all.rs
git commit -m "feat(desktop): register MCP tools in agent build pipeline"
```

---

### Task 6: 桌面 McpPanel — 修复类型和 UI

**Files:**
- Modify: `desktop/src/components/panels/McpPanel.tsx`
- Modify: `desktop/src/lib/tauri.ts` (McpServer type)

**Interfaces:**
- Consumes: `McpServer` struct from Rust (name, command, args, env, source)
- Produces: 正确显示 MCP 服务器信息的面板

- [ ] **Step 1: 在 tauri.ts 中修正 McpServer 类型**

在 `tauri.ts` 中找到 MCP 相关函数（line ~170 附近），修正类型：

```typescript
export interface McpServer {
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  source: string;
}

export const tauriListMcpServers = () =>
  invoke<McpServer[]>("list_mcp_servers");

export const tauriInstallMcpServer = (gitUrl: string, name?: string) =>
  invoke<void>("install_mcp_server", { gitUrl, name: name ?? null });

export const tauriUninstallMcpServer = (name: string) =>
  invoke<void>("uninstall_mcp_server", { name });
```

- [ ] **Step 2: 重写 McpPanel.tsx**

```tsx
import { useState, useEffect } from "react";
import { Icon } from "../common/Icons";
import { tauriListMcpServers, tauriInstallMcpServer, tauriUninstallMcpServer, type McpServer } from "../../lib/tauri";

export function McpPanel() {
  const [servers, setServers] = useState<McpServer[]>([]);
  const [url, setUrl] = useState("");
  const [installing, setInstalling] = useState(false);

  const load = async () => {
    try { setServers(await tauriListMcpServers()); } catch {}
  };

  useEffect(() => { load(); }, []);

  const handleInstall = async () => {
    if (!url.trim()) return;
    setInstalling(true);
    try {
      await tauriInstallMcpServer(url);
      setUrl("");
      await load();
    } catch {} finally { setInstalling(false); }
  };

  const handleUninstall = async (name: string) => {
    try { await tauriUninstallMcpServer(name); await load(); } catch {}
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="mcp" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">MCP 服务器</span>
      </div>
      <div className="flex-1 overflow-y-auto p-2">
        {servers.length === 0 ? (
          <div className="flex items-center justify-center h-full text-muted text-xs">暂无 MCP 服务器</div>
        ) : (
          servers.map((s) => (
            <div key={s.name} className="group flex items-center gap-2 px-2 py-1.5 rounded hover:bg-surface-2 text-xs">
              <span className="font-medium text-content">{s.name}</span>
              <span className="text-muted truncate flex-1">{s.command} {s.args.join(" ")}</span>
              <span className="text-muted text-[10px]">{s.source}</span>
              <button onClick={() => handleUninstall(s.name)}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger transition-opacity">
                <Icon name="close" size={12} />
              </button>
            </div>
          ))
        )}
      </div>
      <div className="flex items-center gap-1 px-2 py-1.5 border-t border-border bg-surface-2">
        <input value={url} onChange={(e) => setUrl(e.target.value)}
          placeholder="git repo URL"
          className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-xs"
          onKeyDown={(e) => e.key === "Enter" && handleInstall()} />
        <button onClick={handleInstall} disabled={installing}
          className="px-2 py-1 text-white rounded text-xs disabled:opacity-50"
          style={{ background: "var(--color-primary)" }}>
          {installing ? "..." : "安装"}
        </button>
      </div>
    </div>
  );
}
```

- [ ] **Step 3: 运行 TypeScript 检查**

Run: `cd desktop && npx tsc --noEmit 2>&1`
Expected: 0 errors

- [ ] **Step 4: Commit**

```bash
git add desktop/src/components/panels/McpPanel.tsx desktop/src/lib/tauri.ts
git commit -m "fix(desktop): McpPanel type mismatch and UI cleanup"
```

---

### Task 7: CLI `/skill` 命令

**Files:**
- Modify: `crates/cli/src/commands/chat/handlers.rs:64-68` (slash command match)

**Interfaces:**
- Consumes: `SkillRegistry` (existing)
- Produces: `/skill` 命令处理器

- [ ] **Step 1: 在 handlers.rs 中添加 /skill 匹配分支**

在 `/plugin` 分支之后（line ~67）、`/bg` 分支之前，添加：

```rust
        s if s == "/skill" || s.starts_with("/skill ") => {
            let rest = s.strip_prefix("/skill").unwrap_or("").trim();
            if rest.is_empty() {
                // 列出所有可用技能
                let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
                registry.load_all();
                let skills = registry.list();
                if skills.is_empty() {
                    eprintln!("\x1b[33m没有可用的技能。\x1b[0m");
                    eprintln!("技能目录: ~/.dtcloud-code/skills/ 或 .dtcloud-code/skills/");
                } else {
                    eprintln!("\n\x1b[1m可用技能 ({}):\x1b[0m", skills.len());
                    for skill in &skills {
                        let invocable = if skill.user_invocable { "" } else { " [仅 LLM]" };
                        eprintln!("  \x1b[1;36m{}\x1b[0m — {}{}", skill.name, skill.description, invocable);
                    }
                    eprintln!();
                    eprintln!("用法: /skill <name> [args]");
                }
            } else {
                // 调用技能
                let mut parts = rest.splitn(2, ' ');
                let name = parts.next().unwrap_or("");
                let args = parts.next().unwrap_or("");
                let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
                registry.load_all();
                match registry.resolve(name, args) {
                    Some(expanded) => {
                        eprintln!("\x1b[90m--- 技能 {name} 展开 ---\x1b[0m");
                        eprintln!("{expanded}");
                        eprintln!("\x1b[90m--- 结束 ---\x1b[0m");
                    }
                    None => {
                        eprintln!("\x1b[31m未找到技能: {name}\x1b[0m");
                        eprintln!("用 /skill 查看可用技能列表。");
                    }
                }
            }
            SlashCommandResult::Continue
        }
```

- [ ] **Step 2: 运行 cargo check**

Run: `cargo check -p dtcloud-code-cli 2>&1 | tail -5`
Expected: `Finished` without errors

- [ ] **Step 3: Commit**

```bash
git add crates/cli/src/commands/chat/handlers.rs
git commit -m "feat(cli): implement /skill slash command handler"
```

---

### Task 8: TUI `/skill` 支持

**Files:**
- Modify: `crates/cli/src/commands/chat/tui/app.rs`

**Interfaces:**
- Consumes: `SkillRegistry` (existing)
- Produces: TUI 中 `/skill` 的显示支持

- [ ] **Step 1: 在 tui/app.rs 中添加 /skill 处理**

在 TUI 的 slash command 处理区域（搜索 `/skill` 或 `/plugin` 附近），添加与 handlers.rs 相同的逻辑，使用 `msg.push_str()` 输出到 TUI 消息面板。

- [ ] **Step 2: 运行 cargo check**

Run: `cargo check -p dtcloud-code-cli 2>&1 | tail -5`
Expected: `Finished` without errors

- [ ] **Step 3: Commit**

```bash
git add crates/cli/src/commands/chat/tui/app.rs
git commit -m "feat(tui): add /skill command support"
```

---

### Task 9: 集成验证

**Files:**
- 无新文件

**Interfaces:**
- 消费: 所有前述 Task 的产出

- [ ] **Step 1: 运行全量测试**

Run: `cargo test 2>&1 | grep -E "FAILED|test result"`
Expected: 所有测试通过，0 failed

- [ ] **Step 2: 运行 TypeScript 检查**

Run: `cd desktop && npx tsc --noEmit 2>&1`
Expected: 0 errors

- [ ] **Step 3: 运行 Vite 构建**

Run: `cd desktop && npx vite build 2>&1 | grep -E "built|error"`
Expected: `built in` without errors

- [ ] **Step 4: 验证 Skills 兼容目录扫描**

创建测试目录并验证：
```bash
mkdir -p /tmp/test-opencode-skills/test-skill
cat > /tmp/test-opencode-skills/test-skill/SKILL.md << 'EOF'
---
name: test-skill
description: A test skill for verification
---
This is a test skill content.
EOF
```

验证 `SkillRegistry` 能扫描到该技能。

- [ ] **Step 5: Final commit**

```bash
git add -A
git commit -m "feat: skills-mcp integration complete"
```
