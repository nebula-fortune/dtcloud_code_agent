# Batch 12 RFC：learn/goal 对标（大立项）——带验收证据的项目目标 + 项目经验沉淀 + SKILL 草稿化

> 状态：**提案（待拍板）**。承接 `omp_toolkit_adoption.md` §3.6 / §5 P2-2（batch10
> §6 明确「learn/goal 另行立项」）。本 RFC 只做设计，不改生产代码。
>
> 对标证据：`_tmp-omp-notes/cli-mcp-ecosystem.md` §3（行 114–155）。上游源码快照
> 已不在本地，omp 侧 `file:line` 均为笔记的二手引用——按调研文档 §8 的告诫，
> 以符号名定位、不依赖行号；笔记未覆盖的部分（goal 状态机、`schema_version`
> 校验细节、里程碑存储、lesson JSON 字段）**不作为设计依据**。
>
> 本仓现状锚点均经实读核验（2026-11-27，master `d06f42df`）。

## 1. 结论摘要

1. **取机制、不取形态**。omp 的三个机制值得吸收：criterion 级验收证据 + 派生的
   `ready_for_review`（goal）、内容寻址去重的经验条目（learn）、create/update
   语义分离 + frontmatter 注入防御的 SKILL 草稿。omp 的落地形态——项目根下的
   `.omp-toolkit/{learning,goals}` 文件目录——不采用（§3）。
2. **在既有子系统上演进，不另起平行概念**。goal = `core::goal` + `goal_judge` +
   `Coordinator::run_goal`（`goals.db` 升 v2）；learn = `crates/memory` 新增项目经验层；
   SKILL 草稿 = `create_skill` / `/distill` 的写盘路径收敛到同一渲染函数。
3. **先修六处顺带发现的真实缺陷**（§2.5）。它们不是本立项的「顺手改」，而是
   前置：新功能要建的每一层都压在它们上面。
4. 需要拍板的是 §7 的 D1–D9；其中 D3（judge 满意后是否直接 Done）是产品面决策，
   其余是工程取舍。

## 2. 现状盘点（实读证据）

### 2.1 goal：有循环与 judge，没有「证据」

| 事实 | 位置 |
| --- | --- |
| 模型只有 `Goal{id, description, status, created_at}` 与 `Checkpoint{seq, summary, created_at}`；状态 `Active / Paused / Done` | `crates/core/src/goal.rs:16-61` |
| 库在 `~/.dtcloud-code/goals.db`；`with_db` **每次调用新开连接并重跑 DDL**，无 WAL / busy_timeout / user_version，**没有项目维度**（不同项目的 goal 混在一张表里） | `goal.rs:95-119` |
| `append_checkpoint` 的 `MAX(seq)` 与 `INSERT` 在两个连接上完成（TOCTOU） | `goal.rs:215-234` |
| 循环：planner turn → executor turn → 落 checkpoint → judge | `crates/core/src/coordinator.rs:218-381` |
| judge 的输入只有 objective + checkpoint 摘要；`tools` 为空、`model: None`；60s 超时；宽松解析取最后一个 `{...}` | `crates/core/src/goal_judge.rs:66-183` |
| `satisfied=true` ⇒ **立即 `Done`，无复核**；judge 出错 ⇒「trusting agent」继续 | `coordinator.rs:321-378` |
| CLI：`--goal` / `--resume` / `run --goal-mode` / `--goal list`；`--goal` 的首条 prompt 参数未传入 `run_goal` | `crates/cli/src/main.rs:111-123, 211-216, 571-595`；`commands/mod.rs:131-176, 480-499` |
| TUI / Desktop / WebUI / serve 均无 goal 面 | 全仓检索（大小写不敏感） |

### 2.2 memory：全局键值库，没有项目经验层

