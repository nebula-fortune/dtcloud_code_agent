# RFC batch10 —— 阶段三（P1 依赖收编）立项草案：编译成本实测与切片方案

> 状态：**草案，未拍板**。实测数据见 §2；拍板点见 §4（D1–D4）。
> 前置：batch8 阶段一（PR #185）、batch9 阶段二（PR #186）评审合并后生效。

## 1. 背景与目的

`docs/plans/omp_toolkit_adoption.md` §8 明确：「ast/xfs 编译成本估计为低置信，
阶段三立项前应实测 cargo build 增量」。本文以真实编译数据回答：
**P1 依赖收编到根 `Cargo.toml` 的一次性与边际成本是否可接受**，并给出切片方案。

P1 五项中，只有三项涉及真实新依赖（编译成本）：

| P1 项 | 性质 | 编译成本问题 |
| --- | --- | --- |
| ripgrep 系检索收编 | 新依赖（grep-searcher/grep-regex/grep-matcher/ignore，可选 pcre2） | 有，实测 §2 |
| tree-sitter 收编 workspace | **声明上收**（tool-codegraph 已本地声明 tree-sitter 0.25 + 5 语法，已在 lock） | **≈0**（基线已付） |
| ast-grep-core AST 编辑 | 新依赖 | 有，实测 §2 |
| service_ready 工具 | 纯自研（日志 offset 正则 + 回环 TCP + PID 探测） | 无 |
| ranked_find | 纯自研（IDF clamp + 路径加成 + coverage + 5s 预算） | 无 |

## 2. 实测数据（2026-11-26，本机 win32 / rustc 1.90.0 / debug profile）

复现方式：临时工程 `%TEMP%\stage3-depcost`（`cargo init` + 逐组加依赖 +
`Measure-Command cargo build`），未触碰仓库根 `Cargo.toml`。

| 测量项 | 结果 | 说明 |
| --- | --- | --- |
| 工作区基线：`cargo check --workspace --all-targets`（warm） | **53.7s** | 现状全量检查耗时；依赖编译为一次性，之后 warm 不变 |
| ripgrep 系子集（grep-searcher+grep-regex+ignore） | **11.8s / 29 crates** | 含 regex-automata、encoding_rs |
| ast-grep-core 0.39.9（+tree-sitter 0.25.10） | **3.1s / 5 crates** | tree-sitter 与 codegraph 同版本共享，仓库内边际更低（ts 已在基线） |
| pcre2 0.2.11（含 cc 编译 C 库 pcre2-sys） | **5.1s / 10 crates** | 本机已具备 C 工具链；**CI 是否具备为待证项 D4** |
| ast-grep-core 0.51.3 路线（拉 tree-sitter 0.27） | 9.6s / 26 crates | **弃**：tree-sitter 0.25+0.27 双主版本共存，二进制与心智双份成本（D2） |
| **全套净编译**（pin 全集 + ast-grep-core 0.39.9 + pcre2，干净 target） | **11.2s / 60 crates** | 一次性成本；此后 warm check 增量 ≈ 0 |

**结论：一次性 debug 编译成本 ≈ 11–17s（60 crates），相对 53.7s 基线为 ~20–30%
一次性开销，无持续迭代成本。低置信估算已被实测推翻——成本不是阻塞项。**

## 3. 版本与 MSRV 实证（D1/D2 的证据）

workspace：`rust-version = "1.89"`、`resolver = "2"`、`edition = "2021"`；
本机 rustc 1.90.0。

- **最新 grep-* 声明 MSRV 1.96**（grep-searcher 0.1.18 / grep-regex 0.1.15 /
  grep-matcher 0.1.10，rust_version=1.96）> 1.89。
