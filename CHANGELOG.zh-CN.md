# 更新日志

本文件记录了本项目所有值得注意的变更。

## [Unreleased]

## [0.11.0] - 2026-12-18

### ACP 服务端出口（`dtcode acp`）与桌面端多会话工作

- **ACP 服务端**（`crates/cli/src/commands/acp_serve/`，batch14 RFC S1–S4）：
  新增 `dtcode acp`，以 NDJSON JSON-RPC 2.0 向 ACP 宿主提供会话面。
  `initialize` / `session/new` / `session/prompt` / `session/update` 支持
  文本/思考分片合并与工具卡片状态机；`session/request_permission` 只提供一次性
  `allow_once` / `reject_once`，超时/断连 fail-closed；取消安全行帧、EOF 收敛、
  畸形输入解析错误与 turn 期间 prompt 繁忙拒绝；S4 生命周期补齐
  `session/load` / `resume` / `list` / `delete`、`set_model`、`set_mode`
  （`plan` / `build`，热重建权限门与文件/网络沙箱）和 `set_config_option` 及
  模型 `configOptions` 选择器。ACP 会话使用 `acp-` 前缀，list/load/delete
  只操作本入口会话，避免触及其他客户端会话。
- **桌面端多会话**：按会话并行 turn 与显式取消、chat 事件按会话 id 分流、
  每会话事件缓冲/回放与已结算状态缓存、两路对话并列展示与三种布局切换、
  会话状态徽标、按会话隔离工作区（会话菜单创建/释放独立 worktree、孤儿
  worktree 回收、相对路径工具按会话工作根解析）、对话优先三栏布局与会话线程切换。

### 上下文工具、平台修复与安全加固

- **上下文/工具**：`/recall` 从压缩归档召回原始消息；上下文窗口回填；退出时
  报告仍存活的后台任务（只报告不终止）；文件工具与 bash 按会话工作根解析
  相对路径；底座工具按工作区检测注册；内置技能在 WebUI `/api/skills` 与技能
  面板可见。
- **安全/加固**：项目信任升级为「路径 + 内容」双判并覆盖项目 skills；检索类
  工具拒绝把范围放大到文件系统根；MCP argv 中的密钥环境变量不再展开；Windows
  bash 命令行走精确 MSVC CRT 转义并保留非 ASCII UTF-8 参数；原子写遵循 umask
  并保留已有文件权限；TUI 阻塞子进程移出事件循环并节流流式重绘；Windows 全量
  门禁修复（cfg 门控、cargo-deny 参数探测、`GetComputerNameExW` 主机名兜底、
  优先 Git Bash 而非 WSL 启动器、`auto_fix` 复用解析、webui 时序测试稳定化），
  以及协议 schema/i18n/打包门禁加固。

### dt_frame 底座支持——继 DTCloud 之后的第二个一等支持的底座

dt_frame 是 GoFrame 的 Rust 复刻加 `dtadmin` 管理后台，业务代码写在工作区检出的
`crates/dtadmin` 内；因此与 DTCloud 的“全局托管克隆”不同，这里的一切都按**当前工作区**判定。

- **运行时**（`crates/core/src/dtframe/`）：工作区检测（根 manifest 的 `package = "dtframe-error"`
  重映射、`crates/dtadmin/src/app.rs`、或 `Cargo.lock` 里的包名），注入 system prompt 的约定上下文，
  编辑后校验提示（点名 `static/*` 编译期嵌入、`sql/init*.sql` 的种子只在空库写入这两个启动期陷阱），
  业务模块与 crate 索引，业务模块脚手架生成器。
- **技能**：`dtframe-module`（开发手册：1 个新文件 + 4 处插入）、`dtframe-server`（联调服务与重启时机）、
  `dtframe-setup`（工具链、取得工作区、可选真库）。都不带 `allowed-tools`——该白名单会拦下正文要求调用的工具。
- **工具**：`dtframe_modules`、`dtframe_scaffold`（只写 handler 新文件，另给四处现有文件生成待应用片段）、
  `dtframe_validate`（cargo check/clippy/test/fmt，限时且不与联调服务共用 `target-ui` 构建目录）、
  `dtframe_server`（联调服务，跨平台进程处理——现有 `dtcloud_server` 只支持 POSIX）。
  与 DTCloud 的 4 个工具一样无条件注册，工具总数 28 → 32。
- **CLI**：`dtcode init dtframe`（检测工作区与工具链、按需生成 AGENTS.md——`--force` 覆盖前先备份、
  可选克隆上游参考源码、可选首个业务模块）、`dtcode new dtframe <name>`（把工作区克隆为新项目，
  有参考克隆时用 `--reference-if-able` 借对象）、`dtcode update dtframe`（托管参考源码，不在默认更新目标里）。
- **Desktop**：`DtFramePanel`（工作区/工具链/参考源码状态、新建模块、模块列表与详情），
  5 个 Tauri 命令与工具共用 core 里的同一份生成器。
- **底座工具按检测裁剪**：CLI 装配（provider_setup）只在对应底座被检测到时才注册
  DTCloud/dt_frame 的 8 个工具（`dtcloud::detect_dtcloud` / `dtframe::current_workspace`，
  与上下文注入同源），两个底座都缺席的会话不再每请求背着这 8 份 schema。Desktop 保持
  全量注册（registry 启动时构建一次、跨项目切换不重建）。
- **内置技能在 WebUI 可见**：`/api/skills` 现在列出编译期嵌入的技能（名称 + 描述 +
  `builtin` 标记）；WebUI 技能面板带“内置”徽标展示，不再只扫磁盘技能目录。
- **文档与修正**：中英文 README 的技能表与工具表；修正过期的工具计数（27/39 → 32/44）与
  `dtcloud_validate` 的只读标记；受管组件“未安装”提示按组件指向各自的 init 命令。

## [0.10.1] - 2026-12-06

### 内嵌 WebUI 安全修复 + Linux 进程检测修复

为让自更新通道带上 dompurify 修复而切的补丁版；`0.10.0` 的发布包（2026-11-20
构建）早于该修复，且未在更新通道上激活。

- **安全**：WebUI/桌面 SPA 的 `dompurify` 升级到 **3.5.1**（GHSA-hrxw-jjj6-2g2j，
  high，`SAFE_FOR_TEMPLATES` 绕过；GHSA-qm7q-q8h9-jg8q，medium）。`dtcode`
  二进制经 rust-embed 内嵌 SPA，升级 CLI 即带上本修复。
- **修复（Linux）**：`pid_alive` 不再把越界 PID 误判为存活——外部 `kill` 收到
  被 `u32` 截断成负数的 `pid_t`，`kill(-1, 0)` 对整个进程组成功，dt_frame
  server 的过期状态因此永不清算。
- **修复**：满载机器上完整门禁的三处假红（e2e 队列用例竞态、desktop 测试异步
  超时、daemon webServer 超时余量）。
- **强化**：Rust 测试不再读写真实的 `~/.dtcloud-code`（会话库、provider 健康、
  TUI 状态、工具产物全部隔离；`test-db-isolation` dev-dependency feature 让下游
  crate 的测试也离开真实库）；ts-rs 绑定导出测试不再与改工作目录的单测竞态；
  e2e daemon 使用独立 IPC socket（不再停掉用户正在运行的 daemon），
  `npm run test:e2e` 先显式构建 `dtcode`，编译不再藏在 Playwright webServer
  超时窗口里。

## [0.9.0] - 2026-11-07

### Headless 与生态批次：结构化输出、插件市场、网关探测

- **Headless 结构化输出**（对标五家 CLI headless 横评——Claude Code / Codex
  / Gemini / Copilot / OpenCode）：`dtcode run --output-format json`
  （stdout 单个 result 对象：result/session_id/is_error/usage/rounds/
  tool_calls/duration_ms；tracing 自动改道 stderr 保证 stdout 可直接
  `jq`）与 `--output-format stream-json`（JSONL 实时事件流，复用
  `StreamEvent` serde 形状，首行 `system/init`）。退出码契约：成功 0 /
  agent 错误非 0 / `--max-steps` 耗尽 **53**（`subtype=max_turns`）/ 取消
  0 但 `subtype=cancelled`。`-o <file>` 落最终回复（失败也保留半截输出）。
  `-` prompt 占位符从 stdin 读任务。协调器路径（`--planner`/`--goal`）
  经新增 `StreamEvent::Phase` 分段支持（result 只取 execute 阶段增量）。
  会话链：`--session <id>`（恢复历史含 tool_calls）与 `--continue`（本项目
  最近会话），与 `chat --resume` 共享 sessions.db；协调器路径
  （`--planner`）同样支持——planner 与 executor 共享同一会话（先恢复
  历史、后按运行顺序追加，转录呈"任务→计划→执行"序列），`--goal` 除外
  （checkpoint 持久化正交）。
- **run 持久化修复**：一次性 `run` 从不 flush 会话 batcher（tick flush
  赛不过进程退出）——headless 会话落库为空，`--session`/`--continue`
  恢复不到任何历史。run 现在在保存最近会话指针前调用
  `batcher::flush_barrier()`。
- **`--add-dir`**（可重复，仅绝对路径）：扩展 workspace-write 可写集，
  复用 `/add-dir` 的 extras 管道；默认 untrusted 审批下非工作区写仍
  fail closed。
- **ask_user 非交互降级**：非 TTY stdin（CI）下工具立即按 `Unanswered`
  返回，不再对"打开但静默"的 runner stdin 无限阻塞（即 Copilot
  `--no-ask-user` 针对的陷阱）；交互 TTY 行为不变。
