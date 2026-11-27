# omp-toolkit 调研与借鉴方案

- 调研日期：2026-11-25
- 调研对象：[omp-toolkit](https://github.com/y26s4824k264/omp-toolkit) v0.3.0（源码快照 main 分支，本地深读）
- 调研方式：本地克隆全源码逐文件阅读 + 与本仓现状逐点对照（深读笔记 4 份，见附录）
- 本文档目的：给出「学什么、怎么放进来」的分级清单与落地路线，供立项决策

## 1. TL;DR

omp-toolkit 是把编码 agent **Oh My Pi**（can1357/oh-my-pi，Stencil Labs）v19.0/19.1 的「工具层」抽出来做成的独立 CLI + MCP server，MIT 许可。它与本仓是同类项，且本仓**已有两次 omp 形态吸收先例**（`diag_feedback` 写后诊断环、memory 两阶段固化管线，源码注释均标注「omp 吸收」），这条借鉴路线是被实践验证过的。

结论分四档：

| 档位 | 内容 | 成本 |
| --- | --- | --- |
| **P0 立即吸收** | 编辑工具的纪律层：预览即补丁 + `git apply --check`、错误文案即 API、渐进匹配梯+宁拒勿改、防循环三件套、路径安全原语收敛、出参预算体系 | 低（改现有代码，无新依赖） |
| **P1 引入能力** | ripgrep 系检索、tree-sitter 收编 + parse_cache、AST 编辑/检查、service_ready、ranked_find | 中（依赖收编 + 高风险门禁） |
| **P2 形态参考** | MCP server 出口、learn/goal 项目状态模型、安装器/发布纪律、流式容错预览 | 视路线图 |
| **不采用** | WASM 语法包、DAP 调试会话、watch 五后端自研、ovnfs、tokenizer 内嵌词表 | — |

## 2. omp-toolkit 是什么

**定位**：一套本地运行的代码检查/补丁预览/Shell/LSP/调试工具，不依赖 Oh My Pi 本体，也不需要模型账号。装好后把 `omp` 注册为 stdio MCP server，供 Codex、Claude Code、WorkBuddy、Claude Desktop 等客户端外挂使用——即「把一个成熟编码 agent 的工具能力，变成任何 agent 都能用的公共设施」。

**架构**（Rust workspace + Node 辅助脚本）：

```
omp-refactor (CLI)         src/：read/hashline/sloppy/ast/ast-find/read-summary/
                           ranked-find/token-count/learn/goal
omp-toolkit-mcp (MCP)      src/mcp.rs：rmcp 3.11 stdio server，10 个只读工具
crates/edit                编辑引擎：replace/patch/apply_patch/hashline/sloppy 五模式
crates/ast                 ast-grep-core + tree-sitter，58 语言（18 native + 40 WASM 按需）
crates/xfs                 检索与执行基座：grep/walk/watch/glob/ignore/exec
crates/vfs                 可注入文件系统抽象（provider 契约，native win/unix）
crates/diff                unified diff 基元
magic/ shell/ lsp/ debug/ stats/ tokenizer/ profile/   Node mjs 脚本：计划-校验管线、
                                                           日志保留/精简、LSP 诊断、DAP、
                                                           上下文统计、离线 token 计数
```

**核心理念**（README 与 server instructions 写死）：所有编辑类操作**只预览、不落盘**，产出标准 git patch；应用前的 `git apply --check` 与 `git apply` 归 agent 的 shell 执行。MCP 层 10 个工具全部 `read_only_hint`。

## 3. 核心机制与设计决策

以下只展开对本仓有决策价值的部分。全部细节（含文件:行号证据）在附录笔记中。

### 3.1 编辑引擎：五模式与「纯引擎 + 宿主写盘」

- **数据流**：流式参数 → 容错 JSON 投影（修复半截 JSON、词法定位 edits 闭合）→ `ModeEngine::preview`（流式 diff）→ `stage` 全内存产出 `StagedFile[]` → plan 守卫 → 宿主 `EditWriter` 回调落盘。引擎本身**从不写盘**（"Rust never touches disk for writes"），预览与落盘共用同一 stage 实现，天然不会「预览与实际不一致」。
- **五模式**：`replace`（内容寻址 + fuzzy 空白匹配）、`patch`（hunk 主工具，exact→trim→unicode→prefix→substring→fuzzy 十级渐进匹配梯，每级置信度不同）、`apply_patch`（Codex envelope 格式，同一引擎但砍掉全部模糊策略——「同一引擎、两档严格度」）、`hashline`（行号 + 内容 tag 双绑定）、`sloppy`（语法感知块操作：报开头行即可定位整块，绝不引用旧块全文）。
- **原子性边界**：第一笔写之前失败 = 全部拒绝；写盘中失败 = 已写的保持 + 错误原样冒泡；多文件错误带 `[path]` 前缀 + "No files were modified"。预览期获得的许可/答案在 apply 期一律作废重取。
- **提示词即工具描述**：`crates/edit/prompts/*.md` 经 `include_str!` 编译进二进制，与引擎同版本演进；结构统一 `<instruction>/<parameters>/<output>/<critical>/<avoid>`，MUST/NEVER 措辞与引擎错误文案互相引用（"失败必重读、绝不重试同一 diff、格式化交给一次性 formatter"）。

### 3.2 hashline 锚协议（最有含金量的单项机制）

- 文件读取时返回 4-hex XXH32 内容 tag；编辑必须携带 `[path#tag]` 头，模型只能编辑**看到过的行**（seen-lines 守卫拒绝未显示行）。
- tag 过期三级恢复：other-file tag 检测 → 旧快照 remap（含「行号本来就是现行」的反启发守卫）→ mismatch 回显锚点上下 2 行并记账（错误回复即重发授权）。
- 会话级快照 LRU（64 MiB 上限）记录「模型到底看见过什么」，编辑溯源到未平移原始行号。

### 3.3 AST 与 parse_cache

- ast-grep-core 封装，58 语言；native 语法链接 + WASM 按需双源，WASM store 每线程按已解析字节退役（防 wasmtime 注册表膨胀）。
- `parse_cache.rs`（1077 行，笔记评价「本 crate 最精华」）：内容寻址（xxh64+长度+语言，命中仍逐字节复核）、按树内存 64 MiB LRU、路径保留 current+previous 两版、无错树才增量重解析（>50% 编辑回退全量）、clock 票券防陈旧解析回退。
- **AST 改写后强制 re-parse**：structural/magic 的管线都内建「改完必须还能 parse」，语法错误直接拒绝输出。

### 3.4 检索（xfs）与工程纪律

- grep 模式五级降级链（花括号净化→Rust regex→PCRE2→括号转义→字面量，永不失败；macOS 默认关 PCRE2 JIT）——专治 agent 生成的劣质正则。
- vendored `grep-searcher` 三文件补丁：PushSearch 事件流与 reader 逐位等价（流式搜索不阻塞 async）、修复 `^/$` 快路径误启用。
- `ranked_find`：IDF clamp + 路径加成 + coverage 优先 + 5 秒预算——比裸 grep 更适合「关键词→文件」。
- 取消传播：`AtomicBool halt + Drop guard` + `CancellationToken` 双轨。

### 3.5 MCP server 与出参预算

- rmcp 宏（`#[tool_router]`/`#[tool]`）建 stdio server，10 工具（hashline_read/hashline_preview/ast_preview/ast_find/read_summary/shell_parse/log_minimize/token_count/service_ready/profile_summary），全部只读。
- 出参预算体系：12 KB 内联上限、超限产物落盘只返回路径、按行截断 + UTF-8 边界处理、50 s 子进程超时 + `kill_on_drop`、root canonicalize + 逐段路径包含校验。

### 3.6 learn / goal：项目级持久化

- `.omp-toolkit/learning|goals` 目录；learn 按内容 FNV-1a 寻址天然去重，SKILL.md 草稿 create/update 语义分离 + YAML 注入防御。
- goal：objective 固定 + 独立里程碑 + criterion 级验收证据 + `ready_for_review` 派生字段；state.lock 文件锁、原子写（NamedTempFile + persist_noclobber）、全链拒绝 symlink、schema_version 校验。

### 3.7 magic：三层防幻觉计划-校验管线

prepare（SHA-256 快照 + 摘录视图）→ reply（8 种行操作 DSL）→ preview（容错编译为唯一 replace + 块边界确认）→ 原生层再校验语法。把「模型描述 → 补丁」的每一步都变成可校验对象。

### 3.8 安装器与发布纪律

两层安装器（引导脚本只做校验下载）+ SHA-256 全链（Node、脚本、归档）+ 归档条目白名单 + 原子 rename 安装 + `<!-- omp-toolkit -->` 标记块管理 CLAUDE.md/AGENTS.md 指令注入 + 「已有 omp 条目不动」的注册礼貌。release.yml 六平台矩阵、上游源码钉 commit 构建、版本一致性校验。

## 4. 与本仓现状对照

| 能力面 | omp-toolkit | 本仓现状 | 差距/机会 |
| --- | --- | --- | --- |
| 文本编辑 | 五模式引擎、纯内存 stage、宿主写盘 | `edit_file`（str_replace + `expect_tag` 陈旧读校验）、`write_file`/`edit_file` fs_atomic 原子写 | 我们已有 tag 机制；缺三级恢复、匹配梯、严格度分档 |
| 补丁 | patch + git C-quoting + `git apply --check` 契约 | `apply_patch`（unified diff + fuzzy + 路径走私拒绝） | 缺「先 check 再 apply」与生成 patch 的预览出口 |
| 错误语义 | 文案即 API：kind 稳定、带下一步指引 | typed error 体系 | 缺「模型可见文案稳定 + 防循环文案」层 |
| 检索 | ripgrep 系 + 模式降级链 + ranked_find | 自研 regex + glob | 无 ripgrep 引擎；agent 劣质正则会炸 |
| AST | ast-grep-core + 58 语言 + parse_cache | tree-sitter 仅 tool-codegraph 本地声明（5 语法），repo_map/ast_search 之外仍是 regex | tree-sitter 未收编 workspace；存在已知迁移债 |
| LSP | 完整客户端 + rename 白名单校验（临时 bare repo 预览） | `crates/lsp`：9 查询 + 诊断，8 语言，无 rename | 我们 LSP 更完整；rename 预览可学其沙箱纪律 |
| MCP | server（rmcp，对外暴露工具） | plugin crate = MCP client（stdio+HTTP+OAuth） | 无 server 出口 |
| 记忆/学习 | learn（内容寻址经验库 + SKILL.md 草稿） | memory crate SQLite+FTS5，两阶段固化（已吸收 omp 形态） | 缺「项目经验」层与 SKILL 草稿化 |
| 长目标 | goal 状态机（证据+ready_for_review） | automation/goal（SQLite） | 缺 criterion 证据与派生字段 |
| 防循环 | identical-payload 计数 STOP + 配套文案 | dispatch loop guard（工具层） | 缺模型侧 identical-payload 检测 |
| 工具出参 | 12 KB 预算 + 落盘路径 + 按行截断 | 各工具各自处理 | 无统一预算体系 |

## 5. 借鉴清单

### P0 —— 纪律层，立即吸收（改现有代码，无新依赖）

1. **「预览即 git patch + `git apply --check`」契约**：`apply_patch` 增加纯预览出口（返回标准 git patch，含 C-quoting 与 no-newline-at-eof）；应用路径强制先 `--check` 再 apply。失败输出必须带「重读后重做新补丁，绝不重试同一 diff」。
2. **错误文案即 API**：typed error 增加「模型可见 Display 逐字节稳定 + kind 分类 + 内建单测保证 kind 完备」；编辑类错误统一带下一步（closest match 行号+相似度、多命中前 5 窗口、「resend under #current-tag」）。
3. **渐进匹配梯 + 宁拒勿改**：`edit_file`/`apply_patch` 的匹配策略分级并带策略标签进警告（"matched via fuzzy strategy… Re-read the file"）；部分行匹配直接拒绝而非猜测。可为不同模式配不同严格档（apply_patch = 严格档）。
4. **防循环三件套**：dispatch 层对 identical-payload 编辑连续计数（3 次升级 STOP），错误文案配套「This exact payload will keep being rejected until it changes」。
5. **路径安全原语收敛**：逐段拒绝 `..`/绝对分量、symlink/reparse 全链拒绝、canonicalize 后 `starts_with(root)` 包含校验——收敛为一处原语供所有写路径复用（对标 `project_state.rs` 的 `directory/checked_metadata`）。
6. **出参预算体系**：工具响应统一 12 KB 级内联预算 + 超限落盘返回路径 + 按行截断 + UTF-8 边界安全。
7. **`expect_tag` 升级为三级恢复**：other-file tag 检测 → 旧快照 remap → mismatch 回显上下 2 行并记账。

### P1 —— 能力引入（依赖收编，走完整门禁）

1. **ripgrep 系检索收编**：`grep-regex`/`grep-searcher`/`ignore`（或 omp 的 `pattern.rs`+`ignore.rs` 思想）进 `[workspace.dependencies]`；替换自研 regex 搜索，清 codegraph 迁移债；模式五级降级链直接学（agent 正则容错）。vendored grep-searcher 三文件补丁可参考移植。
2. **tree-sitter 收编 workspace**：把 tool-codegraph 的本地声明上收到根 Cargo.toml；引入 `parse_cache.rs` 的内容寻址缓存思想（连同测试搬）。
3. **AST 编辑工具**：`ast-grep-core` 引入，提供 `ast_find`/`ast_edit`；改写后强制 re-parse 拒语法错误。
4. **service_ready 工具**：日志 offset 起始正则 + 回环 TCP + PID 探测三合一，把「等 dev server 起来」从 sleep 轮询变成确定性原语。
5. **ranked_find**：IDF clamp + 路径加成 + coverage + 5 秒预算，增强「关键词→文件」定位（对 agent 找代码场景收益直接）。

### P2 —— 形态参考（结合路线图决定）

1. **MCP server 出口**：用 rmcp 把本仓工具暴露为 stdio MCP server（`dt` 注册名），让其他 agent/IDE 外挂我们的能力。omp 证明该形态轻量可行；与现有 plugin（client）正好闭环。
2. **learn/goal 对标**：goal 补「criterion 级证据 + `ready_for_review` 派生」；memory 增加项目经验层（内容寻址去重）+ SKILL.md 草稿化（对接本仓 SKILL.md frontmatter 规范，需注意 YAML 注入防御）。**立项 RFC**：[batch12_rfc_learn_goal.md](batch12_rfc_learn_goal.md)（提案，待拍板）。
3. **流式容错预览三件套**：半截 JSON 修复解析、尾部未完成 section 只裁剪不报错、generation 计数防重复推送——直接可用于 WebUI 实时编辑预览。
4. **安装器/发布纪律**：SHA-256 全链校验、归档白名单、原子 rename、标记块管理指令注入——对照 `scripts/` 现有发布脚本查缺。

### 不采用

- **WASM 语法包**（wasmtime+cranelift+cmake 编译成本大 + 已知注册表膨胀坑，native 语法足够）
- **DAP 持久调试会话**（我们无此需求面）
- **watch 五后端自研**（用 notify 即可，按需取其平台坑笔记）
- **ovnfs**（专有 NFS overlay）、**tokenizer 内嵌词表**（provider 层已覆盖）
- **outline/summary/block**（服务 omp 自有编辑协议，无本仓消费方）

## 6. 许可证与合规

- omp-toolkit 为 **MIT**（含来自 Oh My Pi v19.0/19.1 的 MIT 部分，作者 Stencil Labs, Inc.）；本仓同为 MIT，无冲突。
- 直接抄代码（如 `omp-diff`、`xfs/exec.rs`、`parse_cache.rs`、vendored grep-searcher 补丁）时：保留原版权声明，在仓库 `THIRD_PARTY_NOTICES` 类文件登记来源与上游 revision（omp 仓库 `THIRD_PARTY_NOTICES.md` 可作格式范本）。
- 学思想重写（大部分 P0 项）无许可义务。

## 7. 建议落地顺序

| 阶段 | 内容 | 涉及面 | 门禁 |
| --- | --- | --- | --- |
| 一 | P0 的 1–7（纪律层） | `crates/tool-builtin`、`crates/core` dispatch、typed error | `quality:quick` |
| 二 | 测试基建：JSON fixture harness（五层断言：落盘字节/错误文案/结果文本/写盘次数/删除清单）+ 跨语言场景目录 + 真实 `git apply --check`/`git apply` 兼容性测试；先建 harness 后改引擎 | `crates/tool-builtin` 测试目录 | `quality:quick` |
| 三 | P1 依赖引入（ripgrep 系、tree-sitter 收编、ast-grep-core）+ 迁移债清理 | 根 `Cargo.toml`（高风险文件）、tool-codegraph、tool-builtin | `quality:full`（依赖+权限面变更） |
| 四（可选） | P2：MCP server 出口、learn/goal 对标、流式预览、安装器纪律 | 新 crate / plugin / memory / scripts | `quality:full`（跨端协议） |

每阶段独立 PR（功能分支 + AtomGit），阶段一/二不动依赖，评审面小；阶段三是高风险文件改动，单独走。

## 8. 风险与待证项

- `fuzzy.rs` 评分细节、`sloppy/apply.rs` echo 恢复、`hashline/patcher.rs` stage_section 全文未逐行核对（结构已知）——引用时以符号名定位，勿依赖行号（见笔记 §7 待证项）。
- 上游 TypeScript parity 断言原文不在本地，无法二次复核。
- ast/xfs 编译成本估计为低置信（笔记 §1.7/§2.8），阶段三立项前应实测 `cargo build -j` 增量。
- GitHub 直连在此网络环境不可用，本次源码经 ghproxy.net 取 tar 包；若需复现深读，用 `git clone https://gitclone.com/github.com/y26s4824k264/omp-toolkit`（本次 504，不稳）或 `ghproxy.net` tar 包。

## 9. 附录：深读笔记索引

本次调研的四份详细笔记（含文件:行号级证据）暂存于仓库根 `_tmp-omp-notes/`，若立项可搬入 `docs/plans/` 作为评审材料：

- `_tmp-omp-notes/edit-engine.md` —— 编辑引擎五模式、hashline 协议、测试体系（约 36 KB）
- `_tmp-omp-notes/ast-xfs-vfs.md` —— AST/parse_cache/检索/vfs/vendor 分析（约 40 KB）
- `_tmp-omp-notes/cli-mcp-ecosystem.md` —— MCP server、learn/goal、magic、安装器、发布流程
- `_tmp-omp-notes/our-inventory.md` —— 本仓现状盘点（tool-builtin/lsp/memory/plugin/core/docs 惯例）