- **pin 全集全部无 MSRV 声明或 ≤1.89**，实测 build exit 0：
  - grep-searcher **0.1.17**（omp vendor 基线同版本，其三文件 fast-path 补丁
    可直接照抄——笔记 §5.1）
  - grep-regex **0.1.14**、grep-matcher **0.1.9**（0.1.15/0.1.10 声明 1.96）
  - ignore **0.4.35**（MSRV 1.88 ≤ 1.89）
  - ast-grep-core **0.39.9**（MSRV 1.79；依赖 tree-sitter 0.25.10 与 codegraph 单版本对齐）
  - pcre2 **0.2.11** / pcre2-sys 0.2.10（无声明）
  - tree-sitter **0.25.10**（MSRV 1.76，已在 lock）
- ast-grep-core **0.39.9 是与 workspace tree-sitter 0.25 对齐的最后一代**：
  0.51.x 起依赖 tree-sitter 0.27。omp 自用 0.39（笔记 §1.7），vendor 补丁与
  parse_cache 移植均以 0.39 生态为参照。

## 4. 拍板点

- **D1 MSRV 策略**：推荐 **保持 1.89 + pin 旧版 grep-***（§3 全集；omp 补丁基线
  0.1.17 同款）。备选：workspace 升 MSRV 到 1.96 换最新版——影响所有贡献者
  工具链，且 om p自己也 pin 0.1.17，无收益。
- **D2 ast-grep-core 版本**：推荐 **0.39.9**（tree-sitter 单版本对齐）。
  备选 0.51.3：双 tree-sitter 主版本共存，弃。
- **D3 pcre2 是否首期引入**：推荐 **首期不引入**（降级链第三级 PCRE2 可以
  后补；先省 CI C 工具链风险与 10 crates）。S2 降级链先实现到
  `regex::escape` 字面量兜底（五级链缺第三级），pcre2 作为独立小切片随 D4
  验证后补。——已于 2026-11-26 由 S6 切片后补（见 §5 记录）。
- **D4 CI 工具链待证**：pcre2-sys 的 cc 编译在本机通过；**CI runner 是否有
  MSVC Build Tools 未验证**——引入 pcre2 前必须在 CI 实测一次。

## 5. 切片方案（拍板后开工；每片独立 commit）

- **S1 声明收编（根 Cargo.toml，高风险文件）**：pin 全集进
  `[workspace.dependencies]`（grep-matcher 0.1.9 / grep-regex 0.1.14 /
  grep-searcher 0.1.17 / ignore 0.4.35 / ast-grep-core 0.39.9）；
  tool-codegraph 的 tree-sitter/语法声明上收 `workspace = true`；`Cargo.lock`
  变更随片提交。门禁：`quality:full`（依赖+高风险文件）。
- **S2 ripgrep 检索迁移**：tool-builtin 的 grep_tool/search_replace 底座换
  grep-searcher + grep-regex + ignore；模式降级链照抄思想
  （sanitize_braces → Rust regex 行锚定 → （D3 后）PCRE2 → 裸括号转义 →
  字面量兜底，「除字面量全败外永不报错」）；行为以既有 fixture/单测锁定；
  评估移植 grep-searcher fast-path 补丁（笔记 §5.1 正确性 bug）。门禁：
  `quality:quick`。
- **S2 实施记录（2026-11-26）**：
  - 新增 `core::pattern`（降级链五级，PCRE2 档留位未接）+ 9 单测；
    `tool-builtin::walk`（ignore 底座收集器：隐藏/.git 跳过、filter_entry
    深度剪枝并上报截断原因、确定性排序、文件数上限、取消令牌）+ 5 单测。
  - grep_tool：模式降级链 + ignore walk + **字节级匹配**（非 UTF-8 文件
    不再被整文件跳过，命中行 lossy 输出）+ 二进制检测（首 64KiB NUL，omp
    scan.rs 同语义）+ 全部同步操作入 `spawn_blocking`。输出格式
    （`path:line` + `  >  N\tline` 窗口）与旧实现逐字节一致（既有单测全过）；
    原 `invalid regex` 报错按拍板移除（降级链语义）。
  - search_replace：文件发现换 `ignore` 底座（与 grep_tool 共用收集器）；
    regex 编译保持严格（replace 语义的静默降级比报错更危险，omp 降级链
    仅用于搜索侧）。逐文件处理保持 async（tokio 写盘）。
  - **偏差：grep-searcher 未引入**（评估结论）：omp 自身也未用 searcher
    做扫描器（笔记 §2.2「自研不走 grep-searcher」）；其 Sink 上下文窗口
    回调无法逐字节复现既有输出格式（合并逻辑在 printer 层）；我们以
    10MiB 整读为界，searcher 的流式价值场景不存在；fast-path 补丁随
    searcher 一起不适用。RFC 三件套实际落地 grep-regex + ignore 两件，
    searcher 若未来需要 >10MiB 流式再评估。