- **插件市场**（机制移植自 DeepSeek Harness `ctx.pluginMarket`）：可配置
  `[plugin_market].index_url` 返回 `{version, plugins:[…]}` 目录；
  `dtcode plugin market [--refresh]` 浏览（已安装/官方标记，按源分桶
  1h TTL 缓存）；`dtcode plugin install <名字>` 大小写不敏感解析名字，
  安装仍走既有 git clone 管道（索引只做发现，不扩大供应链面）。
  config loader 合并函数补 `plugin_market` 段规则——新增 config 段必须
  同步更新合并函数，否则用户配置被静默丢弃。
- **网关档位探测**（DT-AI-Free）：网关已按设备档位路由（探索者→奇点），
  静态兜底清单只覆盖最低档。`core::gateway_probe` 以 `max_tokens=1`
  并发实测已知模型（200 可用 / 403,503 拒绝），结果按 base URL 缓存
  24h，重建 models 清单（默认模型恒居首、被拒摘除、实测候选拼尾）。
  接入 serve/daemon 装配与桌面模型面板（三端一致）；一次性 CLI 跳过
  探测避免冷启动延迟。
- **CI 守门**：AtomGit Actions workflow（`.gitcode/workflows/
  quality-quick.yml`，过 validate API）在 master push/MR 上跑
  quality:quick；平台 Runner 不可用期间，本机兜底 watcher
  （`scripts/install-local-ci.sh`）在隔离 worktree 里对新 master 提交
  自动跑 quality:quick（systemd user 服务）。Playwright expect 超时
  5s→10s（满载 e2e flaky 根治）。

### 对标 Batch 6：韧性、截断续写、MCP OAuth 与工作区信任（6.1–6.5）

- **MCP OAuth**（6.1）：core `mcp_oauth` 客户端（RFC 9728 401 提示 + well-known
  的 issuer 发现、PKCE(S256) 授权码交换、刷新、DCR 动态注册）+ 凭据存储
  （`~/.dtcloud-code/mcp-credentials.json`，原子写，unix 0600，含余量的过期
  判断）+ `CredentialTokenSource` 适配器（每次调用读盘，多进程 login/logout
  即时生效；刷新串行化防双花；过期自动刷新回写）+ `HttpTransport` OAuth
  bearer 支持（401 恰好一次刷新重试，wiremock 覆盖）。新 CLI：`dtcode mcp
  login <server>` / `status` / `logout <server>`；有凭据的 http server 发
  OAuth bearer，其余保持匿名/静态头。
- **输出截断检测 + corrective nudge**（6.2，对标 Pi #10799 print 截断检测 /
  OpenHands #17864 corrective nudge——无同行做全自动续答）：新增
  `Chunk::OutputTruncated` 信号，双 provider 归一化（OpenAI
  `finish_reason=length`、Anthropic `stop_reason=max_tokens`，流式与收集式
  `complete()` 都覆盖）；agent 循环保留部分文本、注入非持久化的
  `[SYSTEM: ...]` user 角色 nudge（「从截断处继续，不要重复已输出内容」），
  有界重试最多 2 次——第 3 次截断改为在尾部追加可见注记，不再循环。续跑
  消息只追加不重排（prompt cache 友好）。
- **工作区信任模型**（6.3）：新增 `config::trust`——fail-closed 门控已接线：
  不受信工作区丢弃项目级 MCP server（回落用户层条目）且不加载项目 hooks，
  并一次性提示；`[workspace].trusted_paths` + 新 CLI `dtcode workspace
  trust [path]` / `list`。
- **token 端点错误加固**：token 端点失败只回显 HTTP 状态码与标准 `error`
  短码，响应体绝不进错误文本（OAuth 错误体可能回显 code/token 片段；共享
  脱敏启发式的长度阈值盖不住所有真实密钥形态，如短尾段 `sk-live-…`）。
- **sessions.db 损坏自恢复**（6.4，对标 Codex 0.161 SQLite 损坏检测 #49701 /
  gemini-cli 状态原子持久化 #29499）：打开会话库时先跑 `PRAGMA integrity_check`；
  检出损坏时把库文件连同 `-wal`/`-shm` 一并改名为
  `sessions.db.corrupt-<unix时间戳>`（绝不覆盖，同秒冲突追加 `-<n>` 后缀），
  再经 `init_db()` 重建空库并一次性 `tracing::warn!` 告警。硬性 I/O 失败
  （busy/cantopen）仍原样报错，不会被「恢复」吞掉。幂等：对同一损坏文件
  重复启动不堆积备份。
- **工具循环副作用 fail-fast**（6.5，对标 MiMo v0.1.15 串行门禁）：副作用工具
  （`read_only() == false`，如 bash/写文件族/subagent）真正执行且失败后，同一轮
  后续副作用调用直接跳过并落账合成拒绝（指明失败工具与错误摘要），不再在
  不一致状态上盲写空转；只读调用保留供诊断。执行前拒绝（权限门、文件/网络
  沙箱、guardian、注册表过期、文件锁冲突、工具不存在、参数不可解析）一律
  不武装跳过——状态未变，后续调用保留各自的门控裁决。跳过状态仅限单次
  `handle_tool_calls` 调用，不跨轮泄漏。新增 4 个 dispatch 回归测试。

### 修复：桌面端切换模型立即生效 + 配置写回卫生

- **切换立即生效**（根因修复）：`switch_model` 此前只写 config.toml +
  发事件，`AppState` 里缓存的 provider 实例永不重建——**显示切了、实际
  对话仍走旧模型**。现落盘后重建 provider/registry（会话保留，下一条
  消息即走新模型），且写回前先 fail-fast 验证目标 provider 可构造
  （选到无 key 模板时直接报原因，不再落盘半切换状态）。
- **写回走用户文件层**：新增 `config::load_user_layer`（只读
  ~/.dtcloud-code/config.toml，不含 env 探测与免费通道注入），switch_model
  以它为基底 load → modify → save——**env 探测条目的明文 key 与注入通道
  不再被落盘**（此前切换会把明文 DeepSeek key 和 DT-AI-Free 一起写进
  config.toml）。用户显式切换到免费通道时固化净化形态条目（extra 清空，
  设备身份装配时动态注入）。
- set_model_config 保存列表时剔除内置免费通道（运行时注入，绝不落盘）。
- 桌面端 ensure_initialized/build_agent_components 收口到统一转换入口
  `provider_config_from_entry`（第 9 处漏网装配点，顺带修复 model_alias/
  compat 被静默丢弃）；两处重复的内联构建合并。
- 限制说明：切换目标是 env 探测来源 provider（如 deepseek-chat）的具体
  模型时，模型级选择不持久化（重启回落该 provider 默认模型）——env 条目
  本就不落盘；provider 级切换不受影响。

### 公众号关注激活（Batch 5，参考 dtcloud_work_buddy 移植）

免费通道的配额激活闭环：扫码关注公众号把微信身份绑到本机设备，解锁/提升
每日额度。v1 只做关注绑定主链路（二维码 + 激活状态轮询）；profile 资料
与 redeem 兑换码留待反馈（排期见 docs/plans/official_account_batch5.md）。

- **设备身份**：`~/.dtcloud-code/device-id`（UUID 首次生成持久化）+ 设备名
  （config `device_name` > 主机名兜底，统一加 `dc_` 产品前缀——网关管理
  后台一眼识别 DTCloud 设备）。与 work_buddy 各自独立（各一份
  设备额度，互不共享）。
- **provider 请求头透传**：内置免费通道的请求自动带 `x-device-id` /
  `x-device-name`——新增 `core::provider::provider_config_from_entry` 统一
  转换入口，收口原本散落 8 处的 ProviderEntry→ProviderConfig 装配（含
  `/model` 热切换与 desktop 直连），杜绝设备头在某条路径漂移丢失；desktop
  轻量直连（补全/审查）的公共请求器按通道名自行附头。
- **core 激活客户端**（`core/src/activation.rs`）：网关 `GET /v1/qrcode`、
  `GET /v1/activation` + 二维码 SVG 渲染（qrcode 0.14，前端 data URL 内联），
  全字段默认值兼容旧网关；单测 5 项（DTO 三形态/URL 拼接/SVG 冒烟）。
- **三端入口**：serve `GET /api/gateway/{qrcode,activation}`（过会话认证，
  协议测试覆盖 401）；desktop Tauri 命令 `fetch_gateway_{qrcode,activation}`；
  shared-ui `OfficialAccountSection`（transport 注入，WebUI 设置面板 +
  Desktop 设置·模型 tab 接入，未关注→二维码 / 已关注→额度卡，3s 轮询静默
  重试，zh/en 双语，5 项组件测试）。

### 内置免费通道 DT-AI-Free（参考 dtcloud_work_buddy 移植）

零配置开箱即用：网关 `https://free-gateway.zyfdtsite.com/v1`（OpenAI 兼容，
**不校验 Authorization、按设备限额**）以常驻 provider 注入，**不需要输入任何
api key** 就有可用通道。

- 新增 `crates/config/src/free_gateway.rs`：网关地址三级解析
  （`DTCODE_FREE_GATEWAY_URL` 环境变量 > config `free_gateway_url` >
  官方默认）；预置模型 `GLM-4.7-Flash` / `glm-5.3`（静态白名单快照）；
  占位 key 通过 provider 层非空校验（网关不校验）。
- 注入语义与 work_buddy 一致：常驻追加、同名手配跳过、只在
  `load()`/`load_or_auto()` 内存副本生效**绝不落盘**。
- 零配置首启（无 config、无 env key）默认模型自动落在 DT-AI-Free；
  已配 provider 的用户默认模型不变，免费通道自动成为 FallbackProvider
  降级链的兜底备选。
