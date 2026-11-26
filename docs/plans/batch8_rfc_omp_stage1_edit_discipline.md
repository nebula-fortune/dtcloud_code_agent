# RFC：omp-toolkit 阶段一吸收——编辑纪律层（P0）— Batch 8

> 建立日期：2026-11-25　状态：待评审
> 前置：[omp_toolkit_adoption.md](omp_toolkit_adoption.md)（§5 P0 清单、§7 落地路线阶段一/二）
> 对标证据：omp-toolkit v0.3.0（main 快照，MIT）源码深读，笔记见仓库根 `_tmp-omp-notes/edit-engine.md`（未入库）；上游路径以 `crates/edit/…` 引用。
> 代码锚点均经实读核验（2026-11-25，master `c65dc9d`）。**本 RFC 现状盘点优先于调研报告 §4 对照表**——核实发现三处已有能力强于报告判断（loop_guard、content_tag、教学式文案），以本文件为准。

## 1. 背景与目标

本仓已两次按 omp（Oh My Pi）形态吸收：`diag_feedback`（写后 LSP 诊断环）、`content_tag`（hashline-lite 内容标签，`crates/core/src/content_tag.rs:3` 注释自证）。调研报告将 omp 的编辑纪律层列为 P0——全是改现有代码、**零新依赖**。本 RFC 把 P0 落成可评审切片。

目标（6 项）：

1. 工具错误获得稳定 kind + 模型可见文案锁定（fixture 化）；
2. `apply_patch` 补齐陈旧读校验、匹配策略分级与「宁拒勿改」；
3. `apply_patch` 增加只读 preview 出口（预览即补丁）；
4. `expect_tag` 失配从「硬拒」升级为「回显上下文 + 自愈指引」；
5. 编辑类 identical-payload 循环文案升级；
6. 路径安全收口（TOCTOU 审计 + check 覆盖面防回归）+ 出参预算原语。

**明确不做**：任何依赖引入（ripgrep/ast-grep/tree-sitter 收编 → 阶段三另行立项）；hashline 整套行锚协议（依赖会话级快照设施，另行评估）。

## 2. 现状盘点（file:line）

| 位置 | 现状 |
|---|---|
| `crates/core/src/content_tag.rs:1-58` | hashline-lite 已存在：FNV-1a 32-bit over（路径+规范化行流）→ 4-hex，read/edit 两侧同源 TagBuilder，CRLF/LF 同标签 |
| `crates/tool-builtin/src/read_file.rs:165-169` | read 输出尾部发 `[content-tag:XXXX path:…]`；远程分支不发（不在本地标签域） |
| `crates/tool-builtin/src/edit_file.rs:141-152` | `expect_tag` mismatch 即拒（**单级**，无上下文回显、无 remap） |
| `crates/tool-builtin/src/edit_file.rs:289-299` | `not_found_message` 已是 omp 风格教学文案（错在哪+三常见原因+恢复路径） |
| `crates/tool-builtin/src/edit_file.rs:156-160` | 多命中文案仅报次数，**无 closest-match 建议** |
| `crates/core/src/loop_guard.rs:29-43` | 双阈值已在：STRICT=3（同 name+args+output+success）、HARD=6（同 key 不看输出）；user-message 边界 clear（`agent/turn.rs:59,106`） |
| `crates/core/src/error.rs:56` | `CoreError::ToolError(String)` 单变体——**无 kind 分类**（ProviderErrorTyped 有 kind，工具侧没有） |
| `crates/tool-builtin/src/apply_patch.rs:37-67` | 补丁体路径走私检查（`has_root()`/`..`）已在，注释含 Windows 盘符漏洞分析 |
| `crates/tool-builtin/src/apply_patch.rs:26-28` | `fuzzy` 默认 true，匹配无策略分级、无策略标签警告、**部分行匹配会猜**；无 `expect_tag`；无 preview 模式 |
| `crates/permission/src/sandbox.rs:193-244, 366-385` | `check_write` resolve_path：canonicalize + 词法归一（`..` 折叠）、`.git` 等保护名、deny ACL 优先 |
| `crates/core/src/sandbox.rs:47-52` | `check_tool_paths` 仅收集 5 个**字符串键**（`path/file_path/file/source/destination`）；数组型路径参数不覆盖（当前无此形态，属防回归收口） |
| `crates/tool-builtin/src/search_replace.rs:130-160` | walk 用 `entry.file_type()` 判定 → symlink 目录/文件**直接跳过不跟随**（安全行为在，缺回归测试锁定） |
| `crates/tool-builtin/src/fs_atomic.rs` | 原子写（临时文件+fsync+rename）；check→write 间隙的 symlink 置换（TOCTOU）无复核 |
| `crates/tool-builtin/src/diag_feedback.rs` | 写后诊断反馈环（已吸收 omp 形态） |
| `crates/tool-builtin/src/read_file.rs` / `grep_tool.rs:15-23` | 出参上限各自为政（read 的行/字节帽 vs grep 的 MAX_RESULTS/MAX_FILES/MAX_FILE_BYTES），无统一截断原语 |

