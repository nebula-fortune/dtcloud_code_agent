# Web UI 交互优化实施计划

> 建立日期：2026-08-03
> 状态：已完成（2026-08-03）
> 范围：`webui/`，桌面端遗留项单独记录，不混入本轮核销。

## P0 首屏与可恢复性

- [x] 移动端首次进入默认展示对话，不由文件侧栏遮挡。
- [x] 移动端使用底部主导航，保留对话、文件、会话和更多四个入口。
- [x] 侧栏在移动端选择文件或会话后自动关闭。
- [x] 本地服务连接状态使用常驻状态条，提供立即重试，不重复弹出遮挡内容。
- [x] 未连接时输入区明确说明不可用原因，连接恢复后可继续操作。

## P1 核心工作流

- [x] Build / Plan 仅保留一个主要切换控件，状态栏展示行为含义。
- [x] 会话列表使用可识别的短名称并标识当前会话，不直接展示冗长原始 ID。
- [x] 用户阅读历史消息时不被流式输出强制拉回底部，并可一键回到底部。
- [x] 工具调用以可展开的执行列表展示运行、成功和失败状态。
- [x] 图片附件支持按钮选择与拖放；校验错误使用输入区内联反馈，不调用浏览器 alert。
- [x] 主要界面加载及操作文案统一为简体中文。

## P2 验证与质量

- [x] 补充连接重试、移动导航、输入附件错误和滚动跟随相关测试。
- [x] `npm run test`、`npm run lint`、`npm run build` 全部通过。
- [x] 使用 1440x900 和 390x844 浏览器截图验收，无主要内容遮挡或控件溢出。

## 后续桌面端事项（不纳入本轮完成率）

- [x] 处理 desktop 现有 8 个 React Hook / Fast Refresh lint 警告。（2026-08-05 清零：eslint 无警告；`useToast`/`useConfirm` 拆分为独立 hook 文件）
- [x] Monaco 编辑器按首次打开文件延迟加载，降低约 3.28 MB 主代码块对首启的影响。（2026-08-05 完成：CodeEditor 改 React.lazy，空态渲染 EditorEmptyState；manualChunks 改函数式并把 vite preload helper 归入 vendor，入口不再静态拉入 monaco chunk；后续改用 `editor.api` 入口并拆分 editor/base，延迟模块约 3.86 MB 降至 1.60 MB）
- [ ] 桌面端与 Web 端进一步统一连接状态、会话信息和工具执行组件。

## 核销记录

- `npm run test`：6 个测试文件、21 项测试全部通过。
- `npm run lint`：通过，无警告。
- `npm run build`：TypeScript 检查和 Vite 生产构建通过。
- `git diff --check`：通过。
- Chromium 截图：1440x900、390x844 均通过，无主内容、状态条、输入区或导航遮挡。
- 本轮 P0、P1、P2 共 14 项，已核销 14 项。桌面端 3 个后续事项不计入本轮完成率。

## 2026-08-04 续作核销

- [x] WebUI 与 TUI 侧边栏统一为 Full / Compact / Hidden 三态，并持久化用户选择。
- [x] TUI 工具执行状态改由实时 `StreamEvent` 驱动，支持连续多个工具按调用 ID 切换。
- [x] 侧边栏持久化改为结构化 JSON 解析，拒绝损坏值并保留状态文件其他字段。
- [x] MiniMax-M3 / MiMo 供应商预设与能力卡补齐；MiniMax-M3 上下文按官方模型概览校正为 1M。
- [x] WebUI 本地状态补 3 项测试，TUI 三态和活动工具队列补 4 项测试。
- [x] `npm run test`：7 个测试文件、30 项测试通过。
- [x] `npm run lint`：通过，无错误或警告。
- [x] `npm run build`、`cargo check -p dtcloud-code-cli -p dtcloud-code-core`、触及文件 `rustfmt --check`、`git diff --check` 通过。
- [x] `cargo test -p dtcloud-code-core`：729 项单元测试、4 项集成测试通过，2 项文档测试按定义忽略。
- [x] `cargo test -p dtcloud-code-cli`：修复后台自更新在 Tokio worker 内运行同步 HTTP 导致的退出恐慌；`task-run` 不再触发自更新检查，SIGINT 回归测试稳定通过。
