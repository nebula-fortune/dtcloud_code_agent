# Skills + MCP 集成设计

> 日期：2026-07-12
> 状态：设计中

## 概述

将 DTCloud Code Agent 的 Skills 系统和 MCP 客户端从"库已实现但未接线"状态升级为完整可用的运行时功能。同时保持自有格式并可选兼容 OpenCode/Claude Code 生态。

## 背景

当前状态：
- **Skills 核心引擎**（`crates/core/src/skills.rs`）：完整实现（1045 行，30+ 测试），支持 YAML frontmatter、模板展开、命名空间
- **`use_skill` 工具**（`crates/tool-builtin/src/use_skill.rs`）：已注册为 builtin #13，支持 ACL
- **桌面 SkillsPanel**：功能完整（CRUD），但扫描目录仅限 `.dtcloud-code/skills/`
- **MCP 客户端库**（`crates/plugin/`）：完整实现（stdio + HTTP 传输，McpClient + McpToolAdapter），但零集成
- **Config `PluginEntry`**：结构体已定义但从未被读取
- **桌面 McpPanel**：TS/Rust 类型不匹配（TS 期望 `git_url/status`，Rust 返回 `command/args/env`）
- **CLI `/skill` 命令**：帮助文本有但处理器未实现

## 设计目标

1. Skills 扫描兼容 OpenCode/Claude Code 生态目录（可选）
2. MCP 运行时接线：读取配置 → 启动进程 → 注册工具
3. 修复桌面 McpPanel 类型不匹配
4. 实现 CLI `/skill` 命令
5. 保持向后兼容，不破坏现有功能

---

## 一、Skills 兼容性扩展

### 1.1 扫描路径扩展

`SkillRegistry::load_all()` 当前扫描：
- `~/.dtcloud-code/skills/`（全局）
- `.dtcloud-code/skills/`（项目）

扩展为：
```
SkillRegistry::load_all()
  ├── .dtcloud-code/skills/*/SKILL.md     ← 主格式（始终扫描）
  ├── .opencode/skills/*/SKILL.md         ← 兼容（可配置开关）
  ├── .claude/skills/*/SKILL.md           ← 兼容（可配置开关）
  └── .agents/skills/*/SKILL.md           ← 兼容（可配置开关）
```

全局目录同理：
- `~/.dtcloud-code/skills/`（始终）
- `~/.config/opencode/skills/`（可选）
- `~/.claude/skills/`（可选）
- `~/.agents/skills/`（可选）

### 1.2 Frontmatter 兼容

我们的格式（已有）：
```yaml
name: my-skill
description: Short description
disable-model-invocation: false
user-invocable: true
argument-hint: "[args]"
allowed-tools: ["bash", "read_file"]
```

OpenCode/Claude Code 格式（新增识别）：
```yaml
name: my-skill
description: Short description
license: MIT
compatibility: opencode
metadata:
  audience: developers
```

**兼容策略**：
- `name`、`description`：两种格式通用，直接复用
- `license`、`compatibility`、`metadata`：OpenCode 特有，读取但不影响功能
- `disable-model-invocation`、`user-invocable`、`argument-hint`、`allowed-tools`：我们特有，继续支持
- 未知字段：静默忽略

### 1.3 命名规则统一

统一为 OpenCode 标准：`^[a-z0-9]+(-[a-z0-9]+)*$`，1-64 字符。
现有 Skill 如有不符合的，添加验证警告但不阻断加载。

### 1.4 配置开关

在 `Config` 中添加：
```rust
pub skill_compat: SkillCompatConfig,

pub struct SkillCompatConfig {
    pub opencode: bool,   // 默认 true
    pub claude: bool,     // 默认 true
    pub agents: bool,     // 默认 true
}
```

---

## 二、MCP 运行时接线

### 2.1 配置读取

支持两种配置格式：

**格式 1：mcpServers JSON**（兼容 OpenCode/Cursor）
```json
{
  "mcpServers": {
    "github": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-github"],
      "env": { "GITHUB_TOKEN": "..." }
    }
  }
}
```

读取位置：项目根目录 `opencode.json` 或 `mcp.json`

**格式 2：config.toml 的 `[[plugins]]` 段**（自有格式）
```toml
[[plugins]]
name = "github"
type = "stdio"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[plugins.env]
GITHUB_TOKEN = "..."
```

**合并策略**：mcpServers JSON 优先，config.toml 作为 fallback。同名服务器不重复启动。

### 2.2 运行时流程

```
Agent 构建时 (build_agent_components):
  1. 读取 Config.plugins（TOML）
  2. 读取 opencode.json / mcp.json（JSON）
  3. 合并去重（JSON 优先）
  4. 对每个 MCP 服务器:
     a. 启动子进程 (McpProcessManager::spawn)
     b. 创建 McpClient → initialize()
     c. list_tools() 获取工具列表
     d. McpToolAdapter 包装为 core::Tool（命名空间 mcp__<server>__<tool>）
     e. 注册到 Agent Registry
  5. 返回 Registry（含内置工具 + MCP 工具）
```