| 事实 | 位置 |
| --- | --- |
| 单库全局 `~/.dtcloud-code/memory.db`，`entries(key, value, updated_at)` + FTS5；WAL + `synchronous=NORMAL`；无 busy_timeout、无 schema 版本；5000 条上限只在打开时清理 | `crates/memory/src/lib.rs:17-29, 77-138` |
| 两阶段固化：`extract_signals`（最近 80 条非 system 消息 → ≤10 条信号，**不落盘**）→ `consolidate`（只重写 `__memory_summary__` 一个键） | `crates/memory/src/consolidate.rs:49-162` |
| 触发只有 `dtcode memory consolidate`，且选的是**全局**最近会话，不分项目 | `crates/cli/src/commands/memory_cmd.rs:47-53` |
| 注入的「# Recent entries」实际是 `list()` 按 key 字典序的前 5 条——与「最近」无关 | `consolidate.rs:167-184` |

### 2.3 skills：解析器是逐行扫描，`create_skill` 有注入面

| 事实 | 位置 |
| --- | --- |
| frontmatter 取首个 `---` 之前；逐行 `key: value`；**后行覆盖前行**；`trim_matches('"')` 不反转义 | `crates/core/src/skills/mod.rs:289-320` |
| 裸名查找跨命名空间多命中 ⇒ 返回 `None`：用户技能与 builtin 同名会让裸名调用失效。源码注释与调研笔记写的「覆盖」与实际不符 | `skills/mod.rs:384-403`；`skills/tests.rs:769-799` |
| `create_skill`（仅 Desktop）把 `description` **原样插进** `description: "{description}"`；非原子覆盖；写散文件 `.md` 而非 `<name>/SKILL.md`；不带 `name:` 键 | `desktop/src-tauri/src/commands/skills.rs:133-151` |
| `/distill` 让 agent 自己写 `.dtcloud-code/skills/<name>/SKILL.md` | `crates/core/src/distill.rs:84-88` |

### 2.4 约束面（决定了「状态放哪、谁来写」）

- **沙箱**：WorkspaceWrite 下，路径任一分量为 `.dtcloud-code` 即拒写；ReadOnly 只放行
  `.dtcloud-code/plans/`（`crates/permission/src/sandbox.rs:22-29, 214-227, 239-244`）。
  而 `check_sandbox` 只检查 `path / file_path / file / source / destination` 这几个
  参数名（`crates/core/src/agent/mod.rs:198-226`）——`remember`、`todowrite` 因此在
  用户数据目录落盘而不经过路径检查。**结论：项目级状态要么放用户数据目录（沙箱
  外），要么由宿主侧工具/命令写入；不能指望模型用 `write_file` 写进 `.dtcloud-code/`。**
- **信任门**：`[workspace].trusted_paths` 只管项目层 hooks 与 agents（未信任 ⇒
  fail-closed）；**skills 与 slash command 的加载器没有信任检查**
  （`crates/config/src/trust.rs`；`crates/core/src/hook.rs:577-579`；`agents.rs:72, 144-152`）。
- **写入原语**：`util::atomic_write` 是覆盖式、会留 `.bak` 同级文件、不查 symlink；
  tool-builtin 的 `fs_atomic` 用 NamedTempFile 但只查末级 reparse point，且是
  `pub(crate)`。全仓没有 noclobber 助手，没有跨进程文件锁（`file_locks.rs` 仅进程内）。
- **存储约定范本**：`automation_store`——WAL + `synchronous=NORMAL` + `busy_timeout=5000`
  + `user_version` 迁移 + tempdir 用例 + 损坏库可诊断（`crates/core/src/automation_store.rs:151-231, 571-640`）。
- **项目身份**：`last_session.json` 以 canonicalized cwd 字符串为 key
  （`crates/core/src/session_store/query.rs:268-309`）；每个调用点各自拼这个 key。

### 2.5 顺带发现的真实缺陷（列为前置，见 §5 S0）