- 修正移植时引入的回归：`load_or_auto` 的"providers 非空"判据排除内置
  通道，否则配了 `DEEPSEEK_API_KEY` 但无 config.toml 的用户会被抢先返回、
  env 自动探测失效。
- 与 work_buddy 的差异：覆盖 env 改名 `DTCODE_FREE_GATEWAY_URL`；v1 不做
  启动拉取 `/v1/models` 自愈（后续批次）。

### 修复：checkpoint 元数据并发追加竞态 + 测试隔离

- 生产路径：`create_checkpoint` 的元数据追加改为整行（含换行）单次
  `write_all`——`writeln!` 可能拆多次 write，并发会话交错追加会把两行
  JSON 拼成损坏行。
- 测试隔离：checkpoint 测试经线程局部注入 per-test 临时元数据路径
  （与 session_store `effective_db_path` 同一注入范式），不再读写真实
  `~/.dtcloud-code/checkpoints.jsonl`，也消除并行测试的追加竞态
  （曾致 `create_list_restore_roundtrip` 与
  `restore_rejects_unknown_and_foreign_ids` 间歇性双双失败）。

### 并行工具执行（Batch 4，排期见 docs/plans/parallel_tool_dispatch_batch4.md）

模型单次响应内的**连续只读工具调用现并发执行**（对标 Codex/Claude Code 的
parallel tool calls）——探索期连发 5-10 个 read_file/grep/codegraph 不再线性
叠加耗时。写工具、bash 与交互式工具（ask_user/use_skill/subagent/
browser_tool/plan_exit）保持串行语义完全不变。

- Tool trait 新增 `parallel_safe()`（默认 false 显式 opt-in，与权限轴的
  `read_only` 解耦——ask_user 等虽只读但不可并行）；本轮 21 个只读工具
  opt-in：read_file/ls/glob/grep/read_image/check_quota/recall/code_review/
  dtcloud_modules + codegraph 只读 12 工具（含 web_fetch/web_search）。
- dispatch 三阶段改造：pre_admit（顺序准入判定）→ join_all 并发执行 →
  按原始顺序 finalize。session 消息与流事件顺序和串行执行逐条一致，
  三端消费者按 call id 原位更新，协议不变。
- 审批串行化：Agent 新增 `approval_lock`，ask 模式下并行批次的交互审批
  逐个弹出不交错（TUI modal / serve 审批请求）。
- 取消语义不变：批次中途取消返回 `Err(Cancelled)`，不落账为工具错误。
- 回归测试 6 项：并发确证（重叠计数，非计时断言）、非并行断批、消息顺序、
  取消传播、审批串行化、read_only 未 opt-in 保护。

## [未发布]

## [0.8.0 — 2026-09-03]

### 修复：lsp diagnostic 未就绪误报 clean（真机验证第三轮）

真实 agent 会话（DeepSeek + rust-analyzer）发现：RA 冷启动跑 cargo check
需十几秒，此前的固定 300ms 重试窗口内 pull 与推送缓存均空 → 把"还没算完"
误报成 "No diagnostics: file is clean"。现改为就绪感知轮询（500ms 间隔、
上限 15s）：pull/推送非空即返回；该 URI 收到过（含空）推送且 pull 为空才判
真干净；超时未就绪返回 not-ready 提示（建议重试或走 bash），绝不误报。
真机验证：agent 精确报出注入的 L13 类型错误（expected i32, found &str）。

### lsp_query 补 `diagnostic` 查询（排期 C3）

`textDocument/diagnostic`（LSP 3.17 pull 模型）——agent 改完文件可直接向语言
服务器拉取诊断（severity/行号/来源/消息），不再只能 bash 跑 cargo check。
服务器不支持 pull 时返回可读提示；`documentSymbol` 经核对本已实现（ROADMAP
相关失实文案已修正）。client capabilities 增 diagnostic 声明。


### 新工具：`ast_search`（排期 C2）

tree-sitter Query（S-expression）结构化代码搜索——ast-grep 式"按 pattern 搜代码"
（P0 遗留 ast_grep 的空缺半边）：如 `(call_expression function: (identifier)
@callee)` 找全部函数调用并 capture 被调名。支持 Rust/Python/JS/TS/Go；
extensions 过滤、limit 截断（上限 200）、跨语言 pattern 校验。

### 修复：TaskWatcher Windows 丢事件（根因）

inbox 事件 watcher 只认 Create 事件，而 Windows 的原子写 rename 在
ReadDirectoryChangesW 上报 **Modify(Rename)**——事件被过滤导致跨进程子代理等待
超时（此前"偶发"实为读到 .tmp 中间态的竞态侥幸）。现接受 Create+Modify、只认
.json 终态、按 path 去重（写一次语义）。


### 工具能力：codegraph tree-sitter 化（排期 C1）

`list_symbols`/`read_symbol`/`find_references`/`trace_callers`/`trace_callees`/`trace_chain`
从 regex/行文本匹配升级为 tree-sitter AST 精确提取（新增 `ast.rs` 共享层：
grammar 注册、符号定义、标识符引用、函数范围、调用点）——注释/字符串字面量
中的伪符号与伪调用不再误报；无 grammar 语言（Java/C/C++）回落 regex。
`blast_radius` 基于 import 文件依赖图，与符号精度无关，维持现状。
同步兑现 ROADMAP 文档债：README 文案按实际实现（AST）重写。

## [0.7.0] — 2026-09-02

### 安全修复

- **browser 工具 SSRF 缺口**：URL 校验只拦字面内网地址，DNS 解析指向内网的场景可绕过。`validate_url_ssrf` 下沉到 `core::ssrf`（IP 字面量 + DNS 解析全量校验），browser 与 web_fetch/web_http 共用一份实现
- **apply_patch Windows 沙箱走私**：绝对路径检查用 `is_absolute()`，Windows 上无盘符的 `/etc/passwd` 不算绝对路径，`+++ b//etc/passwd` 可逃过沙箱。改 `has_root()`
- **permission 沙箱 Windows 误拒写入**：canonicalize 产生 `\?\` 前缀路径与词法归一化路径混比，工作区内新文件写入被误拒。统一 `strip_verbatim`
- **h2 依赖漏洞**：0.4.15 → 0.4.19（RUSTSEC-2026-0258）

### 功能：跨端能力对齐（B2）

- **serve turn 恢复**：`GET /api/chat/pending` / `POST /api/chat/resume`；恢复提示文案三端（REPL /resume、serve、desktop）收敛到 `session_store::resume_note`；WebUI 会话载入时展示恢复提示条，点击注入恢复消息
- **/checkpoint 服务化**：serve 创建/列出/回滚恢复点端点（回滚要求显式 confirm），WebUI `/checkpoint` 本地命令直调 API
- **/watch 服务化**：抽出 `core::watch`（CancellationToken 全程可取消），serve 启停/状态端点（最近 20 条执行记录），WebUI `/watch` 命令；CLI 复用 core 删除重复实现
- **`[verify]` TOML 配置段**：`verify.enabled/max_rounds/timeout_secs/commands` 暴露到 `dtcloud-code.toml`
- **/skill 可取消**：Esc/Ctrl-C 取消接线下沉到 `run_turn_with_ui`，与普通输入共用

### 修复

- **任务事件丢失竞态**：inbox 事件文件改原子写（temp+rename），watcher 读侧跳过空内容——Create 事件不再读到半截文件丢事件
- **desktop useChat 透传 pendingTurn/resumePendingTurn**（typecheck 漏网，vitest 不做类型检查）
- **plugin_install / DTCloud 环境准备等 async 调用方的同步 git clone / fs / 子进程统一 spawn_blocking**，不再阻塞 executor

### 工程

- **巨型文件拆分**：session_store（980 行）→ schema/persistence/query 三模块；provider_fallback 与 capabilities 数据类型下沉 types 子模块；公开 API 均保持不变
- **e2e 补齐**：pending-turn 恢复流、/checkpoint、/watch、SSE 中断恢复、离线重连、desktop Git 面板（+7 用例）；WCAG 测试等主题过渡落定后再扫
- **Windows 全量门禁清障**：本机首次完整跑通 `quality:full`；修复一批平台假设测试（bash /tmp、MSYS pwd、/bin/sh、路径分隔符）与两处真 flaky（temp 目录纳秒碰撞、axe 采样过渡色）
- **lint 强制**：三端 `no-console`/`no-explicit-any` 升为 error；新增 i18n 未使用 key 检测并入质量门禁
- **桌面 Cargo.lock 补锁**：browser 工具依赖（tokio-tungstenite 等）此前未在桌面 workspace 锁定

### 功能：desktop「打开项目」切换真正的项目根（2026-08-09）

此前资源管理器的「打开项目」只改前端文件树的显示根，AI agent 沙箱/工具调用仍锚定在应用启动目录。现新增 `set_project_path` Tauri 命令：校验目录后切换进程工作目录（agent 沙箱 / chat / solo / `#` 上下文引用均惰性读 `current_dir()`，下一条消息起自动锚定新项目），FileExplorer 接线并在切换成功时 toast 提示（中英 i18n）；CommandPalette 每次打开重新取项目根（消除缓存根在切换后过时）。+2 后端单测（错误路径）

### 修复：TUI 提问后永久卡「思考中」（2026-08-08，第三轮）

