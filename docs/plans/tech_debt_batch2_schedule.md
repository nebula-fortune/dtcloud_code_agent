# 技术债批次排期（Batch 2+）

> 建立日期：2026-09-01
> 背景：Batch 1（PR #38）已解决 SSRF 共享、async 阻塞调用、`[verify]` TOML、
> `/skill` 可取消。本文档对剩余大项排期；每项独立分支 + PR，单项可独立回滚。

## 排期总览

| 阶段 | 主题 | 预估 | 风险等级 | 门禁 |
|---|---|---|---|---|
| B2 | 跨端能力对齐（checkpoint / watch / turn 恢复） | 1.5 周 | 高（跨端协议） | quality:full |
| B3 | e2e 覆盖补齐 | 1 周 | 中 | quality:full |
| B4 | 巨型文件拆分 | 1 周 | 中（纯重构） | quality:quick |
| B5 | 环境与测试卫生 | 0.5 周 | 低 | quality:quick |

原则：B2 涉及 SSE/session/turn 协议，按 AGENTS.md 约定同步检查 Rust、WebUI、
Desktop 三端消费者并补协议测试；B4 纯结构重构不改行为，放在 B2 之后避免冲突。

---

## B2：跨端能力对齐（2026-09-02 ~ 09-12）——✅ 已于 2026-09-02 提前完成

> B2-1 = PR #40（serve turn 恢复）；B2-2 = PR #41（/checkpoint）；
> B2-3 = PR #42（/watch 服务化）。原排期分三个 PR，实际各一个。

目标：CLI 专属的三项能力在 serve/WebUI/Desktop 可用。分三个独立 PR。

### B2-1 serve 侧 pending_turn 提示 + 恢复接口
- 范围：serve 读 session `pending_turn`，新会话/重连时在 SSE 流里下发
  `turn_pending` 事件；新增 `POST /api/session/:id/resume`。
- 三端：Rust（serve.rs + session_manager）、WebUI（useChatCore 处理事件与
  恢复按钮）、Desktop（Tauri command 透传）。
- 验收：中断进程后 WebUI 重连能看到"有未完成 turn"提示并可一键续跑；
  协议测试覆盖事件与接口。

### B2-2 /checkpoint 能力下沉 serve
- 范围：checkpoint 核心已在 core（git tag + 元数据），serve 暴露
  `POST /api/checkpoint` / `GET /api/checkpoint/list` / `POST /api/checkpoint/:tag/rollback`；
  slash_catalog 注册 `checkpoint`（各端只展示可用命令）。
- 验收：WebUI 可创建/列出/回滚 checkpoint；回滚走既有 permission gate。

### B2-3 /watch 能力下沉 serve
- 范围：watch 循环已在 CLI（Aider watch-mode），抽出为 core 服务
  （文件监听 + 触发 turn），serve 以 `POST /api/watch` 启停；
  WatchConfig 复用 `[verify]` 同款 TOML 映射模式。
- 验收：WebUI 开启 watch 后文件保存触发一轮 agent turn；可停止；
  CancellationToken 全程可取消。

## B3：e2e 覆盖补齐（2026-09-15 ~ 09-19）

优先级排序（只补主链路，不追求面板全覆盖）：
1. **审批弹窗（Untrusted/询问模式）**：工具触发审批 → 允许/拒绝 → agent 继续。
   理由：权限是安全主轴，回归代价最高。
2. **SSE 断线重连**：kill serve → WebUI 自动重连 → 会话状态不丢（依赖 B2-1）。
3. **Git 提交/diff 流**（desktop）：GitPanel 提交 → DiffPanel 查看变更。
4. **FileExplorer 右键操作**（desktop）：新建/重命名/删除（走回收站确认弹窗）。

每条一个独立 spec；视觉回归基线仅在新增截图时生成。

## B4：巨型文件拆分（2026-09-22 ~ 09-26）——✅ 已于 2026-09-02 全部完成（PR #45/#47）

> B4-1 session_store 三模块、B4-2 provider_fallback 类型下沉（PR #45）；
> B4-3 capabilities 数据模型下沉 capabilities/types.rs（PR #47），
> probe/log 边界维持现状（进一步划界收益低于接口 churn 成本）。

纯行为保持重构，按依赖顺序：
- `session_store/mod.rs`（980 行）→ 拆 `schema.rs` / `persistence.rs` / `query.rs`。
- `provider_fallback.rs`（1111 行）→ 拆状态机 / 策略选择 / IO 执行三层。
- `capabilities.rs` + `capability_probe.rs` + `capability_log.rs`：职责再划界
  （数据模型 / 探测 / 日志），公共类型下沉到 `capabilities/types.rs`。

验收：`cargo test --workspace` 行为不变、公开 API 不变（无下游 break）、
clippy 零 warning。单独 PR per 文件，review 负担可控。

## B5：环境与测试卫生（2026-09-29 ~ 09-30）——✅ 已于 2026-09-02 完成（PR #46）

> 含一处产品级修复：apply_patch 的绝对路径检查在 Windows 用 has_root()
> （原 is_absolute() 对无盘符的 /etc/passwd 不成立，属走私漏洞）。

- tool-builtin bash 测试 Windows 失败（`/tmp` unix 路径假设，
  `bash_workdir_runs_command_in_given_dir` 等 5 个）：temp dir 改用
  `std::env::temp_dir()`，断言改平台无关（`pwd` 输出比较用 canonicalize）。
- CI 强制 `no-console` / `@typescript-eslint/no-explicit-any` 为 error
  （现状靠约定，前端本就零命中，开规则无迁移成本）。
- i18n 增加"未使用 key"检测脚本（现有测试只测双语对齐）。

## 明确不做（本轮）

- TUI 空闲时 Ctrl-C 行为：产品决策，等定夺。
- instruction 懒加载：ROADMAP 已标 P2/低 ROI。
- `Untrusted` 改名：等 `ExecPolicyAmendment` 落地（ROADMAP.md:311）。
