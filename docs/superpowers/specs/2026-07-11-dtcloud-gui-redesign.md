# DTCloud Code Agent GUI 品牌重设计规格

> 日期：2026-07-11
> 状态：已批准

## 1. 概述

对 DTCloud Code Agent 的桌面端（Tauri）和 Web 端 GUI 进行全面品牌重设计，统一为 DTCloud 品牌风格，融合现代 AI IDE 交互模式。

## 2. 目标

- **品牌统一**：应用 DTCloud 品牌色 `#71639e`（紫蓝）及完整设计令牌体系
- **框架统一**：桌面端和 Web 端均使用 React + TypeScript + Vite + Tailwind
- **视觉统一**：共享设计令牌，两端视觉完全一致
- **功能对齐**：Web 端从单页聊天扩展为对标桌面端的完整 IDE

## 3. 技术架构

```
dtcloud_code_agent/
├── packages/
│   └── design-tokens/          # 共享设计令牌
│       ├── tokens.json         # 颜色/间距/字体/圆角/阴影
│       ├── tailwind.config.ts  # Tailwind 配置
│       └── globals.css         # CSS 自定义属性
│
├── desktop/                    # Tauri 桌面应用（React 重写）
│   ├── src/
│   │   ├── components/         # React 组件
│   │   ├── hooks/              # 共享 hooks
│   │   └── styles/             # 样式
│   └── src-tauri/              # Rust 后端（不变）
│
└── webui/                      # Web 应用（React 重写）
    ├── src/
    │   ├── components/
    │   ├── hooks/
    │   └── styles/
    └── ...
```

- 设计令牌是唯一样式来源
- 两端共用相同 React 组件模式（非共享代码，保持独立构建）
- Tauri 原生能力仅在桌面端使用
- Monaco Editor、xterm.js 使用 React 封装

## 4. 设计令牌体系

### 品牌主色（DTCloud）

| 令牌 | 色值 | 用途 |
|------|------|------|
| `--color-primary` | `#71639e` | 主色 |
| `--color-primary-hover` | `#5e5288` | 主色悬停 |
| `--color-primary-light` | `rgba(113,99,158,0.12)` | 主色浅底 |
| `--color-success` | `#28a745` | 成功/运行中 |
| `--color-warning` | `#ffac00` | 警告/规划模式 |
| `--color-danger` | `#dc3545` | 错误/停止 |
| `--color-info` | `#17a2b8` | 信息 |

### 暗色主题（默认）

| 令牌 | 色值 | 用途 |
|------|------|------|
| `--bg-base` | `#0f0f1a` | 根背景 |
| `--bg-primary` | `#1a1a2e` | 主容器 |
| `--bg-secondary` | `#1e1e36` | 次级容器 |
| `--bg-tertiary` | `#262644` | 三级容器/悬浮 |
| `--border` | `#2a2a50` | 边框 |
| `--text-primary` | `#e8e6f0` | 主文字 |
| `--text-secondary` | `#9d98b8` | 辅助文字 |
| `--text-muted` | `#6b6788` | 弱化文字 |

### 间距与形状

| 令牌 | 值 |
|------|-----|
| `--radius-sm` | `4px` |
| `--radius-md` | `6px` |
| `--radius-lg` | `8px` |
| `--spacing-unit` | `4px` |
| `--shadow-sm` | `0 1px 2px rgba(0,0,0,0.3)` |
| `--shadow-md` | `0 4px 12px rgba(0,0,0,0.4)` |

### 字体

| 令牌 | 值 |
|------|-----|
| `--font-sans` | `-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif` |
| `--font-mono` | `'JetBrains Mono', 'Fira Code', monospace` |

### 亮色主题

通过 `[data-theme="light"]` 选择器覆盖背景和文字色。

## 5. 布局架构

采用 5 区 VS Code 经典布局：

```
┌─────────────────────────────────────────────────────────┐
│  Title Bar                  DTCloud Code Agent  ─ ⬜ ✕   │
├──────┬───────────┬──────────────────┬───────────────────┤
│      │           │                  │                   │
│  Ac  │ Sidebar   │   Code Editor    │   AI Chat         │
│  ti  │ 260px     │   (Monaco)       │   400px ↔         │
│  vi  │           │                  │                   │
│  ty  │           │                  │                   │
│  Bar │           │                  │                   │
│ 48px │           │                  │                   │
├──────┴───────────┴──────────────────┴───────────────────┤
│  Bottom Panel (Terminal/Diff/Review/Tasks...)  280px ↕  │
├──────────────────────────────────────────────────────────┤
│  Status Bar                                             │
└──────────────────────────────────────────────────────────┘
```

