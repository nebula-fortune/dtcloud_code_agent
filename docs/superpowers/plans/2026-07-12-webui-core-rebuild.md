# DTCloud GUI 品牌重设计 — 计划 1：设计令牌 + Web UI 核心重建

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 建立 DTCloud 品牌设计令牌包，将 Web UI 从 Preact 重建为 React 完整 IDE 布局，包含聊天核心功能（P0 组件）。

**Architecture:** 创建 `packages/design-tokens` 作为两端的唯一样式来源。Web UI 从 Preact 迁移到 React，重建为 5 区 IDE 布局（标题栏/活动栏/侧边栏/编辑器/AI 面板），应用 DTCloud 紫蓝品牌色。

**Tech Stack:** React 18, TypeScript 5, Vite 6, Tailwind CSS 3, Vitest, React Testing Library, Monaco Editor

## Global Constraints

- DTCloud 主色 `#71639e`，暗色主题默认
- 设计令牌存于 `packages/design-tokens/`，Web 和 Desktop 共用
- 兼容现有 API 端点：`GET /api/chat/history`、`POST /api/chat/stream`（SSE）、`POST /api/chat/cancel`
- SSE 事件类型：`text`、`reasoning`、`tool_call`、`tool_result`、`done`、`error`
- 圆角统一 4px（DTCloud 规范）
- 键盘快捷键：`Ctrl+P`（文件跳转）、`Ctrl+Shift+P`（命令面板）、`Ctrl+B`（侧边栏）、`Ctrl+J`（底部面板）

---

## File Structure

```
packages/design-tokens/
├── package.json              # 包定义
├── tokens.json               # 设计令牌源（颜色/间距/字体/圆角/阴影）
├── globals.css               # CSS 自定义属性（暗色+亮色）
├── tailwind.config.ts        # Tailwind 配置（从 tokens 生成）
└── index.ts                  # TS 导出（供程序化使用）

webui/
├── package.json              # 更新：React 替代 Preact，加 Vitest
├── tsconfig.json             # 更新：jsxImportSource: react
├── vite.config.ts            # 更新：React 插件
├── tailwind.config.js        # 更新：引用 design-tokens
├── vitest.config.ts          # 新建：测试配置
├── postcss.config.js         # 不变
├── index.html                # 不变
└── src/
    ├── main.tsx              # 更新：React 挂载
    ├── App.tsx               # 新建：5 区 IDE 布局
    ├── styles.css            # 新建：全局样式（引用 design-tokens）
    ├── components/
    │   ├── common/
    │   │   ├── Icons.tsx     # SVG 图标系统
    │   │   ├── ErrorBoundary.tsx
    │   │   └── LoadingSkeleton.tsx
    │   ├── layout/
    │   │   ├── TitleBar.tsx
    │   │   ├── ActivityBar.tsx
    │   │   ├── Sidebar.tsx
    │   │   └── StatusBar.tsx
    │   └── chat/
    │       ├── ChatPanel.tsx
    │       ├── MessageBubble.tsx
    │       ├── InputArea.tsx
    │       └── ContextPicker.tsx
    ├── hooks/
    │   ├── useChat.ts        # 聊天状态管理
    │   └── useTheme.ts       # 主题切换
    ├── lib/
    │   ├── api.ts            # API 客户端
    │   └── markdown.ts       # Markdown 渲染器
    └── types/
        └── index.ts          # 类型定义
```

---

### Task 1: 创建设计令牌包

**Files:**
- Create: `packages/design-tokens/package.json`
- Create: `packages/design-tokens/tokens.json`
- Create: `packages/design-tokens/globals.css`
- Create: `packages/design-tokens/tailwind.config.ts`
- Create: `packages/design-tokens/index.ts`

**Interfaces:**
- Produces: `globals.css`（CSS 自定义属性，两端 import）；`tailwind.config.ts`（Tailwind 配置导出）

- [ ] **Step 1: 创建 package.json**

Create `packages/design-tokens/package.json`:

```json
{
  "name": "@dtcloud/design-tokens",
  "version": "1.0.0",
  "private": true,
  "type": "module",
  "exports": {
    "./globals.css": "./globals.css",
    "./tailwind.config": "./tailwind.config.ts",
    ".": "./index.ts"
  }
}
```

- [ ] **Step 2: 创建 tokens.json**

Create `packages/design-tokens/tokens.json`:

```json
{
  "color": {
    "primary": "#71639e",
    "primaryHover": "#5e5288",
    "primaryLight": "rgba(113, 99, 158, 0.12)",
    "success": "#28a745",
    "warning": "#ffac00",
    "danger": "#dc3545",
    "info": "#17a2b8"
  },
  "dark": {
    "bgBase": "#0f0f1a",
    "bgPrimary": "#1a1a2e",
    "bgSecondary": "#1e1e36",
    "bgTertiary": "#262644",
    "border": "#2a2a50",
    "textPrimary": "#e8e6f0",
    "textSecondary": "#9d98b8",
    "textMuted": "#6b6788"
  },
  "light": {
    "bgBase": "#f5f4f8",
    "bgPrimary": "#ffffff",
    "bgSecondary": "#f0eef6",
    "bgTertiary": "#e6e2f0",
    "border": "#d8d4e8",
    "textPrimary": "#1a1a2e",
    "textSecondary": "#4a4a6a",
    "textMuted": "#7a7a9a"
  },
  "radius": {
    "sm": "4px",
    "md": "6px",
    "lg": "8px"
  },
  "spacing": {
    "unit": "4px"
  },
  "shadow": {
    "sm": "0 1px 2px rgba(0,0,0,0.3)",
    "md": "0 4px 12px rgba(0,0,0,0.4)"
  },
  "font": {
    "sans": "-apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    "mono": "'JetBrains Mono', 'Fira Code', 'Courier New', monospace"
  }
}
```

- [ ] **Step 3: 创建 globals.css**

Create `packages/design-tokens/globals.css`:

```css
:root {
  /* Brand colors */
  --color-primary: #71639e;
  --color-primary-hover: #5e5288;
  --color-primary-light: rgba(113, 99, 158, 0.12);
  --color-success: #28a745;
  --color-warning: #ffac00;
  --color-danger: #dc3545;
  --color-info: #17a2b8;

  /* Spacing */
  --radius-sm: 4px;
  --radius-md: 6px;
  --radius-lg: 8px;
  --spacing-unit: 4px;

  /* Shadows */
  --shadow-sm: 0 1px 2px rgba(0, 0, 0, 0.3);
  --shadow-md: 0 4px 12px rgba(0, 0, 0, 0.4);

  /* Fonts */
  --font-sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  --font-mono: "JetBrains Mono", "Fira Code", "Courier New", monospace;
}

/* Dark theme (default) */
:root,
[data-theme="dark"] {
  --bg-base: #0f0f1a;
  --bg-primary: #1a1a2e;
  --bg-secondary: #1e1e36;
  --bg-tertiary: #262644;
  --border: #2a2a50;
  --text-primary: #e8e6f0;
  --text-secondary: #9d98b8;
  --text-muted: #6b6788;
}

/* Light theme */
[data-theme="light"] {
  --bg-base: #f5f4f8;
  --bg-primary: #ffffff;
  --bg-secondary: #f0eef6;
  --bg-tertiary: #e6e2f0;
  --border: #d8d4e8;
  --text-primary: #1a1a2e;
  --text-secondary: #4a4a6a;
  --text-muted: #7a7a9a;
}
```

- [ ] **Step 4: 创建 tailwind.config.ts**

Create `packages/design-tokens/tailwind.config.ts`:

