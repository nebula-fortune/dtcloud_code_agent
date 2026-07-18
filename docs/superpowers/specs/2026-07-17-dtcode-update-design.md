# dtcode update 设计 spec（DTCloud 受管版本生命周期）

> A 方案：让 `dtcode` 自己管 DTCloud 框架的版本生命周期——`init dtcloud` 拆分关注点，
> 新增 `dtcode update` 主动拉取/报告版本。可选项目级 `dtcloud.lock` pin。
> 遵守「不 vendor、不污染 MIT 许可证」的边界。

## 1. 背景与目标

- 现状：`dtcode init dtcloud` 内部已经做了 `git pull --ff-only`（dtcloud.rs:456），但藏在
  交互式 init 流程里——没有独立子命令、要交互问「覆盖 AGENTS.md」等。
- 用户痛点：DTCloud 频繁更新，缺少一行命令主动拉新版本。
- 目标：新增 `dtcode update`（及子命令）做受管的「DTCloud 框架更新」；拆分
  `init dtcloud` 让其只管首次项目脚手架（生成 AGENTS.md + 模块骨架）。
- 边界：继续不 vendor——本仓库只持有 `dtcode update` 这种「受管 git pull 的元数据文件」；
  DTCloud 源码依旧由用户在运行时拉到自己机器上、遵循 DTCloud 自己的 LGPL-3 许可证。

## 2. 用户体验

```bash
dtcode update                       # 更新 dtcloud + company-ai-rules；报当前/远端版本
dtcode update dtcloud               # 只更新 DTCloud 框架
dtcode update --check               # 只报告「当前 <sha>，远端 <sha>」，不动
dtcode update --strict              # 失败时返回非零退出码（CI 用）
dtcode update dtcloud --pin <sha|tag>  # 拉后写项目级 ./dtcloud.lock（可选 pin）
```

**默认行为：浮动**——`update` 总是拉远端最新，符合"DTCloud 频繁更新"的需求。
项目级 `dtcloud.lock` 是不创建的；只有用户主动 `--pin` 才生成。

## 3. 架构与数据

### 3.1 版本元数据

`~/.dtcloud-code/dtcloud/.dtcloud-meta.json`（紧挨框架源码，git pull 不会动它，因为
`clone_dtcloud` 是 `--depth 1` 但默认不会跟踪该路径；保险起见用 `.dtcloud-meta.json`
而非 `.version` 避免被某些 git 操作追踪到）：

```json
{
  "component": "dtcloud",
  "path": "dtcloud",
  "last_pulled_at": "2026-07-17T12:34:56Z",
  "last_commit": "a1b2c3d",
  "last_tag": "v18.0.1",
  "source": "https://gitee.com/dtcloud360/dtcloud.git"
}
```

`company-ai-rules` 同理：`~/.dtcloud-code/company-ai-rules/.dtcloud-meta.json`。

**项目级（可选）** `./dtcloud.lock`（仅在 `--pin` 时生成）：
```json
{ "commit": "a1b2c3d", "tag": "v18.0.1", "pinned_at": "2026-07-17T..." }
```

### 3.2 公共 API（`core::dtcloud`）

```rust
/// 拉取并更新本地 DTCloud 框架（git pull）；不抛错时返回 Ok。
/// 严格模式下首次失败返回 Err。
pub fn update_dtcloud(strict: bool) -> Result<UpdateReport, String>;

/// 仅报告远端最新 commit 与本地差异，不动文件。
pub fn check_dtcloud_update() -> Result<UpdateReport, String>;

/// 拉取后把 commit/tag 写进 ./dtcloud.lock（项目级 pin）。
pub fn pin_dtcloud(sha_or_tag: &str) -> Result<UpdateReport, String>;

pub struct UpdateReport {
    pub component: String,         // "dtcloud" / "company-ai-rules"
    pub local_before: String,       // 本地旧 commit（full 或 short）
    pub local_after: String,        // pull 后 commit
    pub tags: Vec<String>,          // 包含此 commit 的 tag（git describe --tags）
    pub status: UpdateStatus,       // UpToDate | Updated | Failed(String) | Diverged
    pub pinned: bool,               // 此次是否写了 ./dtcloud.lock
}
```

`UpdateStatus::Diverged` 用于 pull 失败（非 fast-forward）。

### 3.3 CLI 子命令

在 `cli/src/commands/` 新建 `update.rs`：

```rust
pub async fn run_update(component: Option<&str>, check_only: bool, strict: bool, pin_to: Option<&str>) -> Result<(), ...>
```

`dtcode update` 不带 component → 同时更新 dtcloud + company-ai-rules。
`dtcode update dtcloud` → 只 dtcloud。

### 3.4 init dtcloud 简化

- 移除 init 中的交互问「覆盖 AGENTS.md」——加 `--force` 强制覆盖，否则 AGENTS.md 存在则跳过（提示用户 `dtcode update`）。
- init 的 DTCloud 拉取（`ensure_dtcloud_environment`）继续保留（首次需要）——但不再"每次 init 都问"。

## 4. 并发与错误处理

- 复用 `clone_dtcloud` 已有的 `git pull --ff-only` 路径（dtcloud.rs:456）。
- 失败默认 warn（保持当前 `clone_dtcloud` 行为）；`--strict` 走非零退出（CI 用）。
- `pin` 仅在 pull 成功后写 lock。
- 不持任何 agent 锁——纯同步 git 操作；为避免阻塞 `tokio` worker，按惯例套 `tokio::task::spawn_blocking`。

## 5. 测试

- `update_dtcloud(false)`：mock 不掉（`git pull` 是真操作）——用临时 git 仓库 fixture 端到端测试（克隆一个 fixture 仓、`update` 推进 commit、断言 UpdateReport）。
- `pin_dtcloud`：fixture 仓 + 写 lock + 校验 lock JSON。
- `check_dtcloud_update`：fixture 仓 + 推进 + 报告正确。
- 公司 AI 规则同模式（fixture 仓）。
- 端到端 CLI 集成 `dtcode update dtcloud --check`（已有 `serve_routes` 集成测试风格）。

## 6. 边界 / 文档

- README 新增「Updating DTCloud」段：解释 `update` 与 `init` 区别、默认浮动、`--pin`。
- 显式重申：本仓库 MIT；DTCloud 框架由用户在运行时拉取、遵循其 LGPL-3；本仓库不
  vendor、不污染 MIT 边界。
- AGENTS.md 视情况同步。

## 7. 实施计划

4 任务，详见后续 plan：
- Task 1: `core::dtcloud` 加 `update_dtcloud` / `check_dtcloud_update` / `pin_dtcloud` + 报告 + 元数据 I/O + 测试。
- Task 2: `cli/src/commands/update.rs` 新建 + `main.rs` 注册 `update` 子命令 + 简化 `init dtcloud`。
- Task 3: README/AGENTS.md 「Updating DTCloud」段 + LICENSE 边界声明。
- Task 4: 验证 + tech-debt 文档更新。

## 8. 完成定义

- `dtcode update` / `update dtcloud` / `--check` / `--strict` / `--pin` 全部可用；
- 端到端 fixture 测试 + CLI 集成测试绿；
- 文档同步；
- 不 vendor DTCloud、不污染 MIT 边界。