- **provider 等响应头无超时（根因）**：reqwest 只有 `connect_timeout(10s)`，TCP 连上但服务器不发响应头（半开连接/挂起的反代/网关）时 `send()` 永久挂起。`send_with_retries` 现给等响应头套 120s 超时（走重试退避，耗尽返回 `Timeout` typed error），错误响应读 body 套 30s 超时。+2 单测
- **bash `timeout_seconds` 无上限**：模型可传任意大值把工具挂住，现钳制 max 600s 并在结果注记生效值。+3 单测
- **TUI turn 期间无法取消（放大器）**：raw mode 下 Ctrl-C 变普通按键被丢弃、无任何 cancel 触发者，卡住只能杀进程。现 turn 期间 **Esc / Ctrl-C 取消当前 turn**（changes 面板打开时 Esc 保留关面板语义；审批模态不抢事件）；`Agent::reset_cancel_token` 解决粘性 token 跨 turn 复用。遗留见 `docs/REMAINING_TECH_DEBT.md` §7（SSE keepalive 重置 idle 超时、等响应头阶段取消非即时等）

### 优化轮：依赖清理 / 前端体验 / TUI 重构 / 测试隔离（2026-08-08，第二轮）

清账 `docs/REMAINING_TECH_DEBT.md` §5/§6 中的低风险项与小改进：

**Rust 清理**：

- **`once_cell` → `std::sync::LazyLock`**：全 workspace `Lazy` 用法统一替换，tool-codegraph / tool-builtin / permission 三个 crate 去掉 once_cell 依赖（core 保留 4 处 `OnceCell` 非 Lazy 用法）
- **`base64_encode` 下沉 core**：provider-openai / provider-claude 的重复实现收敛为 `core::util::base64_encode`（附 RFC 4648 向量单测）
- **`auto_fix.rs` 静态正则**改 `LazyLock` 懒初始化，不再每次调用重编译
- **`web_search.rs` 误杀修复**：DuckDuckGo 跳转过滤从 `url.contains("ddg")` 改为只匹配 host（+1 回归测试，URL 路径含 "ddg" 的合法结果不再被过滤）
- **`plugin/transport/stdio.rs` slot 泄漏**：MCP 超时/断连清 pending 从 `try_lock`（失败即永久泄漏）改 `lock().await`

**TUI 重构**：`run_tui` 1396 行巨型函数拆分——`run.rs` 剩 34 行纯编排，新增 `tui/app/runtime.rs`（`TuiRuntime` 状态 struct + 主事件循环）与 `tui/app/commands.rs`（slash 命令 handler），对外签名与行为不变

**测试隔离（session_store）**：测试不再读写真实用户库 `~/.dtcloud-code/sessions.db`——`with_db` 在 `cfg(test)` 下走 `effective_db_path()` 注入点（线程局部 per-test TempDir + 跨线程共享临时库 fallback，不碰进程全局 env），schema 初始化抽 `init_db()` 生产/测试共用；生产行为逐字节不变

**webui**：Ctrl+T 绑定切换主题（命令面板已标注但漏接）；SessionList 用 Page Visibility API，标签页后台时暂停 10s 轮询；面板标题九层三元改 `PANEL_TITLES` 查表

**desktop**：

- `xterm` / `xterm-addon-fit` 改名 `@xterm/xterm` / `@xterm/addon-fit`（旧包 deprecated），vite manualChunks 同步
- Monaco 补全 300ms 防抖 + 光标前后范围取值替代 `getValue()` 全量拷贝
- `terminal_resize` 空 IPC 删除（终端后端是管道非 PTY，resize 无意义，前端转发一并清）
- `DTCLOUD_DEFAULT_MODEL` 死环境变量删除（只有 `set_var` 无任何读取方；`/model` 分支文案改为指向设置面板真正切换）
- CommandPalette 文件搜索改 query 传后端 `search_files` 服务端过滤（200ms 防抖 + 请求序号防过期覆盖），大项目不再只能搜到 BFS 前 100

### 深度审查修复：跨进程任务链 / SSE 解析 / desktop 协议对齐与性能（2026-08-06）

一轮覆盖 Rust crates、webui、desktop 三端的深度代码审查与修复（commits `932a82e2`/`41541bf9`/`19d66b6b`/`75adcc90`/`085f82ca`）。

**功能修复（此前实际损坏的路径）**：

- **跨进程子代理永远超时**：`TaskWatcher` 的 inotify watcher 在 `new()` 返回时即被 drop，监听从未生效，`poll_event` 永远收不到事件，跨进程 subagent 无论成败干等 30 分钟超时。修复：watcher 移入 `spawn_blocking` 闭包保活；监听线程改 `recv_timeout + is_closed` 可退出（顺带修复 tokio runtime drop 等待 blocking 线程池导致测试进程挂死 + 每个用完的 watcher 泄漏一个永久阻塞线程）。+1 回归测试
- **webui SSE 丢行**：同一事件多条 `data:` 行被覆盖赋值只保留最后一行、`.trim()` 吃掉行首缩进——axum `Event::data()` 会把含 `\n` 的文本拆成多行，模型输出的多行/代码 delta 在 webui 端被截断变形且落库消息同样出错。修复：按 SSE 规范收集后以 `\n` 拼接、只剥单个前导空格、处理 `\r\n`。+5 解析单测
- **desktop 五个面板前后端协议脱节**：Review/Figma（后端 emit 对象、前端比 `__DONE__` 字符串永远不匹配）、工具时间线（后端纯文本、前端 `JSON.parse` 抛错被静默吞）、全局搜索（字段名 `path/context` vs `file/text` 全 undefined）、Tasks（读不存在的 status 字段，永远 running）、符号索引（`regex_extract` 关键字拆分恒为空，索引永远 0 个）。统一 `{event_type, data}` 契约 + 全局搜索字段对齐 + 符号提取改预编译 regex 真匹配
- **desktop 保存设置不再丢 API Key 的链路确认**：前端掩码 `"****"` 归一为 `""` 上送，后端 `set_model_config` 从磁盘现有配置回填真实 key（`api_key_env` 同样回填），往返不丢数据
- **`chat_cancel` 空壳**：前端"停止"只清本地状态，后端 agent 继续跑完整个 turn 烧 token。修复：`AppState` 存 `CancellationToken`，cancel 真正中断 core turn 循环；删除从未实现的 `chat_history` 及前端死代码
- **`dtcloud_create_module` 模板违反项目 DTCloud 规范**：`<odoo>`→`<dtcloud>`、`<tree>`→`<list>`、模块类名转 PascalCase（此前生成的模块开箱即坏）
- **Hook legacy `additionalContext` 静默丢弃**：`UserPromptSubmitOutput` 补顶层字段 + 新格式缺失时回落。+5 单测
- **取消时注入垃圾消息**：`CoreError::Cancelled` 不再被当普通工具错误渲染+持久化 `"Tool error: cancelled"` 进会话历史/SQLite，直接向上传播
- **QA 库 AES-GCM nonce 重用风险**：nonce 从时间戳哈希派生（时钟回拨/同纳秒并发即可能撞，GCM nonce 重用泄露明文异或并允许伪造），改 `OsRng` 密码学随机
- **spec 生成拒绝非 OpenAI 兼容 provider**：claude 原生 API（`/v1/messages` + `x-api-key`）此前被硬拼 `/chat/completions` + Bearer 必 401/404，改提前返回 `SPEC_UNSUPPORTED_KIND`（中英 i18n）；请求加 300s 总超时（此前下游挂住 UI 永远"生成中"）

**性能**：

- **TUI 流式渲染**：原每帧对全量历史重跑 pulldown-cmark + syntect 高亮（长会话占满一个核），改按 entry 缓存渲染结果（内容指纹 + 宽度 + 主题），仅流式中的末条每帧重渲
- **desktop 流式 O(N²)**：text/reasoning delta rAF 合帧；ChatPanel/Review/Figma/Solo 流式期间渲染纯文本、结束才一次性 renderMarkdown；MessageBubble 加 `memo` + 自定义比较
- **CodeEditor 每按键全 App 重渲染**：变更只标 `dirty`（内容留在 Monaco model），保存时经 ref 取 model 实时内容；卸载时 dispose models 防泄漏
- **SearchPanel debounce 形同虚设**：`debounce(...)` 每次渲染新建实例旧 timer 清不掉，改 ref 固定 + 请求序号防旧响应覆盖新结果
- **`record_success` 每轮 LLM 成功都全量落盘** `provider_health.json`（同步 IO 在 async worker）：改状态真变化时才持久化 + 写盘挪 `spawn_blocking`
- **`estimate_session_tokens` 每轮对全历史 `chars().count()` 逐字符解码**：改字节数估算（粗估语义不变）
- **后台进程僵尸**：`bash` 工具 `run_in_background` 与 `task_dispatcher` fork 的子进程从不 `wait()`，各起收割线程
- **Tauri 命令阻塞 IO**：git/fs/search/ssh/global_search/memory/qa_library 的 `std::process`/`std::fs`/rusqlite 改 `tokio::process`/`tokio::fs`/`spawn_blocking`（此前 StatusBar 每 5s 一次 `git_info` 叠加易卡 IPC）
- **terminal**：shell 自行退出（用户敲 `exit`）时回收注册表条目与子进程（此前只有 `terminal_kill` 路径会清理）

**其他**：`load_or_auto` 预置 provider 模板接入后两个过时测试断言更新（守"无 key 模板"不变量）；`ProviderEntry.context_window/thinking` 接线 desktop（自动压缩链 + `ReasoningEffort`）；deprecated `std::env::home_dir()` 清零；`cargo clippy --workspace --all-targets` 归零

### 工程质量与安全修复（2026-08-02）