```ts
import type { Config } from "tailwindcss";

export default {
  content: [],
  theme: {
    extend: {
      colors: {
        primary: {
          DEFAULT: "#71639e",
          hover: "#5e5288",
          light: "rgba(113, 99, 158, 0.12)",
        },
        success: "#28a745",
        warning: "#ffac00",
        danger: "#dc3545",
        info: "#17a2b8",
        base: "var(--bg-base)",
        surface: "var(--bg-primary)",
        "surface-2": "var(--bg-secondary)",
        "surface-3": "var(--bg-tertiary)",
        border: "var(--border)",
        content: "var(--text-primary)",
        "content-2": "var(--text-secondary)",
        muted: "var(--text-muted)",
      },
      borderRadius: {
        DEFAULT: "4px",
        sm: "4px",
        md: "6px",
        lg: "8px",
      },
      fontFamily: {
        sans: ["var(--font-sans)"],
        mono: ["var(--font-mono)"],
      },
      boxShadow: {
        sm: "var(--shadow-sm)",
        md: "var(--shadow-md)",
      },
    },
  },
  plugins: [],
} satisfies Config;
```

- [ ] **Step 5: 创建 index.ts**

Create `packages/design-tokens/index.ts`:

```ts
import tokens from "./tokens.json";

export const brandColors = tokens.color;
export const darkTheme = tokens.dark;
export const lightTheme = tokens.light;
export const radius = tokens.radius;
export const spacing = tokens.spacing;
export const shadows = tokens.shadow;
export const fonts = tokens.font;
export type Theme = "dark" | "light";
```

- [ ] **Step 6: Commit**

```bash
cd /home/nebula-dell/codes/dtcloud_code_agent
git add packages/design-tokens/
git commit -m "feat: add @dtcloud/design-tokens package with DTCloud brand tokens"
```

---

### Task 2: Web UI 从 Preact 迁移到 React + 测试基础设施

**Files:**
- Modify: `webui/package.json`
- Modify: `webui/tsconfig.json`
- Modify: `webui/vite.config.ts`
- Modify: `webui/tailwind.config.js`
- Create: `webui/vitest.config.ts`
- Modify: `webui/src/main.tsx`
- Create: `webui/src/styles.css`
- Create: `webui/src/types/index.ts`

**Interfaces:**
- Produces: React 18 环境、Tailwind 引用设计令牌、Vitest 测试环境

- [ ] **Step 1: 更新 package.json**

Replace `webui/package.json` with:

```json
{
  "name": "dtcloud-code-webui",
  "private": true,
  "version": "0.2.0",
  "type": "module",
  "scripts": {
    "dev": "vite",
    "build": "tsc --noEmit && vite build",
    "preview": "vite preview",
    "test": "vitest run",
    "test:watch": "vitest"
  },
  "dependencies": {
    "react": "^18.3.1",
    "react-dom": "^18.3.1"
  },
  "devDependencies": {
    "@testing-library/jest-dom": "^6.4.0",
    "@testing-library/react": "^16.0.0",
    "@testing-library/user-event": "^14.5.0",
    "@types/react": "^18.3.0",
    "@types/react-dom": "^18.3.0",
    "@vitejs/plugin-react": "^4.3.0",
    "@vitest/coverage-v8": "^2.0.0",
    "autoprefixer": "^10.4.20",
    "jsdom": "^25.0.0",
    "postcss": "^8.4.47",
    "tailwindcss": "^3.4.19",
    "typescript": "^5.6.0",
    "vite": "^6.0.0",
    "vitest": "^2.0.0"
  }
}
```

- [ ] **Step 2: 更新 tsconfig.json**

Replace `webui/tsconfig.json` with:

```json
{
  "compilerOptions": {
    "target": "ES2020",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "jsx": "react-jsx",
    "jsxImportSource": "react",
    "strict": true,
    "noUnusedLocals": true,
    "skipLibCheck": true,
    "esModuleInterop": true,
    "forceConsistentCasingInFileNames": true,
    "types": ["vitest/globals", "@testing-library/jest-dom"],
    "baseUrl": ".",
    "paths": {
      "@/*": ["./src/*"]
    }
  },
  "include": ["src"]
}
```

- [ ] **Step 3: 更新 vite.config.ts**

Replace `webui/vite.config.ts` with:

```ts
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "path";

export default defineConfig({
  plugins: [react()],
  base: "./",
  resolve: {
    alias: {
      "@": resolve(__dirname, "src"),
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
  },
  server: {
    port: 5173,
  },
  define: {
    __APP_VERSION__: JSON.stringify("0.2.0"),
  },
});
```

- [ ] **Step 4: 更新 tailwind.config.js**

Replace `webui/tailwind.config.js` with:

```js
import dtcloudConfig from "../packages/design-tokens/tailwind.config";

/** @type {import('tailwindcss').Config} */
export default {
  ...dtcloudConfig,
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
};
```

- [ ] **Step 5: 创建 vitest.config.ts**

Create `webui/vitest.config.ts`:

```ts
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { resolve } from "path";

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": resolve(__dirname, "src"),
    },
  },
  test: {
    globals: true,
    environment: "jsdom",
    setupFiles: ["./src/test-setup.ts"],
    css: true,
  },
});
```

- [ ] **Step 6: 创建 test-setup.ts**

Create `webui/src/test-setup.ts`:

```ts
import "@testing-library/jest-dom";
```

- [ ] **Step 7: 创建 types/index.ts**

Create `webui/src/types/index.ts`:

```ts
export interface Message {
  role: "user" | "assistant" | "tool";
  content: string;
  id: string;
}

export interface ToolAnnotation {
  label: string;
  type: "call" | "result";
  success?: boolean;
}

export type StreamEvent =
  | { type: "text"; data: string }
  | { type: "reasoning"; data: string }
  | { type: "tool_call"; data: { name: string; id: string; arguments: string } }
  | {
      type: "tool_result";
      data: { name: string; id: string; result: string; success: boolean };
    }
  | { type: "done" }
  | { type: "error"; data: string };

export type AppMode = "build" | "plan";

export type SidebarPanel =
  | "explorer"
  | "search"
  | "git"
  | "skills"
  | "rules"
  | "memories"
  | "mcp"
  | "tools"
  | "settings";

export type BottomPanelTab =
  | "terminal"
  | "diff"
  | "review"
  | "solo"
  | "tasks"
  | "agent"
  | "browser"
  | "figma";
```

- [ ] **Step 8: 创建 styles.css**

Create `webui/src/styles.css`:

```css
@import "../../packages/design-tokens/globals.css";

@tailwind base;
@tailwind components;
@tailwind utilities;

* {
  margin: 0;
  padding: 0;
  box-sizing: border-box;
}

html,
body,
#app {
  height: 100%;
}

body {
  font-family: var(--font-sans);
  background: var(--bg-base);
  color: var(--text-primary);
}

/* Markdown content styles */
.md-content {
  line-height: 1.7;
  font-size: 14px;
}

.md-content h1 {
  font-size: 18px;
  font-weight: 700;
  color: var(--text-primary);
  margin: 14px 0 8px;
}

.md-content h2 {
  font-size: 16px;
  font-weight: 700;
  color: var(--text-primary);
  margin: 12px 0 6px;
  padding-bottom: 4px;
  border-bottom: 1px solid var(--border);
}

.md-content h3 {
  font-size: 14px;
  font-weight: 600;
  color: var(--text-primary);
  margin: 10px 0 4px;
}

.md-content p {
  margin: 0 0 8px;
}

.md-content p:last-child {
  margin-bottom: 0;
}

.md-content strong {
  color: var(--text-primary);
  font-weight: 600;
}

.md-content em {
  color: var(--text-secondary);
  font-style: italic;
}

.md-content code {
  background: var(--bg-tertiary);
  padding: 2px 6px;
  border-radius: 4px;
  font-size: 13px;
  font-family: var(--font-mono);
}

.md-content pre {
  background: var(--bg-base);
  padding: 12px;
  border-radius: 8px;
  overflow-x: auto;
  margin: 8px 0;
  border: 1px solid var(--border);
}

.md-content pre code {
  background: none;
  padding: 0;
}

.md-content ul,
.md-content ol {
  margin: 6px 0 8px;
  padding-left: 24px;
}

.md-content li {
  margin: 3px 0;
}

.md-content ul li {
  list-style: disc;
}

.md-content ol li {
  list-style: decimal;
}

.md-content a {
  color: var(--color-primary);
  text-decoration: none;
}

.md-content a:hover {
  text-decoration: underline;
}

.md-content blockquote {
  border-left: 3px solid var(--color-primary);
  padding: 6px 14px;
  margin: 8px 0;
  color: var(--text-secondary);
  background: var(--color-primary-light);
  border-radius: 0 4px 4px 0;
}

.md-content hr {
  border: none;
  border-top: 1px solid var(--border);
  margin: 14px 0;
}

.md-content table {
  border-collapse: collapse;
  margin: 8px 0;
  width: 100%;
  font-size: 13px;
}

.md-content th {
  background: var(--bg-tertiary);
  color: var(--text-primary);
  padding: 6px 12px;
  text-align: left;
  font-weight: 600;
}

.md-content td {
  padding: 6px 12px;
  border: 1px solid var(--border);
}

.md-content tbody tr:nth-child(even) {
  background: var(--bg-secondary);
}

/* Scrollbar */
::-webkit-scrollbar {
  width: 8px;
  height: 8px;
}

::-webkit-scrollbar-track {
  background: var(--bg-base);
}

::-webkit-scrollbar-thumb {
  background: var(--bg-tertiary);
  border-radius: 4px;
}

::-webkit-scrollbar-thumb:hover {
  background: var(--text-muted);
}
```

- [ ] **Step 9: 更新 main.tsx**

Replace `webui/src/main.tsx` with:

```tsx
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./styles.css";

createRoot(document.getElementById("app")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
```

Wait — `React.StrictMode` needs a React import. Fix:

```tsx
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./styles.css";

createRoot(document.getElementById("app")!).render(
  <StrictMode>
    <App />
  </StrictMode>
);
```

- [ ] **Step 10: 安装依赖并验证**

```bash
cd /home/nebula-dell/codes/dtcloud_code_agent/webui
rm -rf node_modules package-lock.json
npm install
```

- [ ] **Step 11: Commit**

```bash
cd /home/nebula-dell/codes/dtcloud_code_agent
git add webui/package.json webui/package-lock.json webui/tsconfig.json webui/vite.config.ts webui/vitest.config.ts webui/tailwind.config.js webui/src/
git commit -m "feat(webui): migrate Preact to React 18, add Vitest, import design tokens"
```

---

### Task 3: SVG 图标系统

**Files:**
- Create: `webui/src/components/common/Icons.tsx`

**Interfaces:**
- Produces: `<Icon name="..." size={24} />` 组件，供所有布局和面板组件使用

- [ ] **Step 1: 创建 Icons.tsx**

Create `webui/src/components/common/Icons.tsx`:

```tsx
interface IconProps {
  size?: number;
  className?: string;
}

function Svg({ children, size = 24, className }: IconProps & { children: React.ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
    >
      {children}
    </svg>
  );
}

export function Icon({ name, size, className }: IconProps & { name: IconName }) {
  const icon = icons[name];
  return <Svg size={size} className={className}>{icon}</Svg>;
}

export type IconName =
  | "files"
  | "search"
  | "git"
  | "skills"
  | "rules"
  | "memories"
  | "mcp"
  | "tools"
  | "settings"
  | "chat"
  | "send"
  | "stop"
  | "play"
  | "refresh"
  | "save"
  | "close"
  | "terminal"
  | "diff"
  | "review"
  | "solo"
  | "tasks"
  | "agent"
  | "browser"
  | "figma"
  | "sun"
  | "moon"
  | "chevronRight"
  | "chevronDown"
  | "folder"
  | "file"
  | "check"
  | "alert"
  | "error"
  | "loading";

const icons: Record<IconName, React.ReactNode> = {
  files: (
    <>
      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
      <polyline points="14 2 14 8 20 8" />
      <line x1="8" y1="13" x2="16" y2="13" />
      <line x1="8" y1="17" x2="16" y2="17" />
    </>
  ),
  search: (
    <>
      <circle cx="11" cy="11" r="8" />
      <line x1="21" y1="21" x2="16.65" y2="16.65" />
    </>
  ),
  git: (
    <>
      <circle cx="18" cy="18" r="3" />
      <circle cx="6" cy="6" r="3" />
      <path d="M13 6h3a2 2 0 0 1 2 2v7" />
      <line x1="6" y1="9" x2="6" y2="21" />
    </>
  ),
  skills: (
    <>
      <polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2" />
    </>
  ),
  rules: (
    <>
      <path d="M9 11l3 3L22 4" />
      <path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11" />
    </>
  ),
  memories: (
    <>
      <path d="M12 2L2 7l10 5 10-5-10-5z" />
      <path d="M2 17l10 5 10-5" />
      <path d="M2 12l10 5 10-5" />
    </>
  ),
  mcp: (
    <>
      <rect x="2" y="2" width="20" height="8" rx="2" />
      <rect x="2" y="14" width="20" height="8" rx="2" />
      <line x1="6" y1="6" x2="6.01" y2="6" />
      <line x1="6" y1="18" x2="6.01" y2="18" />
    </>
  ),
  tools: (
    <>
      <path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z" />
    </>
  ),
  settings: (
    <>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z" />
    </>
  ),
  chat: (
    <>
      <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
    </>
  ),
  send: (
    <>
      <line x1="22" y1="2" x2="11" y2="13" />
      <polygon points="22 2 15 22 11 13 2 9 22 2" />
    </>
  ),
  stop: (
    <>
      <rect x="5" y="5" width="14" height="14" rx="1" />
    </>
  ),
  play: (
    <>
      <polygon points="5 3 19 12 5 21 5 3" />
    </>
  ),
  refresh: (
    <>
      <polyline points="23 4 23 10 17 10" />
      <polyline points="1 20 1 14 7 14" />
      <path d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15" />
    </>
  ),
  save: (
    <>
      <path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z" />
      <polyline points="17 21 17 13 7 13 7 21" />
      <polyline points="7 3 7 8 15 8" />
    </>
  ),
  close: (
    <>
      <line x1="18" y1="6" x2="6" y2="18" />
      <line x1="6" y1="6" x2="18" y2="18" />
    </>
  ),
  terminal: (
    <>
      <polyline points="4 17 10 11 4 5" />
      <line x1="12" y1="19" x2="20" y2="19" />
    </>
  ),
  diff: (
    <>
      <line x1="12" y1="3" x2="12" y2="21" />
      <line x1="3" y1="12" x2="21" y2="12" />
    </>
  ),
  review: (
    <>
      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
      <polyline points="14 2 14 8 20 8" />
    </>
  ),
  solo: (
    <>
      <circle cx="12" cy="12" r="10" />
      <polygon points="10 8 16 12 10 16 10 8" />
    </>
  ),
  tasks: (
    <>
      <rect x="3" y="3" width="18" height="18" rx="2" />
      <path d="M9 11l3 3L22 4" />
    </>
  ),
  agent: (
    <>
      <rect x="3" y="11" width="18" height="10" rx="2" />
      <circle cx="12" cy="5" r="2" />
      <path d="M12 7v4" />
      <line x1="8" y1="16" x2="8" y2="16" />
      <line x1="16" y1="16" x2="16" y2="16" />
    </>
  ),
  browser: (
    <>
      <circle cx="12" cy="12" r="10" />
      <line x1="2" y1="12" x2="22" y2="12" />
      <path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z" />
    </>
  ),
  figma: (
    <>
      <path d="M5 5.5A3.5 3.5 0 0 1 8.5 2H12v7H8.5A3.5 3.5 0 0 1 5 5.5z" />
      <path d="M12 2h3.5a3.5 3.5 0 1 1 0 7H12V2z" />
      <path d="M12 12.5a3.5 3.5 0 1 1 7 0 3.5 3.5 0 1 1-7 0z" />
      <path d="M5 19.5A3.5 3.5 0 0 1 8.5 16H12v3.5a3.5 3.5 0 1 1-7 0z" />
      <path d="M5 12.5A3.5 3.5 0 0 1 8.5 9H12v7H8.5A3.5 3.5 0 0 1 5 12.5z" />
    </>
  ),
  sun: (
    <>
      <circle cx="12" cy="12" r="5" />
      <line x1="12" y1="1" x2="12" y2="3" />
      <line x1="12" y1="21" x2="12" y2="23" />
      <line x1="4.22" y1="4.22" x2="5.64" y2="5.64" />
      <line x1="18.36" y1="18.36" x2="19.78" y2="19.78" />
      <line x1="1" y1="12" x2="3" y2="12" />
      <line x1="21" y1="12" x2="23" y2="12" />
      <line x1="4.22" y1="19.78" x2="5.64" y2="18.36" />
      <line x1="18.36" y1="5.64" x2="19.78" y2="4.22" />
    </>
  ),
  moon: (
    <>
      <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />
    </>
  ),
  chevronRight: (
    <>
      <polyline points="9 18 15 12 9 6" />
    </>
  ),
  chevronDown: (
    <>
      <polyline points="6 9 12 15 18 9" />
    </>
  ),
  folder: (
    <>
      <path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" />
    </>
  ),
  file: (
    <>
      <path d="M13 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9z" />
      <polyline points="13 2 13 9 20 9" />
    </>
  ),
  check: (
    <>
      <polyline points="20 6 9 17 4 12" />
    </>
  ),
  alert: (
    <>
      <path d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z" />
      <line x1="12" y1="9" x2="12" y2="13" />
      <line x1="12" y1="17" x2="12.01" y2="17" />
    </>
  ),
  error: (
    <>
      <circle cx="12" cy="12" r="10" />
      <line x1="15" y1="9" x2="9" y2="15" />
      <line x1="9" y1="9" x2="15" y2="15" />
    </>
  ),
  loading: (
    <>
      <line x1="12" y1="2" x2="12" y2="6" />
      <line x1="12" y1="18" x2="12" y2="22" />
      <line x1="4.93" y1="4.93" x2="7.76" y2="7.76" />
      <line x1="16.24" y1="16.24" x2="19.07" y2="19.07" />
      <line x1="2" y1="12" x2="6" y2="12" />
      <line x1="18" y1="12" x2="22" y2="12" />
      <line x1="4.93" y1="19.07" x2="7.76" y2="16.24" />
      <line x1="16.24" y1="7.76" x2="19.07" y2="4.93" />
    </>
  ),
};
```