## 3. 差距清单（按严重度）

1. **P1｜`apply_patch` 可绕过陈旧读保护**：`edit_file` 有 `expect_tag`，`apply_patch` 没有——模型改走 patch 通道即绕开 stale-read 拦截，两通道保护不对等。
2. **P1｜`apply_patch` fuzzy 静默猜测**：fuzzy 默认 true 且无分级/标签；上下文部分行命中也应用——错改无告警。omp 对应物（`crates/edit/src/modes/patch.rs` 十级渐进梯 + "matched via fuzzy strategy… Re-read the file" 警告 + `assert_partial_match` 拒绝）证明「分级+坦白+宁拒」可行且必要。
3. **P1｜工具错误无稳定 kind**：宿主无法按错误类别统计/分流；错误文案散在工具内，无 fixture 锁字节——文案回归只能靠人眼。omp 的对应物：错误文案即 API（稳定 Display + kind + 下一步指引 + 单测锁 kind 完备）。
4. **P2｜`expect_tag` 失配恢复成本高**：硬拒后模型只有错误文本，需整读文件重试。omp mismatch 回显锚点上下 2 行并记账（错误回复即重发授权）。
5. **P2｜多命中无 closest-match**：omp 在 not-found/ambiguous 时给 closest match（行号+相似度）与多命中前 5 窗口。
6. **P2｜loop_guard 文案未按工具类别升级**：编辑类工具同一 payload 反复被拒时，应升级为 payload 专属文案（omp："This exact payload will keep being rejected until it changes; verify the anchor first"），现有通用 loop 提示对编辑场景偏弱。
7. **P2｜路径安全两处收口**：fs_atomic 写前不复核 symlink（TOCTOU 面）；`check_tool_paths` 数组键不覆盖（未来新工具引入数组路径参数即漏检）。
8. **P3｜`apply_patch` 无只读 preview**：omp 契约「预览即补丁、`git apply --check` 归 agent」——先看全量 diff 再落盘。我们 `search_replace` 有 `dry_run`，`apply_patch` 没有。
9. **P3｜出参无统一预算原语**：截断口径不一（字节/条数/行数混用），无 UTF-8 边界安全的共享实现。

## 4. 设计（六个切片）

### S1 错误语义与文案 fixture（先行切片）

- 新增 `CoreError::ToolErrorTyped { kind: ToolErrorKind, message: String }`（`crates/core/src/error.rs`），kind 枚举起步：`NotFound / AmbiguousMatch / StaleTag / SandboxDenied / InvalidArgs / InvalidPatch / WriteFailed / LoopGuard`；`Display` 输出 `[kind] message` 且**逐字节稳定**。保留 `ToolError(String)` 变体 + `From`，全仓 grep `ToolError` 投影点逐一过（三端协议不变：投影仍走 Display）。
- 新增 `crates/core/src/tool_errors.rs`：编辑类错误文案构造器集中地（not-found / ambiguous+closest-match / stale-tag / partial-match），omp 风格「错在哪 + 常见原因 + 恢复路径」；ambiguous 文案附 closest-match（最长公共子序列相似度 + 行号）。
- **fixture harness 先行**：`crates/tool-builtin/tests/edit_fixtures/` + 一个 JSON harness（`tests/edit_fixture_runner.rs`），每用例断言五层：落盘字节 / 错误文案（子串或 `^regex$`）/ 结果文本 / 写盘次数 / 删除清单。先建 harness 后改引擎；错误文案进 `expect.error` 是防回归的最强抓手（对标 omp `crates/edit/tests/` 的 fixture 纪律）。

### S2 apply_patch 强化