| # | 缺陷 | 位置 | 为什么是前置 |
| --- | --- | --- | --- |
| a | `create_skill` 原样插值 `description`：含 `"` 或换行的描述可以闭合引号后追加 `allowed-tools` 等任意键——**技能 ACL 可被一段描述文本改写** | `desktop/.../skills.rs:148` | SKILL 草稿化要复用这条写盘路径 |
| b | `[goal].judge_model` 是死配置：判定请求 `model: None`，CLI 始终传 executor 的 provider | `goal_judge.rs:79`；`commands/mod.rs:448-452` | criterion 级判定更该用独立模型 |
| c | `goals.db` 不满足本仓自己的存储约定（迁移可重复、失败可诊断、并发安全） | `goal.rs:95-119` | v2 迁移要在它上面做 |
| d | `/distill` 提示词让 agent 写 `.dtcloud-code/command/`（单数），加载器读 `.dtcloud-code/commands/`（复数）——蒸馏出的命令落在不被加载的目录 | `distill.rs:87`；`slash_command.rs:32` | 「经验 → 草稿」与 distill 共享产出目录约定 |
| e | `--goal list` 的空列表提示让用户带第二个参数当「首条 prompt」，但 goal 分支调用 `run_goal(&real_id)` 时**没有传 prompt**——该参数被静默忽略 | `main.rs:580`；`commands/mod.rs:491` | criterion 起草（D4）需要首轮上下文；S2 顺手把 prompt 接成 planner 的首轮输入 |
| f | `remember` 工具的描述（模型可见）仍写着旧路径 `~/.dtcloud-code/memory/`，实际存储早已是 `memory.db` | `crates/tool-builtin/src/memory_tools.rs:24` | 模型按错误路径推理存储位置；项目经验层要复用这套工具描述 |

## 3. omp 的做法与逐项取舍

| 机制（omp） | 取 / 不取 | 理由 |
| --- | --- | --- |
| 项目根 `.omp-toolkit/{learning,goals}`，随 repo 走 | **不取形态，取「项目维度」** | ① 与沙箱对 `.dtcloud-code` 的保护直接冲突（§2.4）；② 从仓库克隆来的文件树里可预埋 symlink/reparse point，写路径要全链校验；③ 一文件一 JSON 随 git 合并易冲突；④ 未经评审的经验自动进仓库等于把内部信息提交上去。项目维度改用 `project_key`（§4.4）表达 |
| lessons 以内容哈希寻址去重（FNV-1a 64 位，冲突时重读比对） | **取思想，换载体** | 哈希作主键即可天然去重；用 SHA-256 前 16 hex（workspace 已依赖 `sha2`），64 位哈希的冲突分支不再需要 |
| `learn skill create` = noclobber、`update` = 必须已存在 | **取** | 草稿是「待评审的产出」，不能静默覆盖已有技能 |
| name/description 经 JSON 引号化防 YAML 注入；正文首行不得为 `---` | **取目标，换实现（D6）** | JSON 字符串字面量是合法 YAML 标量，但我们的解析器不是 YAML 解析器——`\"` 会原样留在值里。对我们的解析器，拒绝式校验更可靠 |
| goal：objective 固定 + criterion 级 evidence + 派生 `ready_for_review` | **取数据模型** | 正对 §2.1 的缺口：今天「完成」只凭 judge 读 checkpoint 摘要 |
| 证据是自由文本，语义核对交还给人 | **升级（D5）** | criterion 可带验证命令，由宿主执行取退出码——比「模型说它过了」客观 |
| `state.lock` 文件锁；temp + fsync + 原子 rename | **不取锁** | SQLite 事务即互斥；原子写在 SQLite 里是天然的 |
| `schema_version` 字段校验 | **取目标，换机制** | 沿用本仓 `PRAGMA user_version` 约定 |

## 4. 设计

### 4.1 goal v2：criterion 级证据 + 派生的 `ready_for_review`

存储：`goals.db` 升 v2（`user_version` 1 → 2），打开路径对齐 `automation_store` 范式。

