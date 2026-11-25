# RFC（草案）：omp 借鉴阶段二——P0 残留收口与兼容性对拍矩阵

> 状态：**草案，待评审**。承接 `docs/plans/omp_toolkit_adoption.md` §7 落地顺序：
> 阶段一（P0 纪律层）已由 batch8 RFC 六切片完成（PR #185，见其 §9 实施状态）。
> 本 RFC 定义阶段二。阶段三（P1 依赖收编）另行立项，不在本文件范围。

## 1. 目标

1. **兼容性证据化**：把「apply_patch 引擎与真实 git 的行为一致性」从直觉变成
   fixture 驱动的对拍矩阵（真实 `git apply` 对拍，不止 `--check`）。
2. **跨语言场景锁定**：BOM / CRLF / emoji / 中文文件名 / 无尾换行等场景在
   edit_file 与 apply_patch 的行为用 fixture 逐字锁定（现状已核对：全仓无 BOM
   专门处理，行为即「BOM 属于正文」——先锁现状，再谈要不要改）。
3. **expect_tag 第一级恢复（P0-7 残留）**：模型把 A 文件的 tag 传给 B 文件的
   编辑时，错误应指出「这个 tag 属于文件 X」——轻量 read-tag registry，
   不做旧快照 remap（S3 已留位）。
4. **决策记录**：apply 落盘路径不强制前置 `git apply --check`，理由成文。

## 2. 现状核对（避免草案与代码脱节的勘误）

- **P0-5「路径安全原语收敛」实际已达标**：`permission/src/sandbox.rs` 已实现
  canonicalize-or-lexical 归一 + `starts_with(root/allow/forbid)` 包含校验
  （resolve_path、strip_verbatim、allow/forbid/read-only 三张表全部过归一），
  收敛点唯一。报告 §5 P0-5 描述滞后于代码，**阶段二不再立项**，仅补
  「不许再散落实现」的守护说明。
- **BOM 无处理**：tool-builtin 全域无 `\u{FEFF}` 处理；`read_to_string` 保留
  BOM 字符，edit_file 匹配文件首行时 old_string 必须含 BOM 才能命中。
- **`git apply`（真实应用）从未对拍**：S2 的 dry_run 只做了 `git apply --check`；
  引擎实际应用结果与 git 的字节级一致性无证据。

## 3. 切片

### T1 引擎↔git apply 对拍矩阵（纯测试）

- 新增 `crates/tool-builtin/tests/git_apply_parity.rs`：复用 `edit_fixtures/`
  的 apply_patch 用例 + 新增边界用例（无尾换行、CRLF、中文文件名、连续多次
  hunk），在临时目录跑真实 `git apply`（非 `--check`），断言三方一致：
  引擎结果 == git apply 结果 == fixture 期望字节。
- 语义差异显式记录：引擎 trim 档（fuzzy=true 容忍首尾空白）git 不容——对拍
  用例按 fuzzy=false 语义对拍；trim 档用「引擎成功 + git 拒绝」用例单独锁定
  并注明理由（宁拒勿改是引擎层增值，不是与 git 的分歧错误）。
- 无 git 环境自动跳过（与 S2 dry_run 同语义，注明 skip）。
- **验收**：≥8 组对拍（4 组一致 + 2 组 trim 语义差 + 2 组中文文件名）；
  `cargo test -p dtcloud-code-tool-builtin` 全绿。
- **实施补充（实证发现，2026-11-26）**：本机 git 2.54.0.windows.1 对
  「不在文件 EOF 处、以 + 行结尾的 hunk」一律拒绝（`patch does not apply`，
  GNU patch 2.7.6 与本引擎均可正常应用；配置无关，含全空配置）。对拍用例
  因此采用真实世界主流形态（hunk 以 context 结尾或延伸到文件 EOF）并记录
  该异常；引擎在此形态下行为正确。已用 `--unidiff-zero`、全空配置、GNU
  patch 交叉验证排除环境因素。

### T2 跨语言场景 fixture（纯测试）

- `edit_fixtures/` 新增跨语言用例：BOM 文件、CRLF 文件（edit_file 匹配/写回
  保持 CRLF）、emoji 内容行、中文文件名、无尾换行追加。
- **实施修正（实证发现，2026-11-26，推翻本节原前提）**：edit_file 是
  **子串匹配**，`"alpha"` 命中 `\uFEFFalpha` 内部且 BOM 原样保留——BOM
  不阻塞 edit_file，原「not_found 增补 BOM 提示」不实现（前提证伪，
  not_found 回原样）。真正受影响的是 apply_patch 的**行级精确匹配**：
  BOM 文件首行 hunk 被宁拒勿改拒绝（fixture `32_ap_bom_first_line_rejected`
  锁定）；BOM 的「属于正文」语义由 fixture 25/26 双向锁定（不带 BOM 的
  old_string 穿透替换且 BOM 保留；带 BOM 的 old_string 显式替换）。
