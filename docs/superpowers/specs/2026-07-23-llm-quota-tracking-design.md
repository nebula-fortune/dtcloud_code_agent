# 大模型剩余额度追踪设计 spec

> 让 `dtcode` 自我追踪每次 LLM 调用的 token 用量，按 provider/模型可配置的
> 小时/周窗口计算剩余额度；模型通过 `check_quota` 工具自助查询，终端用户
> 通过 `/usage` 命令查看。

## 1. 背景与目标

- 现状：agent 在 `core/src/agent/mod.rs:648` 累加 `total_prompt_tokens` /
  `total_completion_tokens`，但**仅内存**，会话结束即丢失；无跨会话统计、
  无窗口概念、无配置。
- 用户痛点：长会话不知道剩余 5h 窗口还剩多少、周限额还剩多少；想省 token
  但没有可视化的额度信号。
- 目标：把每次 LLM 调用的用量持久化下来，按用户配置的窗口聚合，得到剩余
  额度；通过 `check_quota` 工具让模型在 reasoning 阶段自主查询，主动调整
  输出行为（如精简、压缩上下文、收尾）；同时 `/usage` 命令给用户侧视图。
- 边界：不依赖大模型厂商 API；完全本地自追踪；零数据库依赖；不阻断调用，
  仅展示/告警。

## 2. 用户体验

### 2.1 配置（`dtcloud-code.toml`）

```toml
[quota.claude-3-5-sonnet]
window = "rolling"
window_hours = 5
tokens_per_window = 200_000
weekly_tokens = 750_000

[quota.openai-gpt-4o]
window = "natural_hour"
tokens_per_window = 100_000
weekly_tokens = 500_000
```

未配置 `[quota.<model>]` 的模型 = 无限额、零开销。

### 2.2 模型视角：`check_quota` 工具

agent 任何轮次可自主调用 `check_quota({ model: "claude-3-5-sonnet" })`：

```
claude-3-5-sonnet quota:
  5h rolling window:  used 65,000 / 200,000 tokens (67.5% remaining)
  weekly:            used 238,000 / 750,000 tokens (68.3% remaining)
  this session:      prompt 1,234 + completion 567
```

模型据此自主决策（精简、压缩、提前收尾）。

### 2.3 用户视角：`/usage` 命令

```
$ /usage
Claude claude-3-5-sonnet
  5h 窗口:  ████████░░░░  135,000 / 200,000 (剩 67.5%)
  本周:     ███████░░░░░  512,000 / 750,000 (剩 31.8% ⚠️)
  本会话:   prompt 1,234 + completion 567

OpenAI gpt-4o
  1h 窗口:  ██░░░░░░░░░░  18,000 / 100,000 (剩 82.0%)
  本周:     █████░░░░░░░  235,000 / 500,000 (剩 53.0%)
```

低于 20% 时显示黄色 ⚠️ 标记。

## 3. 架构与数据

### 3.1 用量日志：`~/.dtcloud-code/usage.jsonl`

```jsonl
{"ts":"2026-07-23T10:30:00Z","provider":"claude","model":"claude-3-5-sonnet","prompt":5000,"completion":200,"cached":100}
{"ts":"2026-07-23T10:35:12Z","provider":"claude","model":"claude-3-5-sonnet","prompt":3200,"completion":150,"cached":80}
```

- append-only，每次 `Chunk::Usage` 收到即追加；与 `session_store` 的
  `~/.dtcloud-code/sessions.db` 平级但独立文件，纯文本便于人查阅/归档。
- `cached_tokens` 单独记录（不计入 prompt/completion 但入额统计时由模型
  决定是否计入——本设计默认**不**计入，仅参考）。

### 3.2 配置：`config::quota::QuotaConfig`

```rust
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowType {
    /// 滚动窗口（首次请求起 N 小时后重置）
    Rolling,
    /// 自然小时（整点重置）
    NaturalHour,
    /// 自然周（周一起重置）
    NaturalWeek,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ModelQuota {
    pub window: WindowType,
    pub window_hours: u32,         // 仅 rolling 有效
    pub tokens_per_window: u64,
    pub weekly_tokens: Option<u64>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct QuotaConfig {
    /// 键 = 模型全名（如 `"claude-3-5-sonnet"`、`"gpt-4o"`）。
    /// 与 JSONL 的 `model` 字段一致，由 `provider.streaming` 写入（已实际填
    /// 入 `request.model` 字段），无需额外解析。粒度选择模型而非 provider：
    /// 同 provider 不同模型常有不同限额（Haiku 与 Sonnet 限额不同）。
    #[serde(flatten)]
    pub models: HashMap<String, ModelQuota>,
}
```

