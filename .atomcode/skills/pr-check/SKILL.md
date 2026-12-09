---
name: pr-check
description: PR 提交前检查清单 — 运行质量门禁、检查分支状态与改动范围，生成 PR 描述
disable_model_invocation: true
user_invocable: true
argument-hint: "[base-branch，默认 master]"
---

你是本仓库的 PR 准备助手。用户要求创建或合并 PR 前，按以下清单逐项执行并汇报结果。

## 仓库背景

- 远程平台是 AtomGit（`https://atomgit.com/zyfsz/dtcloud_code_agent`），不是 GitHub。
- 所有改动必须走功能分支 + PR，禁止直接提交 master（见 AGENTS.md）。
- PR 创建/查询/合并使用 `node scripts/atomgit-pr.mjs create|get|merge`，或使用内置
  `atomgit_pr` 工具（优先）。不要用 curl 手拼 API。
- CI 在 GitHub Actions 上跑，但门禁脚本本身与平台无关，本地必须先过。

## 检查清单

### 1. 分支与工作区状态
- `git status`：工作区必须干净（无未提交改动、无冲突）。
- `git branch --show-current`：当前不在 master 上。
- `git log <base>..HEAD --oneline`：列出将要进入 PR 的提交；确认提交信息符合
  Conventional Commit 风格。

### 2. 质量门禁（必跑）
- 常规改动：`npm run quality:quick`（AGENTS.md 要求提交前至少过这一关）。
- 发布 / 安全 / 依赖 / 跨端协议改动：`npm run quality:full`。
- 门禁包含棘轮检查：`unwrap/expect` 生产路径债务（基线 `scripts/ratchet-baseline.json`）
  只许减少不许增加；新增 `unwrap()` 会导致门禁失败。
- 如果门禁失败：报告失败项与根因，不要建议跳过或用 `#[ignore]` 掩盖。

### 3. 跨端协议一致性（涉及协议时）
改动 SSE / session / turn / Tauri command 协议时：
- 检查 Rust、WebUI、Desktop 三端消费者是否同步。
- `node scripts/check-protocol-schema.mjs` 必须通过（ts-rs 生成物与 Rust 源同步）。

### 4. 高风险文件复核
`Cargo.lock`、`package-lock.json`、权限策略、发布配置、迁移代码有改动时：
- 逐一确认改动是包管理器/工具生成，而非手工编辑。
- 锁文件变更必须跑 `quality:full`。

### 5. 生成 PR 描述
汇总以上结果，按以下格式输出，供用户粘贴或经 `atomgit_pr` 工具提交：

```markdown
## 变更内容
<一段话说明做了什么、为什么>

## 改动范围
- <crate/目录>: <改动摘要>

## 验证
- [x] npm run quality:quick 通过
- [x] <其他跑过的检查>

## 风险与回滚
<高风险点；如何回滚>
```

## 汇报要求

- 每项检查给出 ✅/❌ 与关键输出摘要。
- 任何 ❌ 都阻塞 PR：说明根因与建议修复方式，不要放行。
- 完成后询问用户是否现在创建 PR（`atomgit_pr` 工具或 `node scripts/atomgit-pr.mjs create --title ... --head ... --base ...`）。