- **验收**：≥6 个新 fixture 全过；BOM 行为有明确锁定（含「这是现状而非设计
  终态」的注释）。

### T3 read-tag registry + expect_tag other-file 检测（core + tool-builtin 小改）

- core 新增 `read_tag_registry`：进程级有界 LRU（path → 最新 tag），`read_file`
  输出尾部算 tag 时登记；容量 256，键为 path（多会话并发下 tag 按 path 唯一，
  天然无冲突；会话清屏语义由既有 turn 边界承担，registry 不跨会话失效——
  记录该取舍）。
- edit_file / apply_patch 的 stale_tag_recovery 路径：传来的 expect_tag 在
  registry 中命中**另一个** path → 错误文案升级「this tag belongs to `<path>`
  (read it most recently); re-read `<目标文件>` first」。
- **验收**：单测（登记/命中/驱逐）；fixture：读 A 编辑 B（带 A 的 tag）→
  错误含 A 路径；正常 stale（同文件旧 tag）文案不变（既有 24 号 fixture 不破）。
- **实施记录（2026-11-26）**：已落地——`crates/core/src/read_tag_registry.rs`
  （OnceLock+Mutex 惰性初始化，3 单测；`Mutex::new` 虽为 const 但
  `HashMap::new` 不是，静态构造改 OnceLock）；read_file 在 `tag_builder.finish()`
  后登记；归属提示作为独立行追加在 stale_tag_recovery 的「Current file tag」
  之后（文案 `Ownership hint: tag [content-tag:...] belongs to <owner> — ...`），
  同路径命中/未登记/解析失败均不追加（既有 24 号 fixture 的 contains 断言
  不受末尾追加影响，实测不破）。端到端集成测试
  `crates/tool-builtin/tests/read_tag_ownership.rs`（读 A 改 B → 归属提示；
  同文件新 tag → 正常）。已知事实：read_file 尾标本身已携带 path
  （`[content-tag:XXXX path:...]`），registry 的价值在**服务端真值**——
  模型仍会拿错 tag，归属提示在引擎侧给出权威指认。

### T4 决策记录（纯文档）

- 在 apply_patch 模块注释与本文档记录：落盘路径**不**前置 `git apply --check`。
  理由：引擎含 trim 档，git 拒 ≠ 引擎错；dry_run 已提供「预览 + --check 自检」
  出口，由模型按需调用；强制前置会拖慢每次落盘并引入 git 可用性依赖。
- **验收**：注释成文；无代码行为变化。
- **实施记录（2026-11-26）**：决策注释已落在 apply_patch.rs 落盘点
  （`atomic_write` 调用处），含 T1 对拍矩阵的交叉引用；无代码行为变化。

## 4. 非目标

- 旧快照 remap（S3 已留位 `[agent].expect_tag_remap`，需要会话级快照存储，
  待 read-tag registry 跑一段时间验证收益后再评估）。
- unicode 归一匹配档（batch8 已标可选，维持不做）。
- P1 全部（ripgrep 系收编、tree-sitter 上收、ast-grep AST 编辑、service_ready、
  ranked_find）——属报告阶段三：动根 `Cargo.toml`（高风险文件）走
  `quality:full`，立项前需实测编译成本（报告 §8 待证项）。

## 5. PR 与门禁

| 顺序 | 切片 | 门禁 |
|---|---|---|
| 1 | T1 + T2（纯测试，一个 PR） | `quality:quick` |
| 2 | T3 + T4（一个小 PR） | `quality:quick` |

全部无新依赖；分支基于 origin/master 新开（阶段二不再叠加进 PR #185），
命名建议 `feat/omp-stage2-t1-t2-compat-matrix`、`feat/omp-stage2-t3-tag-registry`。

## 6. 风险与待证项

- T1 依赖 CI 与本机都有 git（当前两者皆真；无 git 环境 skip 已内建）。
- T3 进程级 registry 在「同进程多会话」下的语义：tag 按 path 键控无冲突，
  但 A 会话读、B 会话编辑时 B 也能享受归属提示——属增益非泄漏（tag 本就
  会随 read 输出暴露给模型）。
- BOM 锁定现状后若未来改语义（如 read_file 剥 BOM），fixture 会拦截——
  这正是 T2 的目的。