- **CI 修复**：`cargo fmt` 全量格式化（master 既有 620 处漂移）+ clippy 清零（与 CI `-D warnings` 门禁一致），删除死代码 `run_inner`；udeps 步骤修 nightly 工具链（原 stable 必挂）并改 `--all-targets`；移除 cargo-semver-checks 步骤（crate 未发布无基线，flag 已失效）；codespell 补 `package-lock.json` 跳过与白名单，修 2 处真实拼写
- **依赖瘦身**：移除 5 个未使用依赖（`async-stream`/`tracing`/`thiserror`/`serde`/`tokio`），udeps 全绿
- **凭据隔离（关键安全修复）**：MCP/插件子进程默认 `env_clear()`，仅透传安全子集（PATH/HOME/LANG 等）+ 配置 `env` 显式变量。**子进程拿不到父进程 `*_API_KEY`/OAuth token**。新增 `inherit_parent_env: bool` 逃生门
- **Reply URL scheme 白名单**：wecom / 飞书回复路径显式校验 scheme ∈ {http,https}，拒绝 file://、javascript:、data:、ftp:、gopher: 等危险 scheme
- **deny.toml 修复**：CI `cargo deny check` 之前挂在配置错误（`[bans]` 重复 `skip` 键 + allow 列表有过期条目）；清理后 advisories/licenses/bans/sources 全 ok
- **危险命令黑名单**（关键安全层）：新 `permission::dangerous_commands` 模块 + 15 类预编译 regex（rm -rf ~/root、fork bomb、cat ~/.ssh/id_*、cat ~/.aws/credentials、curl/wget | sh、git push -force、mkfs/dd、reboot、chmod 777、env > 等）。在 `Gate::check` 中**接在 policy.decide 之后**：即使用户配 `Bash(rm:*)` allow，单条命令本身命中危险模式也会被降级为 Ask，每次要用户显式批准——防 prompt-injection 一次提权永久生效。不可通过 config 关掉
- **DTCloud 工具测试补齐**：`dtcloud_modules` (343行/0测试) + `dtcloud_server` (365行/0测试) 各补 5 个纯函数 + schema 校验测试；workspace 1831 测试全过
- **`/loop` 孤儿循环修复**：`LoopHandle::set_active` 替换前先停旧 LoopState——之前连续发两次 `/loop` 时旧 bg task 与新循环争同一 session。+1 测试
- **Bash 工具凭据隔离**（关键安全层）：`Bash` 新增 `safe_env: bool`（默认 true），3 处 `Command::new()` 入口（ssh / 本地前台 / 本地后台）统一 `env_clear()` + `core::util::safe_env_subset()` 白名单。**防 agent 跑 `Bash: env` / `echo $KEY` 直接泄父进程 API key**。`[permissions].bash_safe_env` 配置（默认 true），与 MCP 子进程共享同一白名单源头（plugin 重构调用 core，零重复）。+2 端到端测试
- **Slash 命令完整性审计 + `/new` REPL 接入 + help 文本文实化**：slash 命令散落在三处（`handlers.rs::Slash` / `repl.rs` 内联 / `tui/app.rs` 内联），覆盖不一致导致 help 文本文实不符：
  - REPL 缺 `/webui`（TUI 才有）→ `/app` 提示改为 `dtcode webui` 命令兜底
  - TUI 缺 `/agent /plan /effort`（REPL 才有）→ help 标注「REPL 专用」
  - REPL 缺 `/new`（开新 SID）→ 新加 `/new`，提示旧 SID 用 `/resume` 恢复
- **依赖更新 + udeps 再扫**：`cargo update` 升级 ~40 个依赖到最新补丁/小版本（hyper 1.11、tokio 1.53、serde 1.0.229、uuid 1.24、thiserror 2.0.19 等）；`cargo +nightly udeps --workspace --all-targets` 再扫无新未用依赖。验证 workspace 1835 测试全过
- **`/distill` 空 session 守卫**：审计 distill/auto_distill 接线，发现手动 `/distill` 在 sessions.db 为空时仍 spawn bg——bg agent 跑到 prompt 阶段 0 之前已烧一次 LLM。修复：spawn 前 `list_sessions()`，空就拒绝并提示
- **Webhook 来源校验**：飞书校验 Verification Token（不匹配 401，`[feishu].verification_token` / `FEISHU_VERIFICATION_TOKEN`）；企微支持 `WECOM_CALLBACK_TOKEN` 共享 token（`?token=`）。未配置时启动警告（fail-open）
- **企微 webhook ack-first**：立即 200，agent 执行 + 回复移后台（对齐 feishu 修复，杜绝超时重推导致重复执行）
- **SSE 流 idle 超时**：默认 120s chunk 间静默超时，修复半开连接/provider 挂起导致 turn 无限卡死；超时产出 `ProviderErrorTyped{kind:Timeout}`
- **`max_steps` 防御性默认 200**：原 0=不限（防 `auto_mode` 失控无限烧 token），显式 0 仍可不限
- **desktop 后端修复**：`mod agent` 改名残留、`AgentConfig` 缺 `guardian`、`StreamEvent::Failover/Routed` 未接、3 个前端在调但未注册的 Tauri 命令；CI 新增 desktop src-tauri `cargo check` job
- **文档**：README 中英文工具数更正为 39（+运行时注册的 `check_quota` 共 40）；`dtcloud-code.example.toml` 补 `[agent]`/`[network]`/`[goal]`/`[distill]`/`[routing]`/`[output]`/`[quota]`/`[webhooks]`/`[feishu]` 段

### 智能模型选择：能力漏斗路由 + 失败降级链 + 防误杀三层（2026-08-02）

系统按任务难度 + 模型擅长 + 硬性能力（vision/tool_use 等）自动选择性价比最高的模型，调用失败自动降级，三层防误杀确保额度/网络问题不误判为能力缺陷。

- **结构化错误分类**：`ProviderErrorTyped` + 16 种 `ProviderErrorKind`（瞬态/能力/配置三分类）
- **能力卡**：`ModelCapabilities`（vision/tool_use/reasoning/long_context + strengths + tier + cost）+ Evidence 阈值翻转/成功回滚
- **三步漏斗路由**：①能力过滤 ②擅长打分 ③难度匹配；接入 `Agent::run` turn
- **降级链**：`FallbackProvider`（熔断器读 `Retry-After` 动态冷却 + 上下文兼容校验 + 三层防误杀）
- **运行时采集 + 离线校准**：`capability_log.jsonl` + `recalibrate`；preset 能力卡版本化（`preset_overrides.json` 远程热更新）；周期探测能力升级
- **交互可见性（阶段 45-48）**：降级/路由实时提示（`StreamEvent::Failover/Routed`）+ `/status` 运行时面板 + 启动横幅
- **入口**：`dtcode config` 交互式配置（路由预览/校准报告/交互式添加模型：填→查→测→预览→保存）

### Guardian + feishu 回复可靠性 + bash workdir

- **GuardianAssessment**：bash 执行前 LLM 评估命令风险（四档），`[guardian]` 配置，评估失败 fail-open
- **feishu webhook**：ack-first（立即 200，杜绝超时重推重复执行）；回复统一超时+重试；无 response_url 回退 messages API
- **bash workdir 参数**：命令在指定目录执行，不改进程全局 cwd
- **工程**：版本 bump 0.4.0；example.toml 同步 deny_paths/writable_roots/guardian/hooks

### 安全模型对齐 Codex（0db30876）

- **ExecPolicyAmendment 命令前缀授权**: 批准"会话允许/始终允许"按命令前缀授权（边界匹配），不再放开整个 bash family
- **AllowAlways 持久化**: 前缀规则写入 `~/.dtcloud-code/config.toml` 的 `[permissions].allow`
- **文件沙箱 Deny + WritableRoot**: `deny_paths` 全模式读写双拒；`[[sandbox.writable_roots]]` per-root ACL
- **Shift+Tab 模式热切换**: TUI 循环 plan→build→auto→yolo
- **Hooks 接线**: `hooks.json`（全局+项目级）自动加载，`AgentFactory` 统一注入
- **修复**: batcher 测试 flakiness；session_id env 竞态回退移除；clippy 清零；commands/mod.rs 拆分

### AGENTS.md 按需加载（d5c57a0d）

- **AGENTS.md 瘦身 83%**（37.5KB → 6.3KB）：速查表下沉 `dtcloud-module` skill 按需加载
- **修复**: skill frontmatter 下划线键静默丢字段；过期 skill 名测试

## [未发布] — TUI/UX 全面重设计 + Tool 系统形式化

### TUI 操作体验重设计
- **鼠标支持**: 点击底部面板标签/模式切换/关闭按钮
- **快捷键栏**: VS Code 风格底部状态栏, 显示 `Tab Mode · ^B Explorer · ^J Panel · ^O Changes · ^H Help · ^T Theme · ^V Paste`
- **语法高亮**: syntect 集成, 支持 100+ 语言着色
- **可折叠文件树**: 目录展开/收起, ↑↓ 导航, Enter 切换, @ 搜索过滤
- **底部面板数据**: Bash 输出实时到 Terminal, 工具结果到 Output/Problems
- **浅/深色主题**: Ctrl+T 完整色板重映射 (RGB-based), 不再只换背景
- **斜杠命令补齐**: `/loop` `/app` `/usage`, TUI 与 REPL 命令集完全对齐

### 设计令牌统一
- `packages/design-tokens/`: 完整色板+排版+间距+动效+z-index+TUI RGB, 三端共享

### WebUI 重构
- 移除死编辑区, Chat 全宽 + 侧栏 + 底部面板 + 命令面板 (Ctrl+P)
- 十个实际侧边栏面板, 底部 Terminal/Output/Problems/Debug 标签页
- 空状态示例提示 + 快捷键引导