- **S3 parse_cache 移植**：内容寻址（xxh64+长度+语言，命中逐字节复核）、
  按树内存 LRU、clock 票券思想移植进 codegraph（连同上游测试）；顺手清理
  repo_map/ast_search 的迁移债。门禁：`quality:quick`。
- **S3 实施记录（2026-11-26）**：新增 `tool-codegraph/src/parse_cache.rs`
  （**思想移植，非逐行搬运**——上游源文件不在本地，按笔记描述重新实现）：
  内容寻址键 = SipHash64(content)+len+lang（omp 用 xxh64；改用 std 固定键
  SipHash 零新依赖，命中以「调用方本次传入字节重算 key」校验，与逐字节
  复核同效）；路径槽 current+previous 双缓冲（内容交替免重解析）；
  generation 代次票券（omp clock ticket 的同步 API 适配）；预算按源码字节
  近似树内存，默认 64 MiB，超预算按代次升序逐出其它路径；错误树不缓存。
  5 单测（命中/内容变更+previous 晋升/跨路径不共享/预算逐出/同长度不同
  内容不误命中）。接入面：ast.rs 五个解析消费函数（definitions/
  identifier_lines/function_defs/call_sites/run_compiled_query+run_query）
  全部穿 path 参数走缓存，7 个调用文件同步更新；ast_search/trace 系/
  list_symbols/read_symbol/find_references 的重复解析收益直接生效。
  **迁移债处置**：~~repo_map 仍是 regex 汇总性质（跨语言无 grammar 兜底）~~
  强行 AST 化会改变输出行为，超出缓存范围——记录为后续评估项，不在
  S3 强改。
  **评估结论（2026-11-26，评估项关闭——原文描述与代码事实不符）**：repo_map
  自引入提交 `0f1cbdb1`（「Aider 路线，tree-sitter + PageRank 补 ast_grep
  待办」）起即为完整 AST 实现——6 语言（Rust/Python/JS/TS/TSX/Go）各用
  grammar 自带 `TAGS_QUERY` 提取符号（`QueryCursor` + capture 分类），
  file-level 引用聚合 + PageRank + 进程级 path+mtime 缓存（1024 文件上限，
  `71245f58` 限界）；**不存在 regex 汇总版本**，无需 AST 化。真实可选增强
  （非缺陷，均不立项）：① 语言覆盖仅 6 种，Java/Ruby/C#/Kotlin 等被
  `collect_sources` 跳过无 grammar 兑底——按用户仓型再议是否加 grammar
  依赖；② repo_map 的 Tag 级 path+mtime 缓存与 S3 parse_cache（语法树级、
  内容寻址）并存——缓存对象不同（Tag vs Tree），不强行统一。
- **S4 ast_find / ast_edit 工具**：ast-grep-core 提供 AST 查询与改写两个
  新工具；**改写后强制 re-parse，语法错误直接拒绝输出**；新工具接入
  sandbox/permission gate 与 expect_tag 体系（复用 batch9 registry）。
  门禁：`quality:quick` + 新工具 fixture。
