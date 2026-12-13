# DTCloud Code Agent 项目约定

## 项目定位

本仓库是 DTCloud Code Agent 本体，不是 DTCloud/Odoo 业务模块。核心运行时使用
Rust，WebUI 和 Desktop 前端使用 React + TypeScript，桌面壳使用 Tauri。

开发 DTCloud 业务模块时加载 `builtin_skills/dtcloud-module/SKILL.md`；不要把该
skill 的 Python、ORM、XML 约定应用到本仓 Rust/React 代码。

开发 dt_frame / dtadmin 业务模块时加载 `builtin_skills/dtframe-module/SKILL.md`。dt_frame 的
运行时集成在 `crates/core/src/dtframe/`，与 `dtcloud/` 平行。两者的差别在“认谁”：DTCloud 是
全局托管克隆，装了就对所有会话生效；dt_frame 按当前工作区判定。改其中一方时不要把判定方式
带给另一方。

## 技术栈与目录

- `crates/`：Rust workspace，包含 core、CLI、provider、权限、工具和持久化层
- `webui/`：浏览器 WebUI，React + TypeScript + Vite
- `desktop/`：桌面前端，React + TypeScript；`desktop/src-tauri/` 是独立 Rust workspace
- `packages/shared-ui/`：WebUI/Desktop 共用组件、hooks 和协议类型
- `packages/design-tokens/`：三端共享设计令牌
- `e2e/`：Playwright 端到端与视觉回归测试
- `builtin_skills/`：随 CLI 发布的内置 skills
- `scripts/`：发布、质量门禁和 AtomGit 自动化脚本；`scripts/tui-smoke/` 是 TUI 冒烟
  的探针 crate（独立于根 workspace）与 mock 模型服务

## 常用命令

```bash
# 快速 PR 门禁
npm run quality:quick

# 发布或高风险改动门禁
npm run quality:full

# Rust workspace
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all --check

# 前端
npm test
npm run lint
npm run build

# 独立 Tauri 后端
cargo check --manifest-path desktop/src-tauri/Cargo.toml --all-targets

# TUI 冒烟（仅 Windows）：在伪终端与传统控制台里驱动真实的 dtcode 二进制
npm run smoke:tui
```

## Rust 约定

- workspace 最低 Rust 版本以根 `Cargo.toml` 的 `rust-version` 为准。
- 异步路径不得直接执行可能阻塞的 `std::fs`、`std::process::Command` 或 SQLite I/O；
  使用 `tokio` API 或 `spawn_blocking`。
- provider、工具和后台任务必须传播 `CancellationToken`，等待网络、锁、重试退避时
  也要可取消。
- 不在生产路径新增无依据的 `unwrap()`/`expect()`；错误使用项目现有 typed error。
- 新增 workspace 依赖优先放到根 `[workspace.dependencies]`，成员 crate 使用
  `workspace = true`。
- 中文注释用于说明业务决策和复杂并发约束；明显代码不写叙述性注释。
- 改动 TUI 的按键处理、输入框/浮层渲染或 `scripts/tui-smoke/` 之后运行
  `npm run smoke:tui`：单测里的事件是手工构造的，按键重复、丢空格、浮层花屏
  这类问题只有真实跑一遍才看得出来。场景与断言在 `scripts/tui-smoke.mjs` 的
  `SCENARIOS`，写法见 `scripts/tui-smoke/README.md`。

## React 与协议约定

- WebUI/Desktop 可共享的无视觉逻辑优先放 `packages/shared-ui`，端内保留视觉适配层。
- 修改 SSE、session、turn 或 Tauri command 协议时，同时检查 Rust、WebUI、Desktop
  三端消费者，并补协议/交互测试。
- 流式更新应批处理或按 animation frame 合并，避免对完整历史反复复制和渲染。
- 所有新增文案同步维护 `zh-CN` 与 `en-US` 资源；组件必须支持键盘和窄屏布局。

## 安全与持久化

- 所有文件操作必须经过现有 sandbox/permission gate，不得绕过工具层直接扩大权限。
- 日志、错误和工具输出必须经过密钥脱敏；测试不得读写真实用户数据库或配置。
- schema 迁移必须可重复执行、失败可诊断，并为旧数据升级添加回归测试。
- `Cargo.lock`、`package-lock.json`、权限策略、发布配置和迁移代码属于高风险文件，
  修改后运行完整门禁。

## Git 与修改边界

- 保留工作区已有改动；不要回退或格式化与当前任务无关的用户文件。
- 所有改动通过功能分支和 AtomGit PR 合并，禁止直接提交到 `master`。
- 提交前至少运行 `npm run quality:quick`；发布、安全、依赖或跨端协议改动运行
  `npm run quality:full`。

## 编辑约定（踩过的坑，均有实际返工）

- **改动锚点必须唯一，改完立刻编译**：替换或插入时若 `old_string` 只匹配到前缀，
  会连带吃掉相邻的模块声明、结构体定义、测试 `it(...)` 开头或函数签名。同一轮里
  发生过 4 次（`scope_tests` 模块头、`AstFind` 结构体、`it(...)`、`mark_queued_is_not_terminal`
  签名），每次都是编译或测试报错才发现。替换后立即跑目标 crate 的 `cargo check`
  或 `tsc`，不要攒到门禁。
- **跨包同名文件必须限定目录**：`webui/src/components/chat/ChatPanel.test.tsx` 与
  `desktop/src/components/chat/ChatPanel.test.tsx` 同名，批量替换两次连带改掉
  另一端 9 处。这类替换一律显式指定 `path`，改完复核另一端的 typecheck。
- **用例之间要复位全局状态**：`beforeEach` 清 `localStorage`、复位模块级可变桩。
  曾出现 `orphans` 未复位导致「无孤儿」用例被上一条用例带崩。
- **不要用抬高基线替代修复**：棘轮与打包预算都是度量。门槛挡下时先改代码
  （去掉未用 API、拆模块）；确属必要才按脚本文档的方式记新基线，并写明实测值与
  增量来源。