```sql
-- v1 → v2（可重复执行；旧行保持可用）
ALTER TABLE goals ADD COLUMN project_key TEXT NOT NULL DEFAULT '';  -- 空串 = 迁移前的全局 goal
CREATE TABLE IF NOT EXISTS goal_criteria (
    id             TEXT PRIMARY KEY,
    goal_id        TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
    idx            INTEGER NOT NULL,
    description    TEXT NOT NULL,
    verify_command TEXT,                 -- 可选：宿主执行的验证命令（D5）
    evidence       TEXT,                 -- 证据正文（模型记录 / 命令输出摘要）
    evidence_kind  TEXT,                 -- 'agent' | 'command' | 'human'
    recorded_at    TEXT,
    UNIQUE (goal_id, idx)
);
```

约束：criterion ≤ 32 条、文本 ≤ 4096 字节（与 omp 同上限）。

`ready_for_review` **不落库，读时派生**：`criteria 非空 且 每条 evidence 非空`。
落库成状态会在证据回退时多一处要回写的真相；派生量没有漂移问题。没有 criterion
的 goal（迁移前的旧行、用户选择不写 criterion）保持今天的 judge-only 行为。

循环（`run_goal`）的三处改动：

1. **证据由工具产生，不是由 checkpoint 摘要暗示**。新增 goal 专属工具：
   - `goal_record(idx, evidence)`：模型记录证据（`evidence_kind = 'agent'`）；
   - `goal_verify(idx)`：宿主执行该 criterion 的 `verify_command`，把
     `{exit_code, 耗时, 输出尾部 ≤ 2 KiB}` 记为证据（`evidence_kind = 'command'`）。
     **执行走 `bash` 工具同一套权限门与沙箱，不新增旁路**：命令文本在自动起草的
     情况下来自模型，必须按模型提议的命令对待。
2. **judge 看得见证据**：输入从「objective + checkpoint 摘要」扩为「objective +
   criteria + 每条证据」；判定提示改为逐条评估而非整体印象。
3. **终态按 D3**。

### 4.2 learn：memory 的项目经验层

存储：`memory.db` 新表（引入 `user_version` 迁移；该库目前没有版本号）。

```sql
CREATE TABLE IF NOT EXISTS project_lessons (
    id             TEXT PRIMARY KEY,      -- normalize(lesson) 的 SHA-256 前 16 hex
    project_key    TEXT NOT NULL,
    lesson         TEXT NOT NULL,         -- ≤ 2000 字符
    context        TEXT NOT NULL DEFAULT '',  -- ≤ 400 字符：何时/何地学到
    source_session TEXT,
    created_at     TEXT NOT NULL,
    last_seen_at   TEXT NOT NULL,
    seen_count     INTEGER NOT NULL DEFAULT 1,
    promoted_skill TEXT                   -- 已提升为 SKILL 草稿时记技能名
);
CREATE VIRTUAL TABLE IF NOT EXISTS project_lessons_fts USING fts5(
    lesson, context, content='project_lessons', content_rowid='rowid');
```

- 输入约束同 omp：lesson ≤ 2000 字符、context ≤ 400 字符、控制字符只允许 `\n` `\t`。
- **去重即更新**：同内容再次 learn ⇒ `seen_count + 1`、`last_seen_at = now`。热度是
  检索排序的信号，不是垃圾。
- 检索与注入：FTS5 + `project_key` 过滤；每轮系统提示注入当前项目 top-k（默认 3）
  经验，排序 `recency × seen_count`，单条截断，与现有 `# Memory` 块并列。注入体积
  对上下文预算的影响需实测（§8）。
- **工作区根必须显式传入**，不得取进程 cwd：daemon / serve 下多会话各有工作区，
  `DTCLOUD_CODE_PROJECT_ROOT` 是进程级全局、只反映最后构建的 agent
  （batch10 S2a 的「沙箱根错位」同款教训）。

### 4.3 SKILL 草稿化：一条写盘路径，拒绝式 frontmatter

- 单一渲染函数 `skills::draft::render(name, description, body) -> Result<String>`，
  `create_skill`、lesson 提升、`/distill` 的落盘全部走它。规则（D6 推荐）：
  `name` 走既有 `validate_skill_name`（并补拒 Windows 保留名）；`description` 单行、
  无控制字符、不含 `---`、不以引号开头/结尾；正文首个非空行不得为 `---`。