加载路径：`config` crate 在 `load()` 时同时解析 `dtcloud-code.toml` 的
`[quota.*]` 段，注入到 `AgentConfig::quota` 字段或单独的 `Arc<QuotaConfig>`
共享给 `CheckQuota` 工具。

### 3.3 `check_quota` 工具

注册在 `tool-builtin/src/check_quota.rs`：

```rust
pub struct CheckQuota {
    config: Arc<QuotaConfig>,
    log_path: PathBuf,           // ~/.dtcloud-code/usage.jsonl
    /// agent 每次 `run()` 前写入；供 `model` 参数省略时作为默认值。
    /// 与 config 分开持有是因为 QuotaConfig 不需要运行时变更。
    current_model: RwLock<String>,
}

#[async_trait]
impl Tool for CheckQuota {
    fn name(&self) -> &'static str { "check_quota" }
    fn description(&self) -> &'static str {
        "查询当前大模型的 token 剩余额度（按小时/周窗口）"
    }
    fn schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "model": {
                    "type": "string",
                    "description": "Provider/模型名（省略=当前会话的）"
                }
            },
            "required": []
        })
    }
    fn read_only(&self) -> bool { true }

    async fn execute(&self, args: Value) -> Result<String> {
        // 1. 解析 args.model（若无，从 self.current_model 读当前会话模型；
        //    详见 §4.1）
        // 2. 读取 usage.jsonl，按 model 过滤 + 时间窗口过滤
        // 3. 查 QuotaConfig[model]，应用 rolling / natural_hour / natural_week
        // 4. 聚合已用 tokens（prompt + completion，cached 不计入），计算剩余
        // 5. 返回格式化文本
    }
}
```

### 3.4 文件变更

```
crates/
├── config/src/
│   ├── lib.rs                  # 修改：增加 quota module
│   └── quota.rs                # 新增：QuotaConfig / WindowType / ModelQuota
├── core/src/
│   ├── lib.rs                  # 修改：导出 quota_log 模块
│   ├── quota_log.rs            # 新增：append + 聚合查询
│   └── agent/mod.rs            # 修改：Chunk::Usage 处追加 JSONL
└── tool-builtin/src/
    ├── lib.rs                  # 修改：注册 CheckQuota（并入 all_builtins(27→28)）
    └── check_quota.rs          # 新增：实现 check_quota tool
```

CLI 侧：`/usage` 命令复用 `CheckQuota` 的计算路径（同函数 `aggregate_quota()`），
仅做渲染差异。

## 4. 关键实现细节

### 4.1 "当前 provider" 的获取

`CheckQuota` 工具独立于 agent 存在（注册时构造），不能直接读
`agent.provider().name()`。两种方案：

- **方案 A（采用）**：构造 `CheckQuota` 时注入一个 `RwLock<String>` 槽
  `current_model`。agent 每次 `run()` 前 `set current model name`，工具
  `execute()` 时读该槽（工具独立于 agent 存在，不能直接读 `agent.provider().name()`）。
  比 Arc<str> 多一层写锁，是为了支持 provider 切换（`/model` 命令）+ 多 agent
  共享同一 CheckQuota 实例的场景。
- 方案 B：工具参数 `model` 必填——增加调用成本，弃用。

时间窗口聚合算法：

```rust
fn aggregate(model: &str, now: DateTime<Utc>, quota: &ModelQuota, log: &[Entry]) -> (used_window: u64, used_week: u64) {
    let window_start = match quota.window {
        WindowType::Rolling => /* now - window_hours（滑动起点，无需找首次时间） */ ...,
        WindowType::NaturalHour => /* 当前整点（now - now.minute() - now.second()）*/ ...,
        WindowType::NaturalWeek => /* 本周一起（Monday 00:00 UTC，与下方的 week_start 一致）*/ ...,
    };
    let week_start = /* 本周一起，星期一 00:00 UTC */;
    let used_window = log.iter()
        .filter(|e| e.model == model && e.ts >= window_start)
        .map(|e| e.prompt + e.completion)
        .sum();
    let used_week = log.iter()
        .filter(|e| e.model == model && e.ts >= week_start)
        .map(|e| e.prompt + e.completion)
        .sum();
    (used_window, used_week)
}
```