- [ ] **Step 2: Commit**

```bash
git add webui/src/components/common/Icons.tsx
git commit -m "feat(webui): add SVG icon system with 30+ icons"
```

---

### Task 4: API 层与 Markdown 渲染器

**Files:**
- Create: `webui/src/lib/api.ts`
- Create: `webui/src/lib/markdown.ts`
- Create: `webui/src/lib/__tests__/markdown.test.ts`

**Interfaces:**
- Consumes: `StreamEvent`, `Message` from `types/index.ts`
- Produces: `fetchHistory()`, `streamChat()`, `cancelChat()`, `renderMarkdown()`

- [ ] **Step 1: 编写 markdown 渲染测试**

Create `webui/src/lib/__tests__/markdown.test.ts`:

```ts
import { describe, it, expect } from "vitest";
import { renderMarkdown } from "../markdown";

describe("renderMarkdown", () => {
  it("escapes HTML", () => {
    expect(renderMarkdown("<script>alert(1)</script>")).not.toContain("<script>");
  });

  it("renders bold", () => {
    const html = renderMarkdown("**bold**");
    expect(html).toContain("<strong>bold</strong>");
  });

  it("renders italic", () => {
    const html = renderMarkdown("*italic*");
    expect(html).toContain("<em>italic</em>");
  });

  it("renders inline code", () => {
    const html = renderMarkdown("`code`");
    expect(html).toContain("<code>code</code>");
  });

  it("renders code block", () => {
    const html = renderMarkdown("```\nhello\n```");
    expect(html).toContain("<pre");
    expect(html).toContain("hello");
  });

  it("renders heading", () => {
    const html = renderMarkdown("## Title");
    expect(html).toContain("<h2>Title</h2>");
  });

  it("renders link", () => {
    const html = renderMarkdown("[text](http://example.com)");
    expect(html).toContain('<a href="http://example.com"');
    expect(html).toContain(">text</a>");
  });

  it("renders unordered list", () => {
    const html = renderMarkdown("- item1\n- item2");
    expect(html).toContain("<ul");
    expect(html).toContain("<li>item1</li>");
    expect(html).toContain("<li>item2</li>");
  });

  it("renders ordered list", () => {
    const html = renderMarkdown("1. first\n2. second");
    expect(html).toContain("<ol");
    expect(html).toContain("<li>first</li>");
  });

  it("renders blockquote", () => {
    const html = renderMarkdown("> quote");
    expect(html).toContain("<blockquote>quote</blockquote>");
  });
});
```

- [ ] **Step 2: 运行测试验证失败**

```bash
cd webui && npx vitest run src/lib/__tests__/markdown.test.ts
```

Expected: FAIL — `renderMarkdown` not found

- [ ] **Step 3: 实现 markdown.ts**

Create `webui/src/lib/markdown.ts`:

```ts
export function renderMarkdown(raw: string): string {
  const codeBlocks: string[] = [];

  // Extract code blocks first
  let text = raw.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, _lang, code: string) => {
    const idx = codeBlocks.length;
    codeBlocks.push(
      `<pre class="md-pre"><code>${esc(code.trimEnd())}</code></pre>`
    );
    return `\x00CODE${idx}\x00`;
  });

  text = esc(text);

  // Headings
  text = text.replace(/^### (.+)$/gm, "<h3>$1</h3>");
  text = text.replace(/^## (.+)$/gm, "<h2>$1</h2>");
  text = text.replace(/^# (.+)$/gm, "<h1>$1</h1>");

  // Horizontal rule
  text = text.replace(/^---+\s*$/gm, "<hr>");

  // Blockquote
  text = text.replace(/^&gt; (.+)$/gm, "<blockquote>$1</blockquote>");

  // Bold and italic
  text = text.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  text = text.replace(/(^|[^*])\*([^*\n]+)\*(?!\*)/g, "$1<em>$2</em>");

  // Inline code
  text = text.replace(/`([^`]+)`/g, "<code>$1</code>");

  // Links
  text = text.replace(
    /\[([^\]]+)\]\(([^)]+)\)/g,
    '<a href="$2" target="_blank" rel="noopener">$1</a>'
  );

  // Unordered lists
  text = text.replace(/^[-*] (.+)$/gm, "<li>$1</li>");
  text = text.replace(/(?:<li>.*?<\/li>\n?)+/g, (m) => `<ul>${m}</ul>`);

  // Ordered lists
  text = text.replace(/^\d+\. (.+)$/gm, "<li>$1</li>");
  text = text.replace(/(?:<li>.*?<\/li>\n?)+(?!<\/ul>)/g, (m) =>
    m.includes("<ul") ? m : `<ol>${m}</ol>`
  );

  // Tables
  text = text.replace(
    /^\|(.+)\|\n\|[-:\s|]+\|\n((?:\|.+\|\n?)+)/gm,
    (_, header: string, rows: string) => {
      const hCells = header
        .split("|")
        .filter((c) => c.trim())
        .map((c) => `<th>${c.trim()}</th>`)
        .join("");
      const rCells = rows
        .trim()
        .split("\n")
        .map((r) => {
          const cells = r
            .split("|")
            .filter((c) => c.trim())
            .map((c) => `<td>${c.trim()}</td>`)
            .join("");
          return `<tr>${cells}</tr>`;
        })
        .join("");
      return `<table><thead><tr>${hCells}</tr></thead><tbody>${rCells}</tbody></table>`;
    }
  );

  // Paragraphs
  text = text
    .split(/\n\n+/)
    .map((block) => {
      const trimmed = block.trim();
      if (!trimmed) return "";
      if (/^<(h\d|ul|ol|li|pre|blockquote|hr|table)/.test(trimmed)) {
        return trimmed;
      }
      return `<p>${trimmed.replace(/\n/g, "<br>")}</p>`;
    })
    .join("\n");

  // Restore code blocks
  text = text.replace(/\x00CODE(\d+)\x00/g, (_, idx) => codeBlocks[+idx] || "");

  return text;
}