- **S4 实施记录（2026-11-26）**：新增 `tool-codegraph/src/ast_grep_lang.rs`
  （core 0.39.9 只带引擎不带语言——`Language`/`LanguageExt` 按 `ast::Lang` 实装，
  grammar 与 ast.rs 同源同代 tree-sitter 0.25，无第二份解析栈；Rust/Python/Go 的
  `pre_process_pattern` 把元变量 `$` 换成 expando `_`，JS/TS 家族 `$` 本身合法）+
  `ast_find.rs`（omp discovery.rs 语义：1-based 行/列 + 字节偏移、captures、
  next_offset 跨文件分页、5s 预算+截断标注）+ `ast_edit.rs`（omp structural.rs
  语义：改写前 pre-parse 校验 + 改写后强制 re-parse，任一有语法错误整体拒绝；
  单趟 replace_all + 逆序 splice；max_edits 超限整体拒绝不给部分应用；
  纯 CRLF 保持；expect_tag 陈旧校验复用 batch9 content_tag；预览优先，apply=true 才写盘）。
  工具接入既有 registry（all_codegraph_tools 13→15）；读类 read_only=true /
  写类 read_only=false 走既有权限门禁分类。22 新单测。
  **关键实测**：ast-grep pattern 高度容错——语法非法片段经 ERROR 恢复仍能编译
  （多节点列表 pattern），真正 PatternError 极罕见；Rust 语句级 pattern（let 非 item）
  靠 ERROR 单子节点下降命中；Go 顶层裸表达式 ERROR 形状不稳定（可能不下降→0 命中）
  且多顶层项报 MultipleNodes——文档与描述注明 statement 级 pattern 需包在合法程序节点内。
- **S6 pcre2 第三级（D3 后补切片，2026-11-26）**：`core::pattern` 第 3 级接线——
  regex 不认但 PCRE2 认的语法（lookaround/反向引用等）用**原始** pattern 过 PCRE2
  （第 2 级产物只服务 regex 引擎；PCRE2 自把不成量词的 `{` 按字面量处理），
  degraded="pcre2"，永不报错语义不变；`tool-builtin` 新增 `pattern_matcher.rs`
  （枚举 PatternMatcher：Regex/Pcre2 分支——grep_matcher::Matcher 泛型默认方法
  非 dyn 安全，两个消费方只用 is_match，枚举最小化接线面）。pcre2 "=0.2.11"/
  pcre2-sys 0.2.10 仅声明 edition 2024、无 rust-version 字段，与 MSRV 1.89 兼容
  （grep-* 1.96 的问题不适用）；C 工具链本机 MSVC 已实测（§2），Linux runner
  gcc 由本切片 PR CI 实证（D4 闭环载体）。ranked_find 的字面量交替 pattern
  不走降级链，不接引擎分支。
- **S5 service_ready + ranked_find**（纯自研）：日志 offset 起始正则 +
  回环 TCP + PID 探测三合一工具；ranked_find 关键词→文件排序（IDF clamp +
  路径加成 + coverage + 5 秒预算）。门禁：`quality:quick`。

顺序 S1 → S2 → S3 → S4 → S5；S1 单独一个 PR（高风险门禁），S2–S5 可按批
合并 PR。全部基于届时最新 origin/master，新分支不叠加现有 MR。

## 6. 非目标

- tree-sitter WASM 语法包（wasmtime/cranelift 分钟级编译 + 已知 40GiB
  store 泄漏案例，笔记 §1.2——不采用，与调研结论一致）。
- omp 的 xfs/vfs crate 整体搬移（我们的 tool 层已有等价基座，只收编
  上述单点能力）。
- MCP server 出口、learn/goal（P2，另行立项）。

## 7. 待证项残留

- **CI 是否具备 pcre2 C 编译工具链（D4）——由 S6 PR CI 实证**（ubuntu runner
  自带 gcc；Windows 发布构建的 MSVC 已在 §2 本机实测）。
- release/lto profile 下 pin 全集的体积增量（ qualitatively：pcre2 C 库
  ~1–2MB、tree-sitter 已在基线；精确数字引入 pcre2 时再测）。