### Tool 系统形式化 (对标 OpenCode V2)
- 输出分层存储: 超大输出落盘, LLM 仅见摘要+路径. `[output].retention_threshold_bytes`
- Stale rejection: Registry 版本号, 工具调用时校验注册表防过时
- Scoped registration: `push_scope()`/`pop_scope()` 嵌套作用域
- toModelOutput 投影: Tool trait 新增投影方法

### 新增功能
- `/loop` 命令: 循环执行任务, `/loop stop` / `status` / `max N`
- `/app` 命令: 终端 QR 码 + 局域网 IP, 手机扫码同步
- 企业微信集成: `dtcode wecom` 子命令, `WECOM_WEBHOOK_URL` 配置

## [0.3.0] — 2026-07-23 — 额度追踪 + WebUI 加固 + 5 轮审计扫荡

5 轮审计 74 个 commit。一次真正的新功能（LLM 额度追踪）、一个 WebUI breaking change，加上几十个 bug / regression 修复。

### Breaking changes

- **WebUI 现在需要认证**（`caa42f1e`）。`consume_token()` 之前会在 bootstrap token 路径上关闭认证，绑定非 loopback 时 `/api/*` 全暴露。已替换为 bootstrap → session-cookie 交换 + Axum middleware。**任何打 WebUI 的自动化必须先用 bootstrap token 换 session。** 非 loopback 绑定需要新 flag `--allow-public-bind`；CLI 默认会打印明显警告。

### 新功能：LLM token 额度追踪

面向用户的额度系统：按模型限 token 用量，让模型在对话中能查自己的剩余预算。

- **`config::quota::QuotaConfig`** — `[quota.<model>]` TOML 段，`WindowType::{Rolling | NaturalHour | NaturalWeek}`
- **`core::quota_log::UsageLog`** — append-only `~/.dtcloud-code/usage.jsonl`，旋转（保留最近 10K 条）；`append_quiet`（生产路径，warn-and-continue）和 `append_strict`（测试路径）
- **`Agent::with_quota_log(...)`** — 每个 `Chunk::Usage` 自动持久化
- **`check_quota` 工具** — 模型可调用；`{"model": "..."}` 返回剩余窗口/周 token + 百分比
- **`/usage` 斜杠命令** — 用户视角；当前模型 + 所有已配置模型的进度条
- **可选 enforcement** — 当 `[quota].enforcement = true`，agent 到达限额时中止并返回 "quota exceeded" 消息
- **Provider alias 启发式** — `Provider::short_alias()` 去掉 `-YYYYMMDD`，这样 `[quota.claude-3-5-sonnet]` 能匹配 `model = "claude-3-5-sonnet-20240620"`

### 新功能：MCP 插件 runtime

`crates/plugin/`（1048 行）真正接入了 `setup_provider_and_registry`。stdio + HTTP 传输，真实的 `McpClient::connect_*`，真实往返 `initialize / tools/list / tools/call`，每 server 可配 `call_timeout_seconds`，并发连接。

### Agent 核心

- **`Agent::run_inner` 拆分** — `dispatch_tool_call` + `drain_stream` + `maybe_compact`（`d3effdcf`）
- **`dtcloud.rs` 拆分** — 单文件 3359 行拆成 `git` / `meta` / `pin` / `update` / `init` / `company_ai_rules`（`e4392d68`）
- **所有持久化走 atomic write** — `auth.json`、`session_store::last_session`、`dtcloud-meta.json`、`.dtcloud-lock`、`usage.jsonl`、`auth.rs::save_store`。0600 默认；`atomic_write_with_mode` 的 tmpreplace 模式
- **SSE 取消终于能用** — `provider-{claude,openai}::stream` 响应 `CancellationToken`，Ctrl-C 真的能中断流（`c8838f45`）
- **流式截断单次遍历** — `truncate_output` 和 `truncate_generic` 都单次走完（M8）
- **`handle_slash_command` 拆 `Slash` enum + `parse_slash` + `run_slash`**（`fab7e8d9`）
- **Memory OnceLock + 一次性 purge** — `Memory::load()` 缓存；`entries` 上限 5000；`sessions` 超 90 天清；`archived_messages` 与 sessions 一起清
- **auto-distill 真正能触发** — 持久化 `~/.dtcloud-code/distill-meta.json`，`interval_days` 强制；chat + TUI 共享触发（`cc6d2486`）
- **LSP 客户端池** — `(server, project_root)` 键化，跨查询复用，stdout EOF 自动 respawn（`0903ac26`）
- **workspace 符号锚点** — 语言感知 Rust/C#/Go/Java/JS 检测，有界递归扫描排除 `target/` / `node_modules/`（`f7063fda`）

### WebUI

- 流式 markdown 从 O(N²) 变 O(1)：delta 合并到 requestAnimationFrame，流中按纯文本渲染，最终 markdown 完成后渲染，历史 `MessageBubble` memoize（`3e388273`）
- 删 fallback SPA parser，改用 bundler 自带 escape 流水线；静态资源路由加 CSP `default-src 'self'`（`79eb93f6`）
- Bootstrap → session-cookie 交换；cookie 是 `HttpOnly` + `SameSite=Lax`

### CLI

- **`--goal` 语义对齐文档** — `Option<String>` sentinel 换 `enum GoalSelection::{Create{...}, Resume{...}}`；`--goal "fix the login bug"` 现在创建（之前报 error）；`--goal "new"` sentinel 删除（`7e328c20`）
- **`--goal-mode`** 改 `Option<String>` resume（`cb39f41f`）
- **`/bg`、`/distill`、`task_run` 响应 Ctrl-C** — `task_run` 装 `ctrlc::set_handler` 并把 cancellation 传给子 task（`d3b7984f`、`c52b9fb`）
- **插件 dedupe collision 写到 stderr** — 用户可见，不只是 `tracing::warn!`（`bd253f11`）

### 安全

- **OAuth bearer 不再 world-readable** — `atomic_write_with_mode` 默认 0600；旧 0644 文件在 rewrite 时 chmod（`f002e263`）
- **Provider 4xx/5xx body 脱敏再到 LLM** — `core::util::redact_secrets` 脱 `Authorization`、`x-api-key`、`sk-…`、`KEY=value`（`385d80a2`、`217b140f`）
- **`apply_patch` body-path 检查** — `+++ b/<path>` 指向沙箱外时直接拒（`1c4bd685`）
- **Bash remote 命令正确加引号** — `ssh '<command>'` + `'\''` 转义；`|` / `;` / `$` 都能用了（`5416bacf`）
- **`HOME` unset** — 统一 `dtcloud_data_dir()` helper；warn-and-skip 应用到全部 5 个之前静默写 cwd 的地方（`bde0bebb`）
- **`usage.jsonl` 0o600** — round-3 chmod 模式应用到额度日志（`b5d75a5d`）
- **URL regex 在 shell 元字符停** — `;|(&` 加进 stop class（`da3c97b4`）
- **Git SSH 检测覆盖 `git archive` / `git ls-remote`** — 关掉 user@host egress 漏洞（`d0b17d92`）

### 测试卫生

- `#[serial_test::serial]` 加到 `config::types`、`config::loader`、`memory::lib` 里所有改 env 的测试（`4f1c7b83` + batch-5 fixup `c52b9fb`）— 干掉 `HOME` / `FEISHU_APP_*` 的并行测试竞争
- 0 测试覆盖的模块补测试：`dtcloud_scaffold`（4 个）、`dtcloud.rs` 更新、quota_log、check_quota、agent quota enforcement

### 其他修复

- `redact_secrets` 接入 bash stdout（在 LLM 看到之前）
- `QuotaLog::is_over_quota` 不再双计数 `prompt_tokens`（batch 10 修了 round-3 引入的回归）
- `extract_write_paths` 覆盖 `apply_patch`（所有写工具都能触发自动 commit）
- `plugin_tools.rs` dedupe 把空格规范成下划线（对齐 `McpToolAdapter` 命名空间）
- `truncate_generic` 和 `truncate_output` 都单次遍历
- 删 `tui/state.rs` 里 round-2 refactor 后的 stale `#[allow(dead_code)]`

### 验证

- `cargo test --workspace` — **1540 通过 / 0 失败**
- `cargo clippy --workspace --all-targets -- -D warnings` — 干净
- WebUI `npm test` — 14 通过
- 5 轮审计全部关闭；总账见 `docs/superpowers/progress.md`

### 升级注意

- **WebUI 用户**：升级后请刷新页面——启动时打印的 bootstrap tokens 现在是一次性。升级前发的 session cookies 失效。
- **WebUI 操作员（非 loopback 绑定）**：必须显式 `--allow-public-bind`。Cookie 属性不含 TLS 保证；公网暴露需要前面挂 HTTPS 反代。
- **`[goal]` 用户**：`"new"` sentinel 不再有效——`--goal "new"` 会报错。改成实际描述（`--goal "fix the login bug"`）。
- **额度配置用户**：现有的 `[quota.claude-3-5-sonnet]` 单名 block 现在能自动匹配 Anthropic `-YYYYMMDD` model id，不需要 `model_alias = "..."`。

## [Unreleased] — 2026-07-17

### 并发：每 session agent 池（跨会话真并发）

消除每个运行时里把整轮 turn 串行化的全局 `Arc<Mutex<Agent>>`。新增 `core::session_manager::SessionManager`
按 session id 发放独立的 `Arc<Mutex<Agent>>`——不同 session 的 turn **真并发**，同一 session 内仍串行。
**`Agent::run(&mut self)` 全程未改**——解耦来自锁粒度，而非状态模型重写。