function esc(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}
```

- [ ] **Step 4: 运行测试验证通过**

```bash
cd webui && npx vitest run src/lib/__tests__/markdown.test.ts
```

Expected: PASS (10 tests)

- [ ] **Step 5: 实现 api.ts**

Create `webui/src/lib/api.ts`:

```ts
import type { Message, StreamEvent } from "../types";

interface HistoryResponse {
  messages: Array<{ role: string; content: string }>;
}

export async function fetchHistory(): Promise<Message[]> {
  try {
    const res = await fetch("/api/chat/history");
    if (!res.ok) return [];
    const data: HistoryResponse = await res.json();
    const messages: Message[] = [];
    let id = 0;
    for (const msg of data.messages || []) {
      const role = msg.role === "user" || msg.role === "assistant" ? msg.role : "tool";
      if (msg.content.trim()) {
        messages.push({ role, content: msg.content, id: `h-${++id}` });
      }
    }
    return messages;
  } catch {
    return [];
  }
}

export async function* streamChat(
  message: string,
  signal?: AbortSignal
): AsyncGenerator<StreamEvent> {
  const response = await fetch("/api/chat/stream", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ message }),
    signal,
  });

  if (!response.ok) {
    yield { type: "error", data: `HTTP ${response.status}: ${response.statusText}` };
    return;
  }

  const reader = response.body!.getReader();
  const decoder = new TextDecoder();
  let buf = "";

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buf += decoder.decode(value, { stream: true });

    const events = buf.split("\n\n");
    buf = events.pop() || "";

    for (const ev of events) {
      const lines = ev.split("\n");
      let eventType = "";
      let data = "";
      for (const ln of lines) {
        if (ln.startsWith("event:")) eventType = ln.slice(6).trim();
        else if (ln.startsWith("data:")) data = ln.slice(5).trim();
      }
      if (!eventType) continue;

      switch (eventType) {
        case "text":
          yield { type: "text", data };
          break;
        case "reasoning":
          yield { type: "reasoning", data };
          break;
        case "tool_call":
          yield { type: "tool_call", data: JSON.parse(data) };
          break;
        case "tool_result":
          yield { type: "tool_result", data: JSON.parse(data) };
          break;
        case "done":
          yield { type: "done" };
          break;
        case "error":
          yield { type: "error", data };
          break;
      }
    }
  }
}

export async function cancelChat(): Promise<void> {
  await fetch("/api/chat/cancel", { method: "POST" }).catch(() => {});
}
```

- [ ] **Step 6: Commit**

```bash
git add webui/src/lib/
git commit -m "feat(webui): add API client and markdown renderer with tests"
```

---

### Task 5: 布局外壳 — TitleBar、ActivityBar、StatusBar

**Files:**
- Create: `webui/src/components/layout/TitleBar.tsx`
- Create: `webui/src/components/layout/ActivityBar.tsx`
- Create: `webui/src/components/layout/StatusBar.tsx`

**Interfaces:**
- Consumes: `Icon` from `common/Icons.tsx`
- Produces: `TitleBar`, `ActivityBar`, `StatusBar` 组件，供 `App.tsx` 使用

- [ ] **Step 1: 创建 TitleBar.tsx**

Create `webui/src/components/layout/TitleBar.tsx`:

```tsx
import { Icon, type IconName } from "../common/Icons";
import type { AppMode } from "../../types";

interface TitleBarProps {
  mode: AppMode;
  onModeChange: (mode: AppMode) => void;
  theme: "dark" | "light";
  onThemeToggle: () => void;
  model?: string;
}

export function TitleBar({ mode, onModeChange, theme, onThemeToggle, model }: TitleBarProps) {
  return (
    <header className="flex items-center gap-3 px-4 h-12 bg-surface-2 border-b border-border shrink-0 select-none">
      {/* Logo */}
      <div className="flex items-center gap-2 shrink-0">
        <div
          className="w-7 h-7 rounded flex items-center justify-center text-white font-bold text-sm"
          style={{ background: "var(--color-primary)" }}
        >
          D
        </div>
        <span className="text-sm font-bold text-content">DTCloud Code Agent</span>
      </div>

      {/* Mode toggle */}
      <div className="flex items-center gap-0.5 bg-base rounded p-0.5 ml-2">
        <button
          onClick={() => onModeChange("build")}
          className={`px-3 py-1 rounded text-xs font-medium transition-colors ${
            mode === "build"
              ? "text-white"
              : "text-muted hover:text-content"
          }`}
          style={mode === "build" ? { background: "var(--color-success)" } : undefined}
        >
          Build
        </button>
        <button
          onClick={() => onModeChange("plan")}
          className={`px-3 py-1 rounded text-xs font-medium transition-colors ${
            mode === "plan"
              ? "text-white"
              : "text-muted hover:text-content"
          }`}
          style={mode === "plan" ? { background: "var(--color-warning)" } : undefined}
        >
          Plan
        </button>
      </div>

      {/* Model badge */}
      {model && (
        <span className="text-xs px-2 py-0.5 rounded bg-surface-3 text-muted shrink-0">
          {model}
        </span>
      )}

      {/* Theme toggle */}
      <button
        onClick={onThemeToggle}
        className="ml-auto p-1.5 rounded text-muted hover:text-content hover:bg-surface-3 transition-colors"
        title="切换主题"
      >
        <Icon name={theme === "dark" ? "sun" : "moon"} size={18} />
      </button>
    </header>
  );
}
```

- [ ] **Step 2: 创建 ActivityBar.tsx**

Create `webui/src/components/layout/ActivityBar.tsx`:

```tsx
import { Icon, type IconName } from "../common/Icons";
import type { SidebarPanel } from "../../types";

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
}

const PANELS: Array<{ id: SidebarPanel; icon: IconName; label: string }> = [
  { id: "explorer", icon: "files", label: "文件" },
  { id: "search", icon: "search", label: "搜索" },
  { id: "git", icon: "git", label: "Git" },
  { id: "skills", icon: "skills", label: "技能" },
  { id: "rules", icon: "rules", label: "规则" },
  { id: "memories", icon: "memories", label: "记忆" },
  { id: "mcp", icon: "mcp", label: "插件" },
  { id: "tools", icon: "tools", label: "工具" },
  { id: "settings", icon: "settings", label: "设置" },
];

