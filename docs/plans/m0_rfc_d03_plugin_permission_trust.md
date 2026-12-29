# M0 RFC D-03：插件 / 权限 / 信任设计

状态：**已拍板**（2026-12-20，M0 评审；对应 OD-5，按推荐采纳；15.0a/15.0b 子集已实现并合入 master，见下）。
实现工作包：18.1a（插件清单 v2）、18.3→18.2（MCP manager 统一/池化 → 技能按需触发）、19.1（权限策略 v2 + policy explain）、19.2 依赖本 RFC 的 webhook 路由族决策（监听形态见 OD-6，落在 19.2）。
关联：!294 / !295（已合入 master）。

## 1. 已落地部分（!294/!295，作为本 RFC 的基线事实）

- 项目配置信任收口：不受信工作区项目 TOML 的 17 个敏感段整段忽略 + 一次性提示；项目 MCP JSON 同门；安全键白名单（模型提示/显示/本地行为）。
- 安全环境白名单：`core::util::SAFE_ENV_KEYS`（Unix 13 + Windows 12 个系统位置变量）；不受信条目的 `${VAR}` 展开只放行白名单；`inheritParentEnv` 与 OAuth 凭据源 fail-closed。
- 插件安装加固：名字/来源校验、clone 加固、**钩子禁用**、符号链接拒绝、不覆盖用户文件、记录 HEAD commit。
- 信任指纹 v2：覆盖 dtcloud-code.toml / hooks / skills / commands / agents / AGENTS.md，v1 旧库迁移兼容。
- `trust::gate_mcp_servers`：CLI 与桌面端统一的 MCP 信任闸门；`parent_secrets` 按来源判定。
- 项目级持久化（`persist_target=project`）在不受信工作区写入即拒绝。

## 2. 拍板结论：OD-5 插件产物范围

**只支持声明式产物**：hooks / commands / skills / MCP 服务声明 / 权限声明（`plugin.toml` v2 schema）。**不引入插件内 JS/TSX 工具运行时**——与「不做编排宿主」的交付原则一致；插件需要新工具一律经 **MCP** 提供（stdio/HTTP 已有完整信任与凭据管线）。

否决「受限 JS 运行时」的理由：沙箱/生命周期/依赖治理/供应链审计四项成本都落在 dtcode 侧，而 MCP 已覆盖同一需求。

## 3. 插件 manifest v2（18.1a）

`plugin.toml` 现状**从未被消费**（安装流程只铺 skills/commands）。v2 schema：

```toml
schema_version = 2
name = "hello"          # 复用 !294 的名字校验规则
version = "1.0.0"

[permissions]           # 声明式：安装时展示、批准后生效
fs.read  = ["docs/**"]  # 相对插件自身目录
fs.write = []           # 默认空
network.hosts = []      # 声明 MCP 出网需要的主机

[hooks]                 # 与全局 hooks 同 schema，运行时套 15.0b 的钩子禁用逻辑相反面：
                        # 插件 hooks 是显式批准过的才跑
[[mcp]]                 # 经 gate_mcp_servers / parent_secrets 管线
name = "search"
transport = "stdio"
command = "..."
```

- **内容哈希**：安装/升级时计算 `content_hash`（manifest + 文件清单 + hooks 定义，`git rev-parse HEAD` 一并记录）；批准记录（含 hash）独立存储于数据目录。
- **批准模型**：安装/升级展示权限声明 + hash → 用户批准 → 记录；**hash 变化或新增权限必须重新批准**；支持回滚到上一已批准 hash（安装目录保留上一版）。
- **隔离层**：插件产物落 `skills/<plugin>/`、`commands/<plugin>/` 带来源标记（!294 已带命名空间），不得覆盖用户全局文件（!294 已实现不覆盖）；项目层插件需受信工作区 + 批准。
- **来源**：安装记录 `source`（!294 白名单内的地址）+ `commit`。

## 4. 插件 hooks 安全

插件 hooks（批准后）运行时要求：`safe_env_subset` + 声明 env 白名单、超时/输出大小上限、杀进程树、参数/结果脱敏（复用 `redact_secrets`）、`additionalContext` 以 untrusted provenance 注入上下文、失败策略与审计记录。Windows shell 兼容（cmd/PowerShell 差异显式声明）。

## 5. MCP 密钥 / pool 隔离（18.3 → 18.2）

真实缺口（评审确认）：Desktop 重复 spawn、两套 manager；密钥无池化。设计：

- **统一 manager**：进程内单例 MCP manager（CLI/daemon/Desktop 共用同一装配面 = `gate_mcp_servers`，!294/!295 已对齐两端），Desktop 不再自建第二套 spawn 路径。
- **池化**：同名 server 多会话共享一个 transport 连接（引用计数）；请求级并发按 server 串行或小并发（MCP server 多为单进程 stdio）。
- **密钥隔离**：MCP 凭据继续按 server 名落数据目录（!294 已做 fail-closed：不受信条目不读凭据文件）；池化不改变凭据归属——同一 server 的所有会话共享同一凭据，属既有语义。
- 18.2（skills 内 `mcp_tools` 按需触发）依赖 18.3 就绪；skills frontmatter 的 `mcp_tools` 键需**改名/加命名空间**（内置工具 `mcp_tools` 已占用该名称），并在 18.2 明确会话级激活/清理。

## 6. 权限策略 v2（19.1）

按 2026-12 计划 §9.6 草案执行，要点（拍板确认）：

1. **安全地板**最优先（sandbox 路径/受保护元数据、plan/read-only 约束、危险命令与复合 bash 降级、显式不可覆盖 deny）。
2. 有序规则、**最后匹配生效**，记录命中规则 id。
3. session grant 只能在规则结果为 ask 时满足确认，不得绕过 deny/安全地板。
4. 非交互 policy 层（automation/ACP/CI）：未覆盖的 ask 默认拒绝并记录。
5. `persist_target=project` 需受信工作区 + 显式确认（!295 已实现不受信拒绝，19.1 补确认交互）。
6. 无人值守禁止 yolo/danger 预设，除非独立管理员配置显式允许并审计。
7. `dtcode policy explain <tool> <args>` 复用同一决策内核，输出脱敏。
8. 旧 allow/ask/deny 列表迁移为兼容规则，行为对拍测试。
9. **「项目层只能收紧、不能放宽」**在本批落地（2026-12-20 拍板：随 19.1，不在 15.0a 做）——项目层规则不得翻转用户层 deny。

## 7. 测试计划

- manifest v2：严格解析（未知字段告警）、批准前后 hash 变更拦截、回滚、权限声明展示。
- 插件 hooks：env 白名单、超时/输出上限、脱敏、Windows shell。
- MCP 池化：多会话共享连接、引用计数回收、Desktop 单 manager 回归。
- policy v2：迁移对拍、最后匹配、安全地板不可绕过、explain 同核。