- 写盘：`create` = noclobber（已存在即 `AlreadyExists`），`update` = 必须已存在；
  temp + `sync_all` + 原子 rename；目标路径逐级拒绝 symlink / reparse point。
  为此新增一个共享助手（§4.4 的 `fs_safe`），把 `util::atomic_write` 与 `fs_atomic`
  两套做法里对的做法收拢。
- 解析器同步修两处：frontmatter 终止符必须是**整行** `---`（今天 `find("---")` 会
  被 description 里的 `---` 截断）；重复键不再「后行覆盖前行」。
- 提升路径：`dtcode memory promote <lesson-id> --name <skill>`（以及后续 Desktop
  经验面板的「提升为技能」）→ 生成草稿到项目 `.dtcloud-code/skills/<name>/SKILL.md`。
  这是**唯一**让经验随 repo 走的路径，且经过人：草稿要评审后才提交。

### 4.4 共享基座

- `project_key_for(root: &Path) -> String`：把今天各调用点各自拼的 canonical cwd
  key 收成一个函数（`last_session.json`、lessons、goals 共用）。
- `core::fs_safe`：noclobber / 已存在才写 两种语义 + 逐级 symlink/reparse 校验 +
  原子 rename。若将来确需跨进程文件锁，`std::fs::File::lock` 自 Rust 1.89 稳定、
  恰为 workspace MSRV，不必引依赖（S4 前编译验证，§8）。

## 5. 切片方案（拍板后开工；每片独立 commit）

| 片 | 内容 | 门禁 |
| --- | --- | --- |
| **S0 前置缺陷** | §2.5 的 a–d、f：`create_skill` 改走拒绝式渲染 + 原子写；`judge_model` 按 D9 处理；`goals.db` 打开路径对齐存储约定；distill 提示词目录名更正；`remember` 描述里的旧路径更正（e 归 S2） | quick（c 若含 v1→v2 结构迁移则并入 S1 走 full） |
| **S1 goal store v2** | 迁移 + `project_key` + criteria 表；空库→v2、v1→v2、重复执行、损坏库各一条回归用例 | **full**（迁移代码） |
| **S2 goal 证据闭环** | `goal_record` / `goal_verify` 工具；judge 输入扩展；D3 终态；CLI `dtcode goal <list\|show\|focus\|record\|approve>`（`--goal list` 保留为别名）；`--criterion`；首条 prompt 接入 planner 首轮（缺陷 e） | quick |
| **S3 项目经验层** | `project_lessons` 表 + FTS；`learn` 工具；top-k 注入；`dtcode memory <learn\|lessons\|forget>` | **full**（迁移代码） |
| **S4 SKILL 草稿** | `skills::draft::render` + `fs_safe` + `memory promote` + 解析器两处修复 + 更正「覆盖」注释 | quick |
| **S5 固化管线产经验** | `consolidate` 的第二产物：从会话提炼项目经验候选（opt-in，默认关）；先离线回放历史会话评估准确率再决定是否默认开 | quick |
| S6（可选） | TUI `/goal`、Desktop goal / 经验面板 | 另议 |

顺序 S0 → S1 → S2 与 S0 → S3 → S4 两条线可并行（S4 依赖 S3 的 `promoted_skill`）。
全部基于届时最新 `origin/master`。

## 6. 非目标

- omp 的项目内 `.omp-toolkit` 文件目录形态；`state.lock` 文件锁。
- 独立建模的里程碑（omp 的 `current_milestone` 在笔记里只有一个指针字段，存储
  未覆盖）：首期用既有 checkpoint 序列表达进度。
- magic 计划-校验管线、WASM 语法包、DAP 等（调研阶段已排除，不重复）。
- 跨团队的经验共享服务——只保留「SKILL 草稿随 repo、经评审」这一条受审路径。
- TUI / Desktop / WebUI 的 goal 与经验面板（S6 另议）。

## 7. 拍板点