### 4.2 JSONL 并发与尾部写

- 追加单行 ≈ 100B append：`write+flush` 用 `BufWriter` 包裹，跨进程用
  `OpenOptions::append(true)`，POSIX 语义保证 ≤ PIPE_BUF 不交错。
- 文件按需 rotation：超过 50 MB 时压缩为 `usage.jsonl.1.gz`，再启动新文件；
  阈值检测在 `quota_log::append()` 末尾做一次 `metadata().len()`。

### 4.3 用户未配置时

`QuotaConfig::models` 为空 → `check_quota` 返回
`"no quota configured for <model>"`；`/usage` 命令直接返回
`"no quota configured in dtcloud-code.toml"`，零开销。

### 4.4 时区与周起点

- 所有时间戳用 UTC 存储（`chrono::Utc::now()`），渲染时再按本地时区。
- 自然周：周一起，UTC 00:00（与 ISO 8601 一致）；显示给用户时附注
  `"(UTC 窗口, 本地时间显示)"`。

## 5. 错误处理

| 场景 | 行为 |
|---|---|
| `usage.jsonl` 不存在 | 视为 0 用量，照常返回剩余额度 |
| JSONL 单行解析失败 | 跳过该行，记录 warn 日志，不阻断 |
| `dtcloud-code.toml` 缺 `[quota.*]` | 工具返回 `"no quota configured"`，零开销 |
| 窗口配置字段缺失/无效 | 启动时报错（`config::load` 阶段 fail-fast） |
| `model` 参数未配置 | 返回 `"no quota for model X"`，不报错 |
| rotation 失败 | warn 日志，继续追加至当前文件，不阻断 LLM 调用 |

无错误会阻断 LLM 调用（设计目标：仅展示）。

## 6. 测试

### 6.1 单元测试

- `config::quota::tests`：deserialize 多配置 / 缺省配置 / 错误配置。
- `core::quota_log::tests`：append 多行 / 聚合 rolling / natural_hour /
  natural_week / 跨周边界 / 缺文件。
- `tool-builtin::check_quota::tests`：mock `QuotaConfig` + 临时 JSONL，断言
  输出格式。

### 6.2 集成测试

- `CheckQuota` 端到端：在 `core/tests` 加一个 agent 测试，session 中调
  用 `check_quota`，断言 tool result 文本。
- 文件 rotation：写入 50 MB 测试数据，断言自动 rotation。
- JSONL 损坏恢复：人工插入非法行，断言跳过且聚合正确。

### 6.3 手动验证

- 配 Claude 5h 滚动窗口限额，跨多会话运行，断言 `/usage` 数据正确。
- 配 OpenAI 自然小时窗口，跨整点边界断言窗口重置。
- 不配 `[quota.*]`，断言 `/usage` 返回 `"no quota configured"`。

## 7. 边界 / 文档

- README 新增「Quota Tracking」段：说明配置示例、窗口类型、`/usage` 用法、
  `check_quota` 工具作用。
- AGENTS.md 视情况同步（本仓库 AGENTS.md 是 DTCloud 项目模板，仅备注）。
- 显式声明：本特性**完全本地**自追踪、零外部 API 调用、无隐私数据外传。

## 8. 实施计划

6 任务，详见后续 plan：

- Task 1: `config::quota` 结构 + deserialize + 默认。
- Task 2: `core::quota_log` 模块（append + aggregate + rotation）。
- Task 3: `agent/mod.rs` 在 `Chunk::Usage` 追加 JSONL。
- Task 4: `tool-builtin::CheckQuota` 实现 + 注册到 `all_builtins`。
- Task 5: `/usage` 命令 + 渲染（CLI 复用 aggregate）。
- Task 6: 单元测试 + 集成测试 + README 更新。

## 9. 完成定义

- `check_quota` 工具在 agent loop 中可被模型调用并返回正确剩余额度；
- `/usage` 命令在 CLI 中可触发并渲染进度条；
- 配置缺省 / 缺文件 / 损坏行 / 跨周边界 / 文件 rotation 全场景测试绿；
- README 文档同步；
- 不引入新依赖（chrono / serde 已在依赖树中）；
- Tool 数 27→28，测试断言同步更新。