- **P1 core 池**（`core::session_manager`）：`SessionManager` + `AgentFactory`；`get_or_create`（双重检查、插入去重）、
  `create_new`、`evict`/`delete`、空闲 LRU 容量守护。建+复活走 `spawn_blocking`。
- **P2 serve**：`AppState` → `SessionManager`；`X-Session-Id` 头协议（缺→400、建会话失败→500）；
  `POST /api/session/new`；每 session turn/cancel 注册表（替换全局 `CURRENT_TURN`）。SPA 线程化
  `session_id`（头 + localStorage + 「新建会话」按钮 + key-remount）；内联 HTML 同步更新。
- **P3 feishu**：按飞书 `chat_id` 路由（跨群并发）。顺带修了 `FeishuEvent::parse` 的 latent bug——
  真实飞书 payload 的 `message.content` 是 JSON 编码字符串（旧 parser 只认 object 形式）。
- **P4 chat REPL**：`/bg`、`/distill`、auto-distill 改跑 **fresh session**——解耦前台（不再冻结 REPL、
  不再污染主会话）。`/clear` 原地清对话（保留 `/mode`/`/agent`/`/model`）；`/resume` 切前台 id；
  Ctrl-C 用共享可变 cancel-token 槽 + 每轮刷新（跨 session 切换仍能打断）。

### `/compact` 解冻

压缩拆三阶段，让慢的 LLM summarize **不持** agent 锁：`plan_and_create`（持锁）→ `summarize_folded`
（不持锁）→ `apply_plan`（持锁）。捕获-重放保留 summarize 窗口期内并发写者追加的消息——不丢消息。

### 异步 IO 扫荡

工具 `execute` 路径里的阻塞 `std::fs` / `std::process::Command` 改 `tokio::fs` / `spawn_blocking` /
`tokio::process`（apply_patch、read_image、todowrite、memory_tools（SQLite 走 spawn_blocking）、
dtcloud_server/validate/scaffold、repo_map）。tool-builtin 154 + codegraph 104 测试全绿。

### 修复

- `POST /api/session/new` 失败改返回 500（非 200）。
- webui `useSession` 初始建会话失败自动重试（本地服务器自愈），不再让 `sessionId=null` 卡死。
- feishu `FeishuEvent::parse` 的 JSON 字符串 content 解析（见 P3）。

### 验证

`cargo test --workspace` 全绿（core 437、permission 164、tool-builtin 154、tool-codegraph 104、
lsp 45、memory 16、cli + 集成测试）。人工验证项（多会话并发、Ctrl-C 跨切换）见
`docs/REMAINING_TECH_DEBT.md`。

## [0.2.1] — 2026-07-15

### DTCloud 模块开发工具链

完整的 DTCloud 模块开发工具链——从项目脚手架到验证、热重载服务器、多端代码生成。

#### 新增工具（共 27 个内置工具）

- **`dtcloud_modules`** — 查询可复用的 DTCloud 模块（list / detail / models / search 关键词搜索）
- **`dtcloud_scaffold`** — 一次调用生成完整模块骨架：
  - 后端：`__manifest__.py`、模型、视图（列表/表单/搜索）、权限（access + groups）、Controller（JSON-RPC CRUD）、测试
  - 可选 Vue3 前端（DTCloud-Plus）：API 模块 + ProTable 页面
  - 可选 Flutter 移动端：Dart API 客户端 + 实体模型
  - 自动 `_rec_name`、`active` 字段、异常导入、manifest data 注册
- **`dtcloud_validate`** — 通过 `odoo-bin` 安装/更新/测试模块，自动处理 venv + addons-path + 数据库，manifest 语法预检，300s 超时保护，server 运行状态感知
- **`dtcloud_server`** — 管理常驻 dev server，`--dev=reload,qweb,xml` 热重载（start / stop / restart / status / logs）

#### Agent 核心优化

- 抽取 `reject_tool` 消除 3 处重复代码（~60 行）
- 修复 `auto_mode` 自评估逻辑：解析 YES/NO 响应（之前被忽略，循环到 max_steps）
- Webhook 客户端复用（`OnceCell<reqreq::Client>`）
- `should_verify` DTCloud 感知：编辑 `addons_ai/` 文件后提示 `dtcloud_validate(update)`
- `should_verify` 关键字收紧：移除过宽的 `"failed"` / `"error:"` 匹配

#### DTCloud 框架集成

- 框架检测 + system prompt 注入（路径/venv/addons_ai/数据库状态/模块复用表/9步开发流程）
- `addons_ai/` 目录区分 AI 生成的模块与官方 `addons/`
- PostgreSQL 全生命周期：检测/自动安装(apt/yum/brew)/创建用户和数据库
- DTCloud-Plus 前端框架接入：检测 + Vue3/Element Plus 开发规范注入
- Controller/API 规范：JSON-RPC 路由模板、URL 命名、认证模式、错误处理

#### Bug 修复

- `--goal` CLI 参数冲突 panic
- UTF-8 字节截断 panic ×6（compaction/auto_fix/chat_send）
- `task_create` `.unwrap()` panic
- `ChatPanel.vue` 定时器泄漏
- `session_store` schema 迁移 bug + TOCTOU 竞态 + 连接复用

#### UI 重设计

- TUI：标题栏 + 侧边栏 + 语义配色体系
- 桌面版：VS Code 风格布局（活动栏 + 可折叠侧边栏 + 可拖拽面板）
- 设计令牌：完整的 CSS 变量系统（暗色/亮色主题）

#### 文档

- AGENTS.md（87 → 1120 行）：基于 Odoo 18 源码验证的完整 DTCloud 开发规范

## [0.4.0] — 2026-07-12

### 桌面 GUI（Tauri v2 + React）

- **全新桌面应用**（`desktop/`）：Tauri v2 + React 18 + Tailwind CSS，VSCode 风格界面。
- **TitleBar**：自定义标题栏，显示当前 Provider/Model，支持切换，深色/浅色主题。
- **ActivityBar**：左侧活动栏，7 个面板入口（Chat/Files/Terminal/Git/Skills/Tools/Settings）。
- **ChatPanel**：AI 对话面板，支持流式输出、Markdown 渲染、代码高亮。
- **CodeEditor**：Monaco Editor 集成（语法高亮 + Diff 视图）。
- **TerminalPanel**：xterm.js 多终端，SSH 集成（支持密码/密钥认证）。
- **FileExplorer**：文件树浏览 + 搜索 + 文件内容预览。
- **GitPanel**：Git 状态查看（status/diff/log）。
- **SearchPanel**：全局内容搜索。
- **CommandPalette**：Ctrl+Shift+P 快捷键面板。
- **Toast 系统**：全局通知组件（success/error/warning/info）。
- **面板拖拽调整**：可调整面板宽度。
- **设计系统**：`packages/design-tokens/` 共享设计令牌（DTCloud primary `#71639e`）。

### 多 Provider 管理

- **多 Provider 支持**：`config.toml` 支持 `[[providers]]` 数组，per-provider 模型列表。
- **SettingsPanel 重写**：多 Provider CRUD（预设+自定义），per-provider 模型选择。
- **`/model` 命令**：聊天中浏览 Provider 并切换模型（支持 `provider/model` 格式）。
- **TitleBar 模型显示**：显示 `provider/model` 格式，点击可切换。

### 内置技能（Builtin Skills）

- **4 个预装技能**：通过 `rust_embed` 编译时嵌入（DTCloud 模块开发、代码审查、安全审查、最佳实践）。
- **Skills 引擎**：`SkillRegistry` 扫描 builtin → compat → user 目录，同名覆盖。
- **SkillsPanel**：技能列表展示、创建/删除自定义技能。
- **`/skill` 命令**：聊天中列出/调用技能。

### MCP 集成

- **`McpProcessManager`**：MCP 子进程管理器，自动启动/停止。
- **插件加载**：从 `opencode.json` / `mcp.json` + `config.toml` 插件配置加载。
- **工具注册**：MCP 工具以 `mcp__<server>__<tool>` 形式注册到 Agent。
- **McpPanel**：MCP 插件管理界面。

### DTCloud 面板

- **独立 DTCloudPanel**：模块管理面板（创建/删除/详情查看）。
- **Chat 命令**：`/create-module`、`/delete-module`、`/list-modules` 斜杠命令。

### SSH 管理

- **密码+密钥双认证**：支持密码（sshpass）和 SSH 密钥认证。
- **多连接管理**：保存/切换/删除 SSH 连接配置，存储在 `.dtcloud-code/ssh/`。
- **路径遍历保护**：`ssh_delete`、`dtcloud_delete_module` 添加路径遍历验证。

### 安全修复

- **TOML 注入防护**：`build_providers_toml` 中对特殊字符转义（`escape_toml_string`）。
- **路径遍历保护**：`ssh_delete`、`dtcloud_delete_module` 验证路径不包含 `..`。

### UI 优化

- **14 项优化**：代码分割、面板拖拽、XSS 加固、LoadingSkeleton、浅色主题、搜索高亮、多终端、Toast 系统等。
- **品牌重命名**："DTCloud Code Agent" → "DTCloud 编程智能体"。

### Bug 修复

- **`handleDeleteProvider`**：删除 Provider 时重置 `defaultModel`。
- **Spec 生成器移除**：清理 UI、后端命令、死代码。

### 统计

- 桌面应用：React + TypeScript，约 1108+ 测试通过。
- Rust 后端：0 个 clippy 警告，0 个 tsc 错误。

## [0.3.0] — 2026-07-11

### DTCloud 项目初始化

