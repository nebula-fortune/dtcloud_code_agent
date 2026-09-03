# 工具能力升级排期（Batch 3）

> 建立日期：2026-09-03
> 背景：ROADMAP「P0 工具能力短板」清单与产品优化计划 Phase 1-4 已全部完成
> （B2-B5 排期见 tech_debt_batch2_schedule.md，PR #38-#53）。本轮针对仍真实
> 存在的工具能力短板——**codegraph 的符号精度**与**结构化搜索缺失**。
> 每项独立分支 + PR，改动集中在 tool-codegraph，不动核心协议。

## 排期总览

| 阶段 | 主题 | 预估 | 风险 | 门禁 |
|---|---|---|---|---|
| C1 | codegraph tree-sitter 化（符号精度） | 1 周 | 中（行为变化） | quality:full |
| C2 | `ast_search` 工具（ast-grep 式 pattern 搜索） | 3-4 天 | 低（纯新增只读工具） | quality:quick |
| C3 | lsp_query 补 documentSymbol + diagnostic | 2-3 天 | 低（新增查询类型） | quality:quick |

## C1：codegraph tree-sitter 化（2026-09-04 ~ 09-10）——✅ 已于 2026-09-03 完成（PR #55）

**现状与问题**：`list_symbols` / `read_symbol` / `find_references` /
`trace_callers` / `trace_callees` / `trace_chain` / `blast_radius` 全部是
regex/文本匹配（ROADMAP「文档债纠正」已承认；README/CHANGELOG 曾误称
tree-sitter）。tree-sitter + 5 语言 grammar（Rust/Python/JS/TS/Go）**已在
依赖里**（repo_map 是唯一使用点）。regex 符号提取在注释、字符串字面量、
同名 shadowing 下误报/漏报，直接拉低 find_references 与 blast_radius 的
影响面分析精度——这是 codegraph 12 工具链的精度地基。

- [ ] 抽 `ast.rs` 共享层：grammar 注册、语言检测、符号提取
      （def 节点类型 → name/kind/span/range 映射表）
- [ ] `list_symbols` / `read_symbol` 切 AST 后端；无 grammar 的语言
      回落 regex（保持工具对任意语言可用）
- [ ] `find_references`：AST 精确 def 定位 + 标识符 token 级引用匹配
      （替换现在的"行内包含即引用"）
- [ ] `trace_callers` / `trace_callees` / `trace_chain` / `blast_radius`
      换用新的精确引用图
- [ ] **清文档债**：README/CHANGELOG 的 tree-sitter 文案按实际状态重写
      （ROADMAP:287 留的"随后续档期统一修正"在本轮兑现）
- [ ] 验收：对样例仓库（本仓自身）符号提取与引用图与 regex 版对比
      快照测试；精度回归用例（注释/字符串中的假符号、同名 shadow）；
      workspace 全测过 + 新增 AST 层单测 ≥ 20

## C2：`ast_search` 工具（2026-09-11 ~ 09-15）——✅ 已于 2026-09-03 完成（PR #56，附 TaskWatcher Windows 根因修复）

**背景**：P0 待办 `ast_grep` 当年以 repo_map 替代结项（看结构 vs 按
pattern 搜代码是两件事），"按结构 pattern 搜代码"至今空缺——模型想找
"所有调用 `.unwrap()` 的语句"或"所有 impl 块里的 pub fn"只能靠 grep 拼正则。

- [ ] tree-sitter query 语法（S-expression pattern，`(`_$` capture、
      `$$$` 多节点通配）→ 命中列表（file/line/snippet/capture 名）
- [ ] 复用 C1 的 grammar 注册；限制返回条数 + token 预算截断
      （复用 truncate 常量）
- [ ] 只读工具，注册 `all_builtins`；schema 描述含 3 个 few-shot 示例
- [ ] 验收：Rust/Python 各 ≥ 5 个 pattern 用例（含通配）；空结果语义清晰

## C3：lsp_query 补 documentSymbol + diagnostic（2026-09-16 ~ 09-18）——✅ 已于 2026-09-03 完成（PR #57；documentSymbol 核对后确认本已实现）

**背景**：lsp_query 现有 definition/hover/references/callHierarchy。
ROADMAP 称"含 diagnostic"**与实现不符**（`crates/lsp` 只被动收
publishDiagnostics，无主动查询）。agent 编辑后想知道 rust-analyzer/
tsserver 的真实报错，现在只能靠 bash 跑 cargo check。

- [ ] `documentSymbol`：按文件拉符号大纲（与 C1 AST 互补——LSP 有
      语言服务器时的权威来源）
- [ ] `diagnostic`：文件级诊断拉取（无 pull 支持的服务器缓存
      publishDiagnostics 最近一拨并标注来源）
- [ ] 修正 ROADMAP:~280 的失实文案
- [ ] 验收：对 rust-analyzer 会话的集成冒烟（ignored 测试，手动跑）

## 明确不做（本轮）

- **Remote Workspace 档C**（~40-60h）：公网中继多 environment 注册是
  Codex 云服务需求，与 ROADMAP「剩余候选」结论一致，开做前需单独评审。
- **双 agent 热切换 / agent 即配置文件**（OpenCode 生态向，各 ~6-12h）：
  等真实使用反馈。
- **MultiAgentMode**（P3）：多代理协作原语，等单 agent 能力天花板显现
  再评估。