export function ActivityBar({ activePanel, onPanelClick }: ActivityBarProps) {
  return (
    <nav className="w-12 bg-surface-2 border-r border-border flex flex-col items-center py-2 gap-1 shrink-0">
      {PANELS.map((panel) => {
        const isActive = activePanel === panel.id;
        return (
          <button
            key={panel.id}
            onClick={() => onPanelClick(panel.id)}
            title={panel.label}
            className={`relative w-12 h-12 flex items-center justify-center rounded transition-colors ${
              isActive
                ? "text-content bg-surface-3"
                : "text-muted hover:text-content hover:bg-surface-3"
            }`}
          >
            {isActive && (
              <span
                className="absolute left-0 top-1.5 bottom-1.5 w-0.5 rounded-r"
                style={{ background: "var(--color-primary)" }}
              />
            )}
            <Icon name={panel.icon} size={24} />
          </button>
        );
      })}
    </nav>
  );
}
```

- [ ] **Step 3: 创建 StatusBar.tsx**

Create `webui/src/components/layout/StatusBar.tsx`:

```tsx
import type { AppMode } from "../../types";

interface StatusBarProps {
  mode: AppMode;
  branch?: string;
  projectDir?: string;
  tokens?: number;
}

export function StatusBar({ mode, branch, projectDir, tokens }: StatusBarProps) {
  const modeColor = mode === "build" ? "var(--color-success)" : "var(--color-warning)";
  const modeLabel = mode === "build" ? "Build" : "Plan";

  return (
    <footer className="flex items-center gap-4 px-4 h-7 bg-surface-2 border-t border-border text-xs text-muted shrink-0">
      <span className="flex items-center gap-1.5">
        <span
          className="inline-block w-2 h-2 rounded-full"
          style={{ background: modeColor, boxShadow: `0 0 6px ${modeColor}` }}
        />
        <span className="text-content-2">{modeLabel}</span>
      </span>
      {branch && (
        <span className="flex items-center gap-1">
          <span>⎇</span>
          <span>{branch}</span>
        </span>
      )}
      {projectDir && <span className="truncate hidden sm:inline">{projectDir}</span>}
      {tokens !== undefined && (
        <span className="ml-auto">tokens: {tokens > 1000 ? `${(tokens / 1000).toFixed(1)}k` : tokens}</span>
      )}
    </footer>
  );
}
```

- [ ] **Step 4: Commit**

```bash
git add webui/src/components/layout/
git commit -m "feat(webui): add TitleBar, ActivityBar, StatusBar with DTCloud brand"
```

---

### Task 6: 聊天组件 — ChatPanel、MessageBubble、InputArea

**Files:**
- Create: `webui/src/hooks/useChat.ts`
- Create: `webui/src/hooks/__tests__/useChat.test.ts`
- Create: `webui/src/components/chat/MessageBubble.tsx`
- Create: `webui/src/components/chat/InputArea.tsx`
- Create: `webui/src/components/chat/ChatPanel.tsx`

**Interfaces:**
- Consumes: `fetchHistory`, `streamChat`, `cancelChat` from `lib/api.ts`；`renderMarkdown` from `lib/markdown.ts`
- Produces: `ChatPanel`（完整聊天面板），`useChat`（聊天状态 hook）

- [ ] **Step 1: 编写 useChat hook 测试**

Create `webui/src/hooks/__tests__/useChat.test.ts`:

```ts
import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, act } from "@testing-library/react";
import { useChat } from "../useChat";

vi.mock("../../lib/api", () => ({
  fetchHistory: vi.fn().mockResolvedValue([]),
  streamChat: vi.fn(),
  cancelChat: vi.fn().mockResolvedValue(undefined),
}));

describe("useChat", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("initializes with empty messages", () => {
    const { result } = renderHook(() => useChat());
    expect(result.current.messages).toEqual([]);
    expect(result.current.streaming).toBe(false);
  });

  it("formatElapsed produces MM:SS", () => {
    const { result } = renderHook(() => useChat());
    expect(result.current.formatElapsed(0)).toBe("00:00");
    expect(result.current.formatElapsed(65)).toBe("01:05");
    expect(result.current.formatElapsed(3661)).toBe("61:01");
  });
});
```

- [ ] **Step 2: 运行测试验证失败**

```bash
cd webui && npx vitest run src/hooks/__tests__/useChat.test.ts
```

Expected: FAIL — `useChat` not found

- [ ] **Step 3: 实现 useChat hook**

Create `webui/src/hooks/useChat.ts`:

```tsx
import { useState, useRef, useCallback, useEffect } from "react";
import { fetchHistory, streamChat, cancelChat } from "../lib/api";
import type { Message, ToolAnnotation } from "../types";