### 品牌视觉要点

- **标题栏**：DTCloud 紫蓝渐变底 + DTCloud Logo
- **活动栏**：深紫底 `#1e1e36`，选中态紫色填充标
- **选中高亮**：紫蓝 `#71639e`（替换当前靛蓝 `#6366f1`）
- **图标**：SVG 图标系统（替换 Emoji）
- **圆角**：统一 4px（DTCloud 规范）
- **状态栏**：模式指示器带品牌色发光点

## 6. 图标系统

从 Emoji 字符迁移到 SVG 图标系统：

| 类别 | 图标 | 规格 |
|------|------|------|
| 导航 | 文件/搜索/Git/扩展/设置 | 24px 线性，选中填充 |
| 操作 | 播放/停止/刷新/保存/关闭 | 16-20px |
| 状态 | 成功/警告/错误/运行中 | 圆点 + 动画 |
| 文件类型 | 文件夹/TS/PY/JSON 等 | 16px，按扩展名着色 |
| 品牌 | DTCloud Logo | 标题栏和 favicon |

## 7. 交互规范

| 交互 | 触发 | 行为 |
|------|------|------|
| 命令面板 | `Ctrl+Shift+P` | 顶部浮层，模糊背景，分组列表 |
| 文件跳转 | `Ctrl+P` | 实时搜索浮层 |
| 侧边栏 | 活动栏点击 | 展开/收起，200ms 滑动 |
| 面板拖拽 | 手柄 hover | 紫色手柄高亮，实时拖拽 |
| 流式输出 | AI 响应 | 逐字 + 工具调用卡片展开 |
| 右键菜单 | 右键 | 4px 圆角菜单，悬停高亮 |
| 通知 | 操作完成 | 右上角弹出，3s 消失 |

## 8. 动画规范

| 场景 | 时长 | 缓动 |
|------|------|------|
| 面板展开/收起 | 200ms | `ease-out` |
| 浮层出现 | 150ms | `ease-out` + 微小缩放 |
| 消息气泡 | 200ms | `ease-out` 下滑入 |
| 按钮 hover | 150ms | `ease` 背景色过渡 |
| 骨架屏 | 1.5s | 循环 shimmer |

## 9. 组件迁移清单

桌面端 25 个 Vue 组件 → React 重写：

### P0（核心上线必备）
- App 根组件
- TitleBar 标题栏
- StatusBar 状态栏
- CodeEditor (Monaco React)
- ChatPanel, Message, InputArea
- ErrorBoundary, LoadingSkeleton, ContextPicker

### P1（核心功能）
- FileExplorer 文件树
- CommandPalette 命令面板
- SearchPanel 搜索面板
- GitPanel Git 面板
- TerminalPanel 终端

### P2（重要功能）
- DiffPanel Git Diff
- ReviewPanel AI 审查
- SoloPanel SOLO 自动开发
- TasksPanel 并行任务
- AgentPanel Agent 管理
- BrowserPanel 内置浏览器
- FigmaPanel Figma 还原
- SettingsPanel 设置面板

### P3（辅助功能）
- SkillsPanel 技能面板
- RulesPanel 规则面板
- MemoriesPanel 记忆面板
- McpPanel MCP 面板
- ToolsPanel 高级工具

## 10. Web 端扩展

Web 端从 3 个组件（Chat/Message/InputArea）扩展至与桌面端对等的完整 IDE，包含：
- 文件浏览器（通过 HTTP API 访问文件系统）
- 代码编辑器（Monaco Editor）
- AI 聊天面板
- Git 面板
- 终端面板（WebSocket PTY 或模拟终端）
- 设置面板

## 11. 实施阶段

1. **Phase 1**：建立设计令牌包 + Tailwind 配置
2. **Phase 2**：Web 端 React 重建（P0 组件，上线即可用）
3. **Phase 3**：桌面端 React 重建（P0-P1 组件，核心 IDE 可用）
4. **Phase 4**：补充 P2-P3 组件，两端功能对齐
5. **Phase 5**：亮色主题、国际化、无障碍优化

## 12. 约束

- 桌面端 Tauri Rust 后端不变，仅前端层重写
- 兼容现有 API 协议（SSE 流式、History API 等）
- Monaco Editor 和 xterm.js 保持现有配置（主题/语言/行为）
- 键盘快捷键保持与当前一致