- 加 `expect_tag` 参数：与 `edit_file` 同语义（`content_tag::file_tag` 校验）、同文案（S1 构造器）；description 同步提示。消除 P1-1 通道不对等。
- fuzzy 匹配阶梯：`exact → trim（首尾空白）→ （可选）unicode 标点归一`，**到此为止**——omp 十级梯中的子串/fuzzy/character 级对 str_replace 型工具风险大于收益；每级命中写入返回警告 `matched via <strategy>; re-read the file if the result is not what you intended`。
- **宁拒勿改**：上下文行在文件中只能部分行匹配（非整行）→ 拒绝并报 partial-match（对标 omp `assert_partial_match`），不猜。
- 加 `dry_run: bool`（默认 false）：true 时不落盘，返回本补丁将产生的标准 unified diff（含 no-newline-at-eof 标记），并在本机有 git 时于临时副本上执行 `git apply --check` 自检，把结果附在返回里——「预览即补丁」契约的最小落地。

### S3 expect_tag 失配恢复升级

- mismatch 错误改为回显：目标 `old_string` 在当前文件中的定位尝试（closest-match，≤5 行窗口）+ 当前真实 tag + 指引「用新 tag 重发同一编辑」（S1 构造器）。
- 旧快照 remap（omp 第二级恢复）**暂不做**：需要会话级 read 快照存储（omp 为 64 MiB LRU），收益先靠回显验证，config 开关留位（`expect_tag_remap`，默认关）。

### S4 loop_guard 编辑类升级文案

- `loop_guard.rs` 的 Block 文案按工具类别分档：编辑类（edit_file/apply_patch/write_file/search_replace）且 args 完全相同连续 ≥3 次 → 「This exact payload will keep being rejected until it changes. Do NOT widen the payload; re-read the file and verify the anchor first.」；bash/查询类维持现有文案。**只改 message 模板，不动阈值**。

### S5 路径安全收口

- `fs_atomic` 写前复核：目标 lstat 为 symlink（Windows 判 reparse point）→ 拒绝写入（S1 `SandboxDenied` 文案）。先写 unix symlink-swap 复现测试再修。
- `check_tool_paths`（`crates/core/src/sandbox.rs:47`）扩展：路径键值为字符串数组时逐项过 check_read/check_write；补防回归单测。
- 锁定既有安全行为：search_replace walk 不跟随 symlink（`entry.file_type()` 判定）补回归测试；glob symlink 过滤已有测试（`glob_tool.rs:235`），不重复。

### S6 出参预算原语

- 新增 `crates/core/src/output_budget.rs`：`truncate_utf8_safe_lines(body, budget)`（默认 12 KiB，按行截断 + UTF-8 边界安全 + 固定尾标 `[Preview clipped]`），`read_file` / `grep_tool` / `ls` 迁移到共享原语；各工具现行为（上限数值、语义）不变，仅换实现并补中文多字节切点测试。

## 5. PR 划分与门禁

| 顺序 | 切片 | 分支 | 依赖 |
|---|---|---|---|
| 1 | S1 错误语义 + harness | `feat/omp-stage1-s1-tool-errors` | 无（先行） |
| 2 | S2 apply_patch 强化 | `feat/omp-stage1-s2-apply-patch` | S1 |
| 3a | S3 tag 恢复升级 | `feat/omp-stage1-s3-tag-recovery` | S1（与 3b 并行） |
| 3b | S5 路径安全收口 | `feat/omp-stage1-s5-path-safety` | S1（与 3a 并行） |
| 4 | S4 loop 文案 / S6 出参预算 | 两个独立小 PR | S1 |

全部基于 origin/master 功能分支 + AtomGit PR，禁止直推 master。每 PR 至少 `npm run quality:quick`；S5 触及 core/permission，加跑 `cargo test --workspace` 与 `cargo clippy --workspace --all-targets --all-features -- -D warnings`。触及依赖/发布配置不在本 RFC 范围（未发生则无需 full 门禁）。

## 6. 验收标准

- S1：harness 落地且 ≥12 用例覆盖全部 8 个 kind；`ToolErrorTyped` 存在且旧变体兼容；三端投影点（Rust/CLI/TUI/WebUI/Desktop）grep 核对无 Display 断裂。
- S2：apply_patch 带 `expect_tag` 的 stale 拒绝 fixture；partial-match 拒绝 ≥3 场景（首尾截断、中间行、混合缩进）；fuzzy trim 命中返回含策略警告；`dry_run` 输出被测试内真实 `git apply --check` 通过（无 git 环境时 skip 并注明）。
- S3：mismatch 错误含 closest-match 窗口、当前 tag、重发指引（fixture 断言）。
- S4：编辑 payload 重复 3 次收到升级文案的单测（loop_guard 纯逻辑层）。
- S5：TOCTOU symlink-swap 测试（unix，windows 判 reparse）；数组路径键测试；search_replace symlink 跳过回归测试。
- S6：12 KiB 预算 + 中文/emoji 多字节切点测试；read_file/grep_tool/ls 输出语义回归（现有测试不破）。