export function useChat() {
  const [messages, setMessages] = useState<Message[]>([]);
  const [streaming, setStreaming] = useState(false);
  const [currentAssistant, setCurrentAssistant] = useState("");
  const [toolAnnotations, setToolAnnotations] = useState<ToolAnnotation[]>([]);
  const [elapsed, setElapsed] = useState(0);
  const abortRef = useRef<AbortController | null>(null);
  const msgId = useRef(0);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const startTimeRef = useRef(0);

  const stopTimer = useCallback(() => {
    if (timerRef.current !== null) {
      clearInterval(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const startTimer = useCallback(() => {
    startTimeRef.current = Date.now();
    setElapsed(0);
    stopTimer();
    timerRef.current = setInterval(() => {
      setElapsed(Math.floor((Date.now() - startTimeRef.current) / 1000));
    }, 1000);
  }, [stopTimer]);

  const formatElapsed = useCallback((seconds: number): string => {
    const m = Math.floor(seconds / 60);
    const s = seconds % 60;
    return `${m.toString().padStart(2, "0")}:${s.toString().padStart(2, "0")}`;
  }, []);

  const loadHistory = useCallback(async () => {
    const history = await fetchHistory();
    if (history.length > 0) {
      msgId.current = history.length;
      setMessages(history);
    }
  }, []);

  useEffect(() => {
    loadHistory();
    return () => stopTimer();
  }, [loadHistory, stopTimer]);

  const send = useCallback(
    async (text: string) => {
      if (streaming || !text.trim()) return;

      const userMsg: Message = {
        role: "user",
        content: text,
        id: `u-${++msgId.current}`,
      };
      setMessages((prev) => [...prev, userMsg]);
      setStreaming(true);
      setCurrentAssistant("");
      setToolAnnotations([]);
      startTimer();

      let assistantText = "";
      const assistantId = `a-${++msgId.current}`;
      const annotations: ToolAnnotation[] = [];
      const abortController = new AbortController();
      abortRef.current = abortController;

      try {
        for await (const event of streamChat(text, abortController.signal)) {
          switch (event.type) {
            case "text":
              assistantText += event.data;
              setCurrentAssistant(assistantText);
              break;
            case "tool_call":
              annotations.push({ label: event.data.name, type: "call" });
              setToolAnnotations([...annotations]);
              break;
            case "tool_result":
              annotations.push({
                label: event.data.name,
                type: "result",
                success: event.data.success,
              });
              setToolAnnotations([...annotations]);
              break;
            case "done":
              if (assistantText.trim()) {
                setMessages((prev) => [
                  ...prev,
                  { role: "assistant", content: assistantText, id: assistantId },
                ]);
              }
              setCurrentAssistant("");
              setToolAnnotations([]);
              setStreaming(false);
              abortRef.current = null;
              stopTimer();
              break;
            case "error":
              setMessages((prev) => [
                ...prev,
                { role: "assistant", content: `错误: ${event.data}`, id: `e-${++msgId.current}` },
              ]);
              setStreaming(false);
              abortRef.current = null;
              stopTimer();
              break;
          }
        }
      } catch (e) {
        if ((e as Error).name === "AbortError") return;
        setMessages((prev) => [
          ...prev,
          { role: "assistant", content: `错误: ${e}`, id: `e-${++msgId.current}` },
        ]);
        setStreaming(false);
        abortRef.current = null;
        stopTimer();
      }
    },
    [streaming, startTimer, stopTimer]
  );

  const stop = useCallback(async () => {
    await cancelChat();
    if (abortRef.current) {
      abortRef.current.abort();
      abortRef.current = null;
    }
    stopTimer();
    setStreaming(false);
    if (currentAssistant.trim()) {
      setMessages((prev) => [
        ...prev,
        {
          role: "assistant",
          content: currentAssistant + "\n\n*[已取消]*",
          id: `a-${++msgId.current}`,
        },
      ]);
    }
    setCurrentAssistant("");
    setToolAnnotations([]);
  }, [currentAssistant, stopTimer]);

  return {
    messages,
    streaming,
    currentAssistant,
    toolAnnotations,
    elapsed,
    formatElapsed,
    send,
    stop,
  };
}
```

- [ ] **Step 4: 运行测试验证通过**

```bash
cd webui && npx vitest run src/hooks/__tests__/useChat.test.ts
```

Expected: PASS (2 tests)

- [ ] **Step 5: 创建 MessageBubble.tsx**

Create `webui/src/components/chat/MessageBubble.tsx`:

```tsx
import type { Message } from "../../types";
import { renderMarkdown } from "../../lib/markdown";

interface Props {
  message: Message;
}

export function MessageBubble({ message }: Props) {
  const isUser = message.role === "user";
  const isTool = message.role === "tool";

  if (isTool) {
    return (
      <div className="flex justify-start">
        <div className="text-xs rounded px-3 py-2 max-w-[80%] font-mono"
          style={{
            background: "rgba(40, 167, 69, 0.15)",
            color: "var(--color-success)",
          }}
        >
          {message.content}
        </div>
      </div>
    );
  }

  return (
    <div className={`flex ${isUser ? "justify-end" : "justify-start"}`}>
      <div
        className={`rounded-lg px-4 py-3 max-w-[80%] ${
          isUser ? "text-white" : "text-content"
        }`}
        style={{
          background: isUser ? "var(--color-primary)" : "var(--bg-secondary)",
        }}
      >
        {isUser ? (
          <p className="whitespace-pre-wrap">{message.content}</p>
        ) : (
          <div
            className="md-content max-w-none"
            dangerouslySetInnerHTML={{ __html: renderMarkdown(message.content) }}
          />
        )}
      </div>
    </div>
  );
}
```

- [ ] **Step 6: 创建 InputArea.tsx**

Create `webui/src/components/chat/InputArea.tsx`:

```tsx
import { useState, useRef, useEffect } from "react";
import { Icon } from "../common/Icons";

interface Props {
  onSend: (text: string) => void;
  onStop: () => void;
  streaming: boolean;
}

export function InputArea({ onSend, onStop, streaming }: Props) {
  const [text, setText] = useState("");
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const ta = textareaRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = Math.min(ta.scrollHeight, 200) + "px";
  }, [text]);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (text.trim() && !streaming) {
      onSend(text.trim());
      setText("");
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      handleSubmit(e);
    }
  };

  return (
    <form
      onSubmit={handleSubmit}
      className="flex gap-2 p-3 bg-surface border-t border-border shrink-0"
    >
      <textarea
        ref={textareaRef}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={handleKeyDown}
        placeholder="输入消息... (Shift+Enter 换行)"
        disabled={streaming}
        rows={1}
        className="flex-1 px-4 py-2.5 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary transition-colors disabled:opacity-50 resize-none min-h-[40px] max-h-[200px]"
      />
      {streaming ? (
        <button
          type="button"
          onClick={onStop}
          className="px-4 py-2.5 text-white rounded text-sm font-medium transition-colors shrink-0 flex items-center gap-1.5"
          style={{ background: "var(--color-danger)" }}
        >
          <Icon name="stop" size={16} />
          停止
        </button>
      ) : (
        <button
          type="submit"
          disabled={!text.trim()}
          className="px-4 py-2.5 text-white rounded text-sm font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed shrink-0 flex items-center gap-1.5"
          style={{ background: "var(--color-primary)" }}
        >
          <Icon name="send" size={16} />
          发送
        </button>
      )}
    </form>
  );
}
```

- [ ] **Step 7: 创建 ChatPanel.tsx**

Create `webui/src/components/chat/ChatPanel.tsx`:

```tsx
import { useRef, useEffect } from "react";
import { useChat } from "../../hooks/useChat";
import { MessageBubble } from "./MessageBubble";
import { InputArea } from "./InputArea";
import { Icon } from "../common/Icons";
import { renderMarkdown } from "../../lib/markdown";

export function ChatPanel() {
  const {
    messages,
    streaming,
    currentAssistant,
    toolAnnotations,
    elapsed,
    formatElapsed,
    send,
    stop,
  } = useChat();

  const chatRef = useRef<HTMLDivElement>(null);

  const scrollToBottom = () => {
    setTimeout(() => {
      if (chatRef.current) {
        chatRef.current.scrollTop = chatRef.current.scrollHeight;
      }
    }, 10);
  };

  useEffect(() => {
    scrollToBottom();
  }, [messages, currentAssistant, toolAnnotations]);

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full">
      {/* Panel header */}
      <div className="flex items-center gap-2 px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="chat" size={16} className="text-primary" />
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">
          AI Chat
        </span>
      </div>

      {/* Messages */}
      <div ref={chatRef} className="flex-1 overflow-y-auto px-4 py-3 space-y-3">
        {messages.map((msg) => (
          <MessageBubble key={msg.id} message={msg} />
        ))}

        {streaming && (
          <div className="flex flex-col gap-2">
            <div className="flex items-center gap-2 text-xs text-muted px-1">
              <span
                className="inline-block w-2 h-2 rounded-full animate-pulse"
                style={{ background: "var(--color-success)" }}
              />
              <span>思考中 {formatElapsed(elapsed)}</span>
            </div>
            {toolAnnotations.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {toolAnnotations.map((a, i) => (
                  <span
                    key={i}
                    className="text-xs px-2 py-0.5 rounded font-mono"
                    style={{
                      color: a.type === "result" && !a.success ? "var(--color-danger)" : "var(--color-success)",
                      background: a.type === "result" && !a.success ? "rgba(220,53,69,0.15)" : "rgba(40,167,69,0.15)",
                    }}
                  >
                    {a.type === "call" ? "▶" : a.success === false ? "✗" : "✓"} {a.label}
                  </span>
                ))}
              </div>
            )}
            {currentAssistant && (
              <div className="rounded-lg px-4 py-3 max-w-[80%] self-start bg-surface-2">
                <div
                  className="md-content max-w-none text-content"
                  dangerouslySetInnerHTML={{ __html: renderMarkdown(currentAssistant) }}
                />
              </div>
            )}
          </div>
        )}

        {messages.length === 0 && !streaming && (
          <div className="flex items-center justify-center h-full text-muted text-sm">
            <div className="text-center space-y-2">
              <div
                className="w-12 h-12 rounded-full mx-auto flex items-center justify-center text-white font-bold text-xl"
                style={{ background: "var(--color-primary)" }}
              >
                D
              </div>
              <div>发送消息开始对话</div>
            </div>
          </div>
        )}
      </div>

      <InputArea onSend={send} onStop={stop} streaming={streaming} />
    </div>
  );
}
```

- [ ] **Step 8: Commit**

```bash
git add webui/src/hooks/ webui/src/components/chat/
git commit -m "feat(webui): add ChatPanel, MessageBubble, InputArea with useChat hook"
```

---

### Task 7: 辅助组件 — ErrorBoundary、LoadingSkeleton

**Files:**
- Create: `webui/src/components/common/ErrorBoundary.tsx`
- Create: `webui/src/components/common/LoadingSkeleton.tsx`

**Interfaces:**
- Produces: `ErrorBoundary`（包裹 App），`LoadingSkeleton`（加载占位）

- [ ] **Step 1: 创建 ErrorBoundary.tsx**

Create `webui/src/components/common/ErrorBoundary.tsx`:

```tsx
import { Component, type ReactNode } from "react";