### 2.3 进程管理

新增 `McpProcessManager`：
```rust
pub struct McpProcessManager {
    processes: HashMap<String, McpProcess>,
}

struct McpProcess {
    name: String,
    child: Child,
    client: McpClient,
    tools: Vec<Box<dyn Tool>>,
}
```

生命周期：
- `spawn(config)` → 启动子进程 + 初始化 MCP 客户端
- `shutdown()` → graceful shutdown（发送 SIGTERM，超时 SIGKILL）
- `list_running()` → 返回运行中的服务器列表（供 McpPanel 显示）
- `restart(name)` → 停止 + 重新启动单个服务器

### 2.4 错误处理

- 启动失败：记录错误，跳过该服务器，不影响其他服务器和内置工具
- 通信超时：默认 30 秒，可通过 `call_timeout_seconds` 配置
- 进程崩溃：记录日志，McpPanel 显示"已断开"状态

---

## 三、桌面 McpPanel 修复

### 3.1 类型修正

当前 TS 类型（错误）：
```typescript
{ name: string; git_url: string; status: string }
```

修正为（匹配 Rust 返回）：
```typescript
{ name: string; command: string; args: string[]; env: Record<string, string>; source: string }
```

### 3.2 UI 调整

- 移除 `git_url` 显示
- 移除 `status` badge（当前无法检测进程状态）
- 显示 `command` + `args` 作为运行命令
- 显示 `source`（global/project）
- 显示 `env` 键列表（不显示值，安全考虑）

---

## 四、CLI `/skill` 命令

### 4.1 命令格式

```
/skill              — 列出所有可用技能
/skill <name>       — 显示技能详情
/skill <name> <args> — 调用技能（展开模板并注入上下文）
```

### 4.2 实现

在 `crates/cli/src/commands/chat/handlers.rs` 添加处理器：

```rust
s if s == "/skill" || s.starts_with("/skill ") => {
    let rest = s.strip_prefix("/skill").unwrap_or("").trim();
    if rest.is_empty() {
        // 列出所有技能
        let registry = SkillRegistry::new();
        registry.load_all();
        for skill in registry.list() {
            eprintln!("  {} — {}", skill.name, skill.description);
        }
    } else {
        // 调用技能
        let mut parts = rest.splitn(2, ' ');
        let name = parts.next().unwrap_or("");
        let args = parts.next().unwrap_or("");
        let registry = SkillRegistry::new();
        registry.load_all();
        match registry.resolve(name, args) {
            Some(expanded) => eprintln!("{expanded}"),
            None => eprintln!("未找到技能: {name}"),
        }
    }
    SlashCommandResult::Continue
}
```

---

## 五、影响范围

### 修改的文件

| 文件 | 改动 |
|------|------|
| `crates/core/src/skills.rs` | 扩展 `load_all()` 扫描路径，添加兼容目录 |
| `crates/config/src/types.rs` | 添加 `SkillCompatConfig`、`mcp_servers` 字段 |
| `crates/config/src/loader.rs` | 读取 `opencode.json` / `mcp.json` |
| `crates/plugin/src/lib.rs` | 导出 `McpProcessManager` |
| `crates/plugin/src/process.rs` | 新增进程管理器 |
| `desktop/src-tauri/src/commands/all.rs` | MCP 工具注册到 Agent、McpPanel 命令修复 |
| `desktop/src/components/panels/McpPanel.tsx` | 修复 TS 类型、调整 UI |
| `crates/cli/src/commands/chat/handlers.rs` | 添加 `/skill` 处理器 |
| `crates/cli/src/commands/chat/tui/app.rs` | TUI `/skill` 支持 |

### 不修改的文件

- `crates/core/src/skills.rs` 的模板展开逻辑（已完整）
- `crates/tool-builtin/src/use_skill.rs`（已完整）
- `crates/plugin/src/client.rs`、`transport/`、`tool_adapter.rs`（已完整）

---

## 六、测试策略

1. **单元测试**：Skills 兼容路径扫描、MCP 配置合并、命名验证
2. **集成测试**：MCP 进程启动 → 工具注册 → 调用验证
3. **手动测试**：桌面 McpPanel 显示、CLI `/skill` 列出和调用
4. **回归测试**：现有 1103 个测试全部通过

---

## 七、风险与缓解

| 风险 | 缓解 |
|------|------|
| MCP 子进程启动失败 | 跳过该服务器，不影响其他功能 |
| OpenCode skill 格式差异 | 未知字段静默忽略，核心字段（name/description）通用 |
| 配置文件格式冲突 | JSON 优先 + TOML fallback，同名去重 |
| 进程泄漏 | shutdown 时 SIGTERM + 超时 SIGKILL |