- **新增 `dtcloud` 模块**（`core/src/dtcloud.rs`，730 行，17 测试）：DTCloud 项目检测、从 Gitee 克隆框架、Python 虚拟环境搭建 + 依赖安装、企业级AI规范加载。
- **新增 CLI 子命令 `dtcode new dtcloud <name>`**：创建完整 DTCloud 项目，含模块骨架（`__manifest__.py`、models、views、security、tests、i18n、静态资源）。
- **增强 `dtcode init dtcloud`**：交互式 3 步向导，在当前目录初始化 DTCloud 环境。
- **企业级AI规范自动加载**：`~/.dtcloud-code/company-ai-rules/` 自动加载为系统提示层（Global → Enterprise AI → Workspace），提供来自 `https://gitee.com/open_product/company-ai-rules.git` 的企业级 AI 编码规范。

## [0.3.0] — 2026-07-02

### 架构

- **新增 crate `dtcloud-code-secrets`**：统一 `api_key` 获取链（配置直写 → 环境变量 → OS Keyring）。通过 `keyring` crate 支持 Linux libsecret / macOS Keychain / Windows Credential Manager，WASM 平台自动降级。
- **新增 crate `dtcloud-code-memory`**：从 `core` 拆分为独立 crate，支持 session 持久化与 BM25 检索。
- **`agent` 模块拆分**：拆分为 `agent/mod.rs`（impl，579行）+ `agent/types.rs`（类型定义）。
- **`chat` 命令拆分**：拆分为 `commands/chat/mod.rs`（主函数）+ `commands/chat/handlers.rs`（斜杠命令处理器）。
- **新增 `justfile`**：统一开发任务（`fmt`、`clippy`、`test`、`audit`、`spell`、`machete`、`check`）。

### CI / 质量

- **`cargo-deny`**：新增依赖审计，配置许可证白名单（MIT/Apache/BSD/ISC/Zlib/Unicode-3.0/CDLA-Permissive-2.0）。
- **`cargo-machete`**：新增未使用依赖检测（`--with-metadata` 模式，无 false positive）。
- **`codespell`**：新增拼写检查，忽略 `ratatui`/`serde` 误报。

### Bug 修复

- **provider merge 逻辑**：修复 `merge_into()` 对 `providers` 整体替换问题，改为按 name 匹配合并，`api_key` 配置直写现在正确生效。

## [0.2.0] — 2026-07-01

### 代码质量

- Clippy 警告从 ~40 条减少到 **0** 条（覆盖全部 8 个 crate）。
- 自动修复了 535 条 clippy::pedantic 警告（format! 内联、let…else、field_reassign_with_default、冗余闭包）。
- `cargo fmt --all` 应用于整个代码库（71 个文件，2000+ 行重新格式化）。
- 消除了 3 个 rustdoc HTML 警告。
- 移除了 33 行死代码（`parse_response`、`Event::Tick`、`ChatEntry::Tool`）。
- 所有 `.md` 文件加载器采用不区分大小写的文件扩展名比较（修复了潜在的 macOS 问题）。

### 可靠性

- **消除了所有生产环境的 `unwrap()` 调用** — 100+ 处替换为 `?` 错误传播（LSP JSON-RPC 序列化、子进程 IO、serde 反序列化）。
- `Cargo.lock` 被追踪以确保可重现构建。
- `/clear` 斜杠命令正确实现（会话重置，保留系统提示）。

### 性能

- 异步上下文中的同步 `std::fs` → `tokio::fs`（外部编辑器、消息归档）。
- 使用 `once_cell::sync::Lazy` 缓存了 3 个正则表达式集合（JS 导入解析、DDG HTML 解析）。

### 架构

- `agent.rs` 拆分：620→576 行，3 个工具函数提取到 `agent_utils.rs`。
- `chat.rs` 拆分：592→550 行，`edit_with_external_editor` 提取到 `commands/editor.rs`。
- `skills.rs` 重构：IO（文件读取）与解析（YAML frontmatter）分离，支持单元测试。

### 测试覆盖

- 测试从 47 个增加到 **173** 个（+126 个新测试，增长 268%）。
- 新增测试模块覆盖所有 crate 中的 20+ 模块。
- 涵盖 `agent_utils`、`editor`、`message`、`session`、`tool`、`provider`、`slash_command`、`bg_session`、`memory`、`skills`、`compaction`、`coordinator`、`policy`、`error` 中的纯函数。
- `tool-codegraph`（11 个工具）和 `tool-builtin`（19 个工具）的注册表测试。
- `session_store`（SQLite 往返）、`undo`（多步链）、`approver`（会话授权）的集成风格测试。

### CI

- GitHub Actions CI 工作流：fmt 检查 → clippy → 构建 → 测试 → 发布构建。

### 统计

- 8 个 crate，约 14,700 行 Rust 代码，30 个内置工具（19 个原生 + 11 个代码图谱），9 个 CLI 子命令。
- 发布二进制文件约 11 MB，零运行时依赖。
- 173 个单元测试，0 个 clippy 警告，0 个文档警告。

## [0.1.0] — 2026-06-29

### Phase 1 — 代码图谱 + Web 工具（P0）

- **8 个代码图谱工具**：`list_symbols`、`read_symbol`、`find_references`、`trace_callers`、`trace_callees`、`trace_chain`、`file_deps`、`blast_radius` — 正则/文本符号匹配、调用图 BFS、影响分析。（注：`repo_map` 是后来首个真实 tree-sitter AST 使用点。）
- **2 个 Web 工具**：`web_search`（SearXNG/DuckDuckGo）、`web_fetch`（HTTP→Markdown）。
- 新增 crate：`crates/tool-codegraph/`。

### Phase 2 — Session 持久化 + search_replace + auto_fix（P0）

- Session 持久化：`~/.dtcloud-code/sessions/<hash>/<id>.jsonl`，每次 turn 追加写入。
- 斜杠命令：`/resume`、`/undo`、`/clear`、`/compact`、`/cost`、`/session`。
- `search_replace`：多文件批量替换，支持正则 + 捕获组。
- `change_dir`：切换 agent 工作目录。
- `auto_fix`：lint/typecheck → 解析错误 → 迭代修复循环。

### Phase 3 — Skills + 项目指令 + 记忆 + 多 Provider（P1）

- Skills 系统：`SKILL.md` + YAML frontmatter，`use_skill` 工具，`~/.dtcloud-code/skills/` + `.dtcloud-code/skills/`。
- 项目指令：`.dtcloud-code.md` 注入系统提示。
- 持久化记忆：`remember`/`recall`/`forget` 工具，`~/.dtcloud-code/memory/`。
- Provider 预设：内置 DeepSeek、GLM、Qwen、Claude、Ollama、SiliconFlow。

### Phase 4 — 后台 Session + Bash 后台 + 向导 + Plugin 安装（P2）

- 后台会话管理器：`BgManager`（16 槽位），tokio task 生成。
- 首次运行向导：3 步（语言 → Provider 预设 → 确认），幂等，cwd 只读回退。
- 插件安装：`dtcloud-code plugin install|list|remove` CLI + `/plugin` slash。Git clone → 加载 skills/commands/MCP。

### 低价值差距补齐（#12–#17）

- **#14 Daemon 模式**：`serve` 连接到真实 Agent（`/api/chat` 运行 agent，`/api/tools` 列出工具）。
- **#17 Bash 后台**：`run_in_background=true` → 分离生成（setsid）+ `~/.dtcloud-code/bg/<pid>.log`。
- **#16 首次运行向导**：3 步交互式，幂等跳过，只读 cwd 回退到 `~/.dtcloud-code/config.toml`。
- **#15 插件安装**：`dtcloud-code plugin install|list|remove` + chat 内 `/plugin` slash。
- **#12 OAuth 登录**：`dtcloud-code login/logout`，授权码流程（本地回调 server + 浏览器 + token 交换），`~/.dtcloud-code/auth.json`（chmod 600）。
- **#13 图片/VL**：`read_image` 工具（base64 + 元数据 + PNG/JPEG 尺寸解析），TUI Ctrl+V 剪贴板粘贴（xclip/wl-paste/pbpaste），`/image <path>` slash。

### Phase 5 — 体验优化（🔵）

- **5.1 SSE 流式 serve**：`POST /api/chat/stream` 返回 `text/event-stream`，包含 `text`/`tool_call`/`tool_result`/`done`/`error` 事件。前端 JS 重写以支持增量显示。
- **5.2 `/bg` chat 接入**：chat 循环中的 `/bg <prompt>`、`/bg list`、`/bg drop <N>` 斜杠命令。每个提示前刷新完成通知。
- **5.3 记忆 BM25**：`recall` 搜索从线性子串匹配升级为 BM25 评分（K1=1.2，B=0.75，top-5，键权重 2 倍）。空查询 → 按修改时间取最近 k 条。
- **5.4 Coordinator `--planner`**：`dtcloud-code run --planner` 启用双模型协作（planner → 计划 → executor）。独立会话，前缀缓存稳定。

### 质量

- 所有构建警告清零（未使用导入，TUI 变体上的 dead_code allow）。
- README 扩展：9 个 CLI 子命令，24 个内置工具表，斜杠命令表，Phase 5 路线图。
- ROADMAP 更新：Phase 1-4 + 全部 17 个差距标记 ✅；Phase 5 部分包含设计说明。
- 单元测试：核心、tool-builtin、cli（auth、bash、plugin_install、login、read_image、memory BM25）共 20+ 项。
- 端到端冒烟测试：安装向导（4 种路径），插件安装（6 种路径）。

### 统计

- 9 个 crate，约 9400 行 Rust 代码，25 个内置工具，9 个 CLI 子命令。
- 发布二进制文件约 7 MB，零运行时依赖。