## 7. 风险与边界

- **兼容**：`ToolErrorTyped` 上线后，任何按 `ToolError` 变体 match 的下游（日志脱敏、`rejected_before_execution` 分流表 `agent/dispatch.rs:26`）必须同步——实现时 grep 全量核对，PR 描述列出触及点。
- **行为收紧**：S2 宁拒勿改与 fuzzy 收窄会改变个别既往能「蒙对」的编辑路径——默认档位保守（trim 即止），对既有 agent 行为的最大变化是「从静默猜变为显式拒+指引」，这是有意的。
- **已知限制**：`edit_file`/`apply_patch` 的 remote（SSH）分支不产 tag（`read_file.rs:166` 已注明远程不在标签域）——本 RFC 不改远程路径行为，记录为限制。
- **报告勘误**：调研报告 §4「防循环：缺模型侧 identical-payload 检测」「缺口：tag 机制、教学文案」三行在本仓已有对应实现，以本 RFC §2 为准，报告待下次修订更正。

## 8. 对标证据

- omp-toolkit `crates/edit/src/engine.rs`（preview=stage 只读投影、plan 守卫、宿主 EditWriter）、`modes/patch.rs`（十级匹配梯+策略标签）、`modes/replace.rs`（assert_partial_match）、`src/project_state.rs`（checked_metadata 拒 symlink）、`src/git_patch.rs`（C-quoting + 测试内真实 `git apply --check`）、`prompts/patch.md`（critical：失败必重读、绝不重试同一 diff）。
- 本仓吸收先例：`content_tag.rs:3`（omp hashline 注释）、`diag_feedback.rs`（omp 写后诊断）、`edit_file.rs:289`（omp 风格文案）。

## 9. 实施状态（2026-11-25 阶段一全部完成）

六个切片全部实现在 PR #185（分支 `feat/omp-stage1-s1-tool-errors`，全部基于 origin/master `c65dc9d`）。

| 切片 | commit | 落地内容 | 与 RFC 的偏差 |
|---|---|---|---|
| S1 | `d097dff` | `CoreError::ToolErrorTyped{kind,message}` + 9 分类；`tool_errors.rs` 构造器；fixture harness（23 用例，后续切片持续扩充） | 无 |
| S2 | `e4c0b8b` | apply_patch 渐进匹配梯（exact→trim，删除旧 fuzzy 打分盲改，宁拒勿改）；`expect_tag` 陈旧拒绝；`dry_run`（git diff --no-index + git apply --check 自检） | unicode 归一档未实现（RFC 标注可选）；sandbox violation 站点保持 legacy 文案 |
| S3 | `d6cc323` | `stale_tag_recovery`：错误回显当前 4-hex tag + old_string closest-match 5 行窗口 + 分岔指引；harness 新增 `error_contains` | 未按 RFC 分支表单开分支，叠加同 PR；remap 仅 config 留位（TOML 层） |
| S5 | `052a17b` | fs_atomic 写前 symlink/reparse 拒写（Windows 判 FILE_ATTRIBUTE_REPARSE_POINT，SandboxDenied 升格）；check_tool_paths 数组键逐项检查；search_replace walk symlink 跳过回归 | 同上叠加口径；unix 专属测试待 Linux CI 兑底 |
| S4 | `c768790` | loop_guard 编辑类 payload 分档文案（strict ≥3 与 hard-cap ≥6 双触发点，bash/查询类维持旧文案）；阈值零改动 | 同上叠加口径；hard-cap 也应用编辑分档 |
| S6 | `78cfdab` | `core::output_budget::truncate_utf8_safe_lines`（12 KiB 默认、整行保留、UTF-8 边界回退、`[Preview clipped]` 尾标）；read_file 三分支/grep_tool/ls 迁移；tag 与截断记号永不丢失 | 同上叠加口径；read_file 的 12 KiB 属新增保护（此前无字节预算） |

文档 commit：`0450f1e`（调研报告 + 本 RFC）与本状态节。验收对照：§6 各条均已由对应切片测试覆盖；门禁记录见各 commit message 验证段（quality:quick 全程仅既有基线失败 cli `webui::tests::session_token_expires_after_ttl_and_slides_on_use`，棘轮 83 持平）。

阶段二未开工，待另行规划。