interface Props {
  children: ReactNode;
}

interface State {
  hasError: boolean;
  error?: Error;
}

export class ErrorBoundary extends Component<Props, State> {
  state: State = { hasError: false };

  static getDerivedStateFromError(error: Error): State {
    return { hasError: true, error };
  }

  handleReload = () => {
    window.location.reload();
  };

  render() {
    if (this.state.hasError) {
      return (
        <div className="flex items-center justify-center h-full p-8">
          <div className="text-center space-y-4 max-w-md">
            <div
              className="w-16 h-16 rounded-full mx-auto flex items-center justify-center"
              style={{ background: "rgba(220,53,69,0.15)" }}
            >
              <svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="var(--color-danger)" strokeWidth={2}>
                <circle cx="12" cy="12" r="10" />
                <line x1="12" y1="8" x2="12" y2="12" />
                <line x1="12" y1="16" x2="12.01" y2="16" />
              </svg>
            </div>
            <h2 className="text-lg font-bold text-content">出错了</h2>
            <p className="text-sm text-muted">
              {this.state.error?.message || "发生了未知错误"}
            </p>
            <button
              onClick={this.handleReload}
              className="px-4 py-2 text-white rounded text-sm font-medium"
              style={{ background: "var(--color-primary)" }}
            >
              重新加载
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}
```

- [ ] **Step 2: 创建 LoadingSkeleton.tsx**

Create `webui/src/components/common/LoadingSkeleton.tsx`:

```tsx
import { Icon } from "./Icons";

interface Props {
  message?: string;
}

export function LoadingSkeleton({ message = "加载中..." }: Props) {
  return (
    <div className="flex items-center justify-center h-full p-8">
      <div className="flex items-center gap-3 text-muted text-sm">
        <Icon name="loading" size={20} className="animate-spin" />
        <span>{message}</span>
      </div>
    </div>
  );
}
```

- [ ] **Step 3: Commit**

```bash
git add webui/src/components/common/ErrorBoundary.tsx webui/src/components/common/LoadingSkeleton.tsx
git commit -m "feat(webui): add ErrorBoundary and LoadingSkeleton components"
```

---

### Task 8: App 根组件 — 5 区布局组装

**Files:**
- Create: `webui/src/App.tsx`
- Delete: `webui/src/app.tsx` (旧 Preact 入口)
- Delete: `webui/src/components/Chat.tsx` (旧)
- Delete: `webui/src/components/Message.tsx` (旧)
- Delete: `webui/src/components/InputArea.tsx` (旧)
- Delete: `webui/src/api.ts` (旧)

**Interfaces:**
- Consumes: `TitleBar`, `ActivityBar`, `StatusBar`, `ChatPanel`, `ErrorBoundary`
- Produces: 完整的 5 区 IDE 布局 App

- [ ] **Step 1: 创建 App.tsx**

Create `webui/src/App.tsx`:

```tsx
import { useState, useEffect } from "react";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { ChatPanel } from "./components/chat/ChatPanel";
import { useTheme } from "./hooks/useTheme";
import type { SidebarPanel, AppMode } from "./types";

export function App() {
  const [mode, setMode] = useState<AppMode>("build");
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanel | null>("explorer");
  const { theme, toggleTheme } = useTheme();

  const handlePanelClick = (panel: SidebarPanel) => {
    setActiveSidebar((prev) => (prev === panel ? null : panel));
  };

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey) {
        if (e.key === "b") {
          e.preventDefault();
          setActiveSidebar((prev) => (prev ? null : "explorer"));
        }
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, []);

  return (
    <ErrorBoundary>
      <div className="flex flex-col h-full">
        <TitleBar
          mode={mode}
          onModeChange={setMode}
          theme={theme}
          onThemeToggle={toggleTheme}
          model="DeepSeek"
        />

        <div className="flex flex-1 min-h-0">
          <ActivityBar activePanel={activeSidebar} onPanelClick={handlePanelClick} />

          {/* Sidebar */}
          {activeSidebar && (
            <aside className="w-60 bg-surface border-r border-border shrink-0 overflow-y-auto">
              <SidebarContent panel={activeSidebar} />
            </aside>
          )}

          {/* Editor area placeholder */}
          <main className="flex flex-1 min-w-0 flex-col">
            <div className="flex-1 flex items-center justify-center bg-base text-muted text-sm">
              <div className="text-center space-y-2">
                <div
                  className="w-12 h-12 rounded mx-auto flex items-center justify-center text-white font-bold text-xl"
                  style={{ background: "var(--color-primary)" }}
                >
                  D
                </div>
                <div>DTCloud Code Agent</div>
                <div className="text-xs">编辑器将在计划 2 中实现</div>
              </div>
            </div>
          </main>

          {/* AI Chat Panel */}
          <aside className="w-96 bg-surface border-l border-border shrink-0 min-w-0">
            <ChatPanel />
          </aside>
        </div>

        <StatusBar mode={mode} />
      </div>
    </ErrorBoundary>
  );
}

function SidebarContent({ panel }: { panel: SidebarPanel }) {
  return (
    <div className="p-3">
      <h2 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">
        {panel}
      </h2>
      <p className="text-xs text-muted">
        此面板将在后续计划中实现。
      </p>
    </div>
  );
}
```

- [ ] **Step 2: 创建 useTheme hook**

Create `webui/src/hooks/useTheme.ts`:

```ts
import { useState, useCallback, useEffect } from "react";

type Theme = "dark" | "light";

export function useTheme() {
  const [theme, setTheme] = useState<Theme>(() => {
    const saved = localStorage.getItem("dtcloud-theme") as Theme | null;
    return saved || "dark";
  });

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    localStorage.setItem("dtcloud-theme", theme);
  }, [theme]);

  const toggleTheme = useCallback(() => {
    setTheme((prev) => (prev === "dark" ? "light" : "dark"));
  }, []);

  return { theme, toggleTheme };
}
```

- [ ] **Step 3: 删除旧文件**

```bash
cd /home/nebula-dell/codes/dtcloud_code_agent
rm -f webui/src/app.tsx webui/src/components/Chat.tsx webui/src/components/Message.tsx webui/src/components/InputArea.tsx webui/src/api.ts webui/src/index.css
```

- [ ] **Step 4: 类型检查**

```bash
cd webui && npx tsc --noEmit
```

Expected: 无错误

- [ ] **Step 5: 运行全部测试**

```bash
cd webui && npx vitest run
```

Expected: 全部 PASS

- [ ] **Step 6: 构建验证**

```bash
cd webui && npm run build
```

Expected: 构建成功

- [ ] **Step 7: Commit**

```bash
cd /home/nebula-dell/codes/dtcloud_code_agent
git add -A webui/
git commit -m "feat(webui): assemble 5-zone IDE layout with DTCloud brand, remove old Preact files"
```

---

## Self-Review Checklist

完成所有任务后验证：

- [ ] `npx tsc --noEmit` 通过
- [ ] `npx vitest run` 全部通过
- [ ] `npm run build` 构建成功
- [ ] `npm run dev` 启动后显示 5 区布局
- [ ] 标题栏显示 DTCloud 紫蓝品牌色和 Logo
- [ ] 活动栏图标可切换，选中态紫色指示器
- [ ] 聊天面板可发送/接收消息
- [ ] 流式输出正常显示
- [ ] 工具调用标签正常渲染
- [ ] 停止按钮可中断流式
- [ ] 主题切换正常（暗色/亮色）
- [ ] 无残留 Preact 引用