| # | 决策 | 推荐 | 备选与代价 |
| --- | --- | --- | --- |
| D1 | 经验存哪 | **SQLite：`memory.db` 新表，按 `project_key` 归属** | 项目内 JSON 文件（omp 形态）：要解决沙箱冲突、symlink 全链校验、git 合并冲突、经验入库四个问题，收益只有「随 repo 走」，而这件事已由 §4.3 的 SKILL 草稿承担 |
| D2 | goal 存哪 | **`goals.db` 升 v2** | 迁到项目内文件：同 D1 的四个问题，且要丢弃既有 `--resume` 数据 |
| D3 | judge 满意后的终态 | **(a)** criterion 证据齐全 + judge 满意 ⇒ `Done`；证据不齐 ⇒ 保持 active，并把 judge 的理由作为「还缺哪条证据」回灌给 planner。judge 关闭时照旧停在可派生的 `ready_for_review`，由人 `goal approve` | (b) 一律等人 approve：更稳，但改变了现有 `--goal` + judge 用户「跑完即 Done」的体验 |
| D4 | criterion 从哪来 | **`--criterion` 可重复；省略时由 planner 在首轮起草并落库**，`goal show` 可见、`goal focus` 可改 | 必须显式给出：非交互的 `dtcode --goal "..."` 用不了 |
| D5 | 证据强度 | **criterion 可选 `verify_command`，宿主执行取退出码** | 仅自由文本（omp 原样）：实现简单，但证据是模型的自述 |
| D6 | frontmatter 防御 | **拒绝式校验 + 修解析器**（整行 `---` 终止、重复键不覆盖） | JSON 引号化 + 让解析器支持转义：兼容真 YAML，但要重写解析器，且现有 `trim_matches` 行为对存量技能是语义变更 |
| D7 | 经验怎么采 | **两者都要、分两步**：显式 `learn` 工具（S3）+ 固化管线自动产出（S5，opt-in） | 只留其一：只靠工具则漏掉 agent 没意识到该记的经验；只靠管线则噪声不可控 |
| D8 | 项目层 skills / commands 是否纳入信任门 | **纳入**：未信任仓库 fail-closed，与 hooks / agents 同语义 | 维持现状：克隆的仓库可经 `.dtcloud-code/skills` 把任意指令注入系统提示。**这是跨切片的行为变更，建议单独评审** |
| D9 | `judge_model` | **接通**：配置了就用独立 provider 做判定，否则复用 executor | 删除该配置：省事，但 criterion 级判定恰恰最该换一个模型做 |

## 8. 风险与待证项

- **`project_key` 的稳定性**：以 canonical cwd 为 key，worktree、目录改名、大小写
  归一差异都会让经验「失联」。沿用 `last_session.json` 的既有口径，接受该限制；
  不在首期发明新的项目标识。
- **自动产出的准确率未知（S5）**：固化管线提炼经验的准确率没有数据。S5 必须先
  用历史会话离线回放评估，再决定默认开关；默认关。
- **注入体积**：top-k × 单条上限对上下文预算的影响要实测；需要时并入 token 预算
  体系（batch8 S6 的出参预算是另一侧，不可直接复用）。
- **`File::lock` / noclobber 的 MSRV**：`std::fs::File::lock` 标称 1.89 稳定，
  本 RFC 未做编译验证；S4 开工前先验证，不行则 noclobber 用 `create_new` 语义、
  锁交给 SQLite。
- **`goal_verify` 的权限姿态**：在 `plan` 模式或 automation 的 restricted 姿态下，
  验证命令会被权限门拒绝——证据记为「未能验证」而非失败，行为要在 S2 的用例里钉住。
- **D8 的行为变更面**：把项目层 skills 纳入信任门会让未信任项目的既有技能停止
  加载。需要在设置里有明确的「信任此工作区」入口，否则用户只看到技能消失。
- **笔记的证据边界**：omp 侧机制以笔记为准，上游源码不可复核；本 RFC 只依赖
  笔记有原文支撑的部分。
