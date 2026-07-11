# DTCloud 桌面端 React 重建 — 计划 2

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将桌面端从 Vue 3 重建为 React 18，保留 Tauri Rust 后端不变，实现 P0-P1 组件（核心 IDE 功能）。

**Architecture:** 替换 Vue 前端层为 React 18 + Vite + Tailwind，复用计划 1 的设计令牌。桌面端通过 Tauri invoke() 调用 55 个 Rust 命令、listen() 监听 2 个事件（chat-event、terminal-output）。

**Tech Stack:** React 18, TypeScript 5, Vite 5, Tailwind CSS 3, Monaco Editor, xterm.js, @tauri-apps/api v2

## Global Constraints

- Tauri Rust 后端完全不变，仅前端层重写
- Vite 端口必须 1420（tauri.conf.json 的 devUrl 对齐）
- `decorations: false` → TitleBar 需自绘窗口控制 + `data-tauri-drag-region`
- Tauri 参数 camelCase ↔ Rust snake_case 自动转换（`oldPath` → `old_path`）
- 设计令牌引用 `../../packages/design-tokens/globals.css`
- 删除所有 Vue 文件和 `@vitejs/plugin-vue` 依赖
- 保留 `desktop/src-tauri/` 完全不变

---

## File Structure

```
desktop/
├── package.json              # 更新：React 替代 Vue
├── tsconfig.json             # 更新：jsxImportSource: react
├── vite.config.ts            # 更新：plugin-react，端口 1420
├── index.html                # 不变
├── postcss.config.js         # 新建
├── tailwind.config.js        # 新建（引用 design-tokens）
├── src/
│   ├── main.tsx              # 新建：React 入口
│   ├── App.tsx               # 新建：5 区布局
│   ├── styles.css            # 更新：引用 design-tokens
│   ├── types/
│   │   └── index.ts          # 新建
│   ├── lib/
│   │   ├── tauri.ts          # 新建：Tauri API 封装
│   │   ├── markdown.ts       # 新建（同 webui）
│   │   └── utils.ts          # 新建：getFileIcon, getLanguage 等
│   ├── hooks/
│   │   ├── useChat.ts        # 新建：Tauri 事件驱动聊天
│   │   ├── useTheme.ts       # 新建（同 webui）
│   │   └── useTerminal.ts    # 新建：xterm + Tauri PTY
│   └── components/
│       ├── common/
│       │   ├── Icons.tsx     # 新建（同 webui）
│       │   ├── ErrorBoundary.tsx
│       │   └── LoadingSkeleton.tsx
│       ├── layout/
│       │   ├── TitleBar.tsx  # 含窗口控制
│       │   ├── ActivityBar.tsx
│       │   └── StatusBar.tsx
│       ├── editor/
│       │   └── CodeEditor.tsx  # Monaco + 多 Tab
│       ├── chat/
│       │   ├── ChatPanel.tsx
│       │   ├── MessageBubble.tsx
│       │   ├── InputArea.tsx
│       │   └── ContextPicker.tsx
│       └── panels/
│           ├── FileExplorer.tsx
│           ├── TerminalPanel.tsx
│           ├── GitPanel.tsx
│           ├── SearchPanel.tsx
│           └── CommandPalette.tsx
```

---

### Task 1: 基础设施迁移 — Vue → React

**Files:**
- Modify: `desktop/package.json`
- Modify: `desktop/tsconfig.json`（如不存在则创建）
- Modify: `desktop/vite.config.ts`
- Modify: `desktop/src/styles.css`
- Create: `desktop/postcss.config.js`
- Create: `desktop/tailwind.config.js`
- Create: `desktop/src/main.tsx`
- Create: `desktop/src/types/index.ts`
- Create: `desktop/src/lib/markdown.ts`
- Create: `desktop/src/lib/utils.ts`

**Interfaces:**
- Produces: React 18 环境、Tailwind 引用设计令牌、类型定义、工具函数

- [ ] **Step 1: 更新 package.json**

Replace `desktop/package.json`:

```json
{
  "name": "dtcloud-code-desktop",
  "private": true,
  "version": "0.2.0",
  "type": "module",
  "scripts": {
    "dev": "vite",
    "build": "tsc --noEmit && vite build",
    "preview": "vite preview",
    "tauri": "tauri"
  },
  "dependencies": {
    "react": "^18.3.1",
    "react-dom": "^18.3.1",
    "@tauri-apps/api": "^2.0.0",
    "@tauri-apps/plugin-fs": "^2.0.0",
    "@tauri-apps/plugin-dialog": "^2.0.0",
    "@tauri-apps/plugin-shell": "^2.0.0",
    "monaco-editor": "^0.50.0",
    "xterm": "^5.3.0",
    "xterm-addon-fit": "^0.8.0"
  },
  "devDependencies": {
    "@tauri-apps/cli": "^2.0.0",
    "@types/react": "^18.3.0",
    "@types/react-dom": "^18.3.0",
    "@vitejs/plugin-react": "^4.3.0",
    "autoprefixer": "^10.4.20",
    "postcss": "^8.4.47",
    "tailwindcss": "^3.4.19",
    "typescript": "^5.6.0",
    "vite": "^5.4.0"
  }
}
```

- [ ] **Step 2: 创建/更新 tsconfig.json**

Create/replace `desktop/tsconfig.json`:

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
    "baseUrl": ".",
    "paths": {
      "@/*": ["./src/*"]
    }
  },
  "include": ["src"]
}
```

- [ ] **Step 3: 更新 vite.config.ts**

Replace `desktop/vite.config.ts`:

```ts
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "path";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  resolve: {
    alias: {
      "@": resolve(__dirname, "src"),
    },
  },
  server: {
    port: 1420,
    strictPort: true,
  },
  envPrefix: ["VITE_", "TAURI_"],
  build: {
    target: "esnext",
    minify: "esbuild",
    sourcemap: false,
    rollupOptions: {
      output: {
        manualChunks: {
          monaco: ["monaco-editor"],
          vendor: ["react", "react-dom"],
        },
      },
    },
  },
});
```

- [ ] **Step 4: 创建 postcss.config.js**

Create `desktop/postcss.config.js`:

```js
export default {
  plugins: {
    tailwindcss: {},
    autoprefixer: {},
  },
};
```

- [ ] **Step 5: 创建 tailwind.config.js**

Create `desktop/tailwind.config.js`:

```js
import dtcloudConfig from "../packages/design-tokens/tailwind.config";

/** @type {import('tailwindcss').Config} */
export default {
  ...dtcloudConfig,
  content: ["./index.html", "./src/**/*.{jsx,tsx}", "./src/App.tsx"],
};
```

- [ ] **Step 6: 更新 styles.css**

Replace `desktop/src/styles.css` — 内容与 `webui/src/styles.css` 相同（引用 design-tokens + Tailwind 指令 + md-content 样式 + scrollbar）。复制 `webui/src/styles.css` 的全部内容，但修改 import 路径为：

```css
@import "../../packages/design-tokens/globals.css";
```

其余内容与 webui/src/styles.css 完全一致。

- [ ] **Step 7: 创建 main.tsx**

Create `desktop/src/main.tsx`:

```tsx
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./styles.css";

const savedTheme = localStorage.getItem("dtcloud-theme") || "dark";
document.documentElement.setAttribute("data-theme", savedTheme);

createRoot(document.getElementById("app")!).render(
  <StrictMode>
    <App />
  </StrictMode>
);
```

- [ ] **Step 8: 创建 types/index.ts**

Create `desktop/src/types/index.ts`:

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

export interface FileNode {
  name: string;
  path: string;
  is_dir: boolean;
  children?: FileNode[];
}

export interface EditorTab {
  path: string;
  name: string;
  content: string;
  dirty: boolean;
  language: string;
}

export interface ChatEvent {
  event_type: "text" | "tool_call" | "tool_result" | "done" | "error";
  data: string;
}

export interface GitInfo {
  branch: string;
  commits: Array<{ hash: string; message: string; author: string; date: string }>;
}

export interface SearchResult {
  path: string;
  line: number;
  column: number;
  match: string;
  context: string;
}
```

- [ ] **Step 9: 创建 lib/markdown.ts**

从 `webui/src/lib/markdown.ts` 完整复制到 `desktop/src/lib/markdown.ts`（内容完全一致）。

- [ ] **Step 10: 创建 lib/utils.ts**

Create `desktop/src/lib/utils.ts`:

```ts
export function getFileIcon(name: string, isDir: boolean): string {
  if (isDir) return "📁";
  const ext = name.split(".").pop()?.toLowerCase();
  const icons: Record<string, string> = {
    py: "🐍", rs: "🦀", ts: "📘", tsx: "📘", js: "📙", jsx: "📙",
    json: "📋", css: "🎨", html: "🌐", vue: "💚", md: "📝", toml: "⚙️",
    xml: "📄", csv: "📊", sql: "🗄️", sh: "💥", yml: " YAML", yaml: " YAML",
  };
  return icons[ext || ""] || "📄";
}

export function getLanguage(path: string): string {
  const ext = path.split(".").pop()?.toLowerCase();
  const langs: Record<string, string> = {
    py: "python", rs: "rust", ts: "typescript", tsx: "typescript",
    js: "javascript", jsx: "javascript", json: "json", css: "css",
    html: "html", vue: "html", md: "markdown", xml: "xml", sh: "shell",
    toml: "ini", yml: "yaml", yaml: "yaml", sql: "sql",
  };
  return langs[ext || ""] || "plaintext";
}

export function formatTime(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = seconds % 60;
  return `${m.toString().padStart(2, "0")}:${s.toString().padStart(2, "0")}`;
}

export function truncate(text: string, maxLen: number): string {
  if (text.length <= maxLen) return text;
  return text.slice(0, maxLen) + "...";
}

export function debounce<T extends (...args: any[]) => void>(fn: T, delay: number): (...args: Parameters<T>) => void {
  let timer: ReturnType<typeof setTimeout> | null = null;
  return (...args: Parameters<T>) => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => fn(...args), delay);
  };
}
```

- [ ] **Step 11: 创建 App.tsx 占位**

Create `desktop/src/App.tsx`（临时占位，Task 10 替换）:

```tsx
export function App() {
  return (
    <div className="flex items-center justify-center h-full text-muted">
      <div className="text-center">
        <div className="w-12 h-12 rounded mx-auto flex items-center justify-center text-white font-bold text-xl mb-2"
          style={{ background: "var(--color-primary)" }}>
          D
        </div>
        <p>DTCloud Code Agent — 桌面端重建中</p>
      </div>
    </div>
  );
}
```

- [ ] **Step 12: 安装依赖并删除旧 Vue 文件**

```bash
cd desktop
rm -rf node_modules package-lock.json
rm -f src/App.vue src/main.ts
rm -rf src/components  # 删除所有 .vue 组件
npm install
```

- [ ] **Step 13: 验证**

```bash
cd desktop && npx tsc --noEmit
```

Expected: 0 errors

- [ ] **Step 14: Commit**

```bash
cd /home/nebula-dell/codes/dtcloud_code_agent
git add desktop/
git commit -m "feat(desktop): migrate Vue to React 18 infrastructure, remove Vue files"
```

---

### Task 2: Tauri API 封装层

**Files:**
- Create: `desktop/src/lib/tauri.ts`

**Interfaces:**
- Produces: 所有 Tauri invoke 命令的类型安全封装，供所有组件使用

- [ ] **Step 1: 创建 tauri.ts**

Create `desktop/src/lib/tauri.ts`:

```ts
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { FileNode, GitInfo, SearchResult, ChatEvent } from "../types";

// ── File Operations ──
export const tauriListDirectory = (path: string) =>
  invoke<FileNode[]>("list_directory", { path });

export const tauriReadFile = (path: string) =>
  invoke<string>("read_file", { path });

export const tauriWriteFile = (path: string, content: string) =>
  invoke<void>("write_file", { path, content });

export const tauriDeleteFile = (path: string) =>
  invoke<void>("delete_file", { path });

export const tauriRenameFile = (oldPath: string, newPath: string) =>
  invoke<void>("rename_file", { oldPath, newPath });

export const tauriSearchFiles = (rootPath: string, query: string) =>
  invoke<FileNode[]>("search_files", { rootPath, query });

export const tauriGetProjectPath = () =>
  invoke<string>("get_project_path");

// ── Chat ──
export const tauriChatSend = (message: string) =>
  invoke<void>("chat_send", { message });

export const tauriChatCancel = () =>
  invoke<void>("chat_cancel");

export const tauriChatHistory = () =>
  invoke<Array<{ role: string; content: string }>>("chat_history");

// ── Terminal ──
export const tauriTerminalCreate = (cwd?: string) =>
  invoke<number>("terminal_create", { cwd: cwd ?? null });

export const tauriTerminalWrite = (id: number, data: string) =>
  invoke<void>("terminal_write", { id, data });

export const tauriTerminalResize = (id: number, cols: number, rows: number) =>
  invoke<void>("terminal_resize", { id, cols, rows });

export const tauriTerminalKill = (id: number) =>
  invoke<void>("terminal_kill", { id });

// ── Git ──
export const tauriGitInfo = () =>
  invoke<GitInfo>("git_info");

export const tauriGitCommit = (message: string) =>
  invoke<void>("git_commit", { message });

// ── Code Completion ──
export const tauriCodeCompletion = (
  filePath: string, prefix: string, suffix: string, language: string
) =>
  invoke<string>("code_completion", { filePath, prefix, suffix, language });

// ── Global Search ──
export const tauriGlobalSearch = (
  rootPath: string, query: string, caseSensitive: boolean, regexMode: boolean
) =>
  invoke<SearchResult[]>("global_search", { rootPath, query, caseSensitive, regexMode });

// ── Event Listeners ──
export function onChatEvent(handler: (event: ChatEvent) => void): Promise<UnlistenFn> {
  return listen<ChatEvent>("chat-event", (e) => handler(e.payload));
}

export function onTerminalOutput(handler: (data: { id: number; data: string }) => void): Promise<UnlistenFn> {
  return listen<{ id: number; data: string }>("terminal-output", (e) => handler(e.payload));
}

// ── Window Controls ──
export const windowMinimize = () => getCurrentWindow().minimize();
export const windowToggleMaximize = () => getCurrentWindow().toggleMaximize();
export const windowClose = () => getCurrentWindow().close();
```

- [ ] **Step 2: Commit**

```bash
git add desktop/src/lib/tauri.ts
git commit -m "feat(desktop): add typed Tauri API wrapper layer"
```

---

### Task 3: 公共组件 — Icons、ErrorBoundary、LoadingSkeleton

**Files:**
- Create: `desktop/src/components/common/Icons.tsx`
- Create: `desktop/src/components/common/ErrorBoundary.tsx`
- Create: `desktop/src/components/common/LoadingSkeleton.tsx`

**Interfaces:**
- Produces: 与 webui 相同的公共组件

- [ ] **Step 1: 复制 Icons.tsx**

从 `webui/src/components/common/Icons.tsx` 完整复制到 `desktop/src/components/common/Icons.tsx`。

- [ ] **Step 2: 复制 ErrorBoundary.tsx**

从 `webui/src/components/common/ErrorBoundary.tsx` 完整复制。

- [ ] **Step 3: 复制 LoadingSkeleton.tsx**

从 `webui/src/components/common/LoadingSkeleton.tsx` 完整复制。

- [ ] **Step 4: Commit**

```bash
git add desktop/src/components/common/
git commit -m "feat(desktop): add Icons, ErrorBoundary, LoadingSkeleton"
```

---

### Task 4: 布局组件 — TitleBar（含窗口控制）、ActivityBar、StatusBar

**Files:**
- Create: `desktop/src/components/layout/TitleBar.tsx`
- Create: `desktop/src/components/layout/ActivityBar.tsx`
- Create: `desktop/src/components/layout/StatusBar.tsx`
- Create: `desktop/src/hooks/useTheme.ts`

**Interfaces:**
- Consumes: `Icon` from `common/Icons.tsx`；`windowMinimize/windowToggleMaximize/windowClose` from `lib/tauri.ts`
- Produces: `TitleBar`（含 `data-tauri-drag-region` + 窗口控制按钮）、`ActivityBar`、`StatusBar`

- [ ] **Step 1: 创建 useTheme.ts**

从 `webui/src/hooks/useTheme.ts` 完整复制到 `desktop/src/hooks/useTheme.ts`。

- [ ] **Step 2: 创建 TitleBar.tsx**

Create `desktop/src/components/layout/TitleBar.tsx`:

```tsx
import { useState, useEffect } from "react";
import { Icon } from "../common/Icons";
import { useTheme } from "../../hooks/useTheme";
import {
  windowMinimize,
  windowToggleMaximize,
  windowClose,
  tauriGetProjectPath,
} from "../../lib/tauri";
import type { AppMode } from "../../types";

interface TitleBarProps {
  mode: AppMode;
  onModeChange: (mode: AppMode) => void;
  model?: string;
}

export function TitleBar({ mode, onModeChange, model }: TitleBarProps) {
  const { theme, toggleTheme } = useTheme();
  const [projectName, setProjectName] = useState("");

  useEffect(() => {
    tauriGetProjectPath()
      .then((p) => {
        const parts = p.split("/");
        setProjectName(parts[parts.length - 1] || p);
      })
      .catch(() => {});
  }, []);

  return (
    <header
      className="flex items-center gap-3 px-4 h-12 bg-surface-2 border-b border-border shrink-0 select-none"
      data-tauri-drag-region
    >
      {/* Logo */}
      <div className="flex items-center gap-2 shrink-0" data-tauri-drag-region>
        <div
          className="w-7 h-7 rounded flex items-center justify-center text-white font-bold text-sm"
          style={{ background: "var(--color-primary)" }}
        >
          D
        </div>
        <span className="text-sm font-bold text-content" data-tauri-drag-region>
          DTCloud Code Agent
        </span>
        {projectName && (
          <span className="text-xs text-muted" data-tauri-drag-region>
            — {projectName}
          </span>
        )}
      </div>

      {/* Mode toggle */}
      <div className="flex items-center gap-0.5 bg-base rounded p-0.5 ml-2">
        <button
          onClick={() => onModeChange("build")}
          className={`px-3 py-1 rounded text-xs font-medium transition-colors ${
            mode === "build" ? "text-white" : "text-muted hover:text-content"
          }`}
          style={mode === "build" ? { background: "var(--color-success)" } : undefined}
        >
          Build
        </button>
        <button
          onClick={() => onModeChange("plan")}
          className={`px-3 py-1 rounded text-xs font-medium transition-colors ${
            mode === "plan" ? "text-white" : "text-muted hover:text-content"
          }`}
          style={mode === "plan" ? { background: "var(--color-warning)" } : undefined}
        >
          Plan
        </button>
      </div>

      {model && (
        <span className="text-xs px-2 py-0.5 rounded bg-surface-3 text-muted shrink-0">
          {model}
        </span>
      )}

      {/* Right side: theme + window controls */}
      <div className="ml-auto flex items-center gap-1">
        <button
          onClick={toggleTheme}
          className="p-1.5 rounded text-muted hover:text-content hover:bg-surface-3 transition-colors"
          title="切换主题"
        >
          <Icon name={theme === "dark" ? "sun" : "moon"} size={18} />
        </button>

        <div className="flex items-center ml-2">
          <button
            onClick={windowMinimize}
            className="w-8 h-8 flex items-center justify-center text-muted hover:bg-surface-3 transition-colors"
            title="最小化"
          >
            <svg width="12" height="12" viewBox="0 0 12 12">
              <rect y="5" width="12" height="2" fill="currentColor" />
            </svg>
          </button>
          <button
            onClick={windowToggleMaximize}
            className="w-8 h-8 flex items-center justify-center text-muted hover:bg-surface-3 transition-colors"
            title="最大化"
          >
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5">
              <rect x="1" y="1" width="10" height="10" />
            </svg>
          </button>
          <button
            onClick={windowClose}
            className="w-8 h-8 flex items-center justify-center text-muted hover:bg-danger hover:text-white transition-colors"
            title="关闭"
          >
            <svg width="12" height="12" viewBox="0 0 12 12">
              <line x1="1" y1="1" x2="11" y2="11" stroke="currentColor" strokeWidth="1.5" />
              <line x1="11" y1="1" x2="1" y2="11" stroke="currentColor" strokeWidth="1.5" />
            </svg>
          </button>
        </div>
      </div>
    </header>
  );
}
```

- [ ] **Step 3: 创建 ActivityBar.tsx**

从 `webui/src/components/layout/ActivityBar.tsx` 完整复制（内容完全一致）。

- [ ] **Step 4: 创建 StatusBar.tsx**

Create `desktop/src/components/layout/StatusBar.tsx`:

```tsx
import { useState, useEffect } from "react";
import { tauriGitInfo, tauriGetProjectPath } from "../../lib/tauri";
import type { AppMode } from "../../types";

interface StatusBarProps {
  mode: AppMode;
}

export function StatusBar({ mode }: StatusBarProps) {
  const [branch, setBranch] = useState("");
  const [projectDir, setProjectDir] = useState("");
  const modeColor = mode === "build" ? "var(--color-success)" : "var(--color-warning)";
  const modeLabel = mode === "build" ? "Build" : "Plan";

  useEffect(() => {
    const refresh = async () => {
      try {
        const info = await tauriGitInfo().catch(() => ({ branch: "", commits: [] }));
        setBranch((info as any).branch || "");
        const cwd = await tauriGetProjectPath().catch(() => "");
        setProjectDir(cwd);
      } catch {}
    };
    refresh();
    const timer = setInterval(refresh, 5000);
    return () => clearInterval(timer);
  }, []);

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
    </footer>
  );
}
```

- [ ] **Step 5: Commit**

```bash
git add desktop/src/components/layout/ desktop/src/hooks/useTheme.ts
git commit -m "feat(desktop): add TitleBar with window controls, ActivityBar, StatusBar"
```

---

### Task 5: 聊天组件 — ChatPanel（Tauri 事件驱动）

**Files:**
- Create: `desktop/src/hooks/useChat.ts`
- Create: `desktop/src/components/chat/MessageBubble.tsx`
- Create: `desktop/src/components/chat/InputArea.tsx`
- Create: `desktop/src/components/chat/ChatPanel.tsx`
- Create: `desktop/src/components/chat/ContextPicker.tsx`

**Interfaces:**
- Consumes: `tauriChatSend`, `tauriChatCancel`, `tauriChatHistory`, `onChatEvent`, `tauriReadFile` from `lib/tauri.ts`
- Produces: `ChatPanel`（Tauri 事件驱动聊天，支持 # 上下文引用）

- [ ] **Step 1: 创建 useChat hook（Tauri 事件驱动）**

Create `desktop/src/hooks/useChat.ts`:

```tsx
import { useState, useRef, useCallback, useEffect } from "react";
import {
  tauriChatSend,
  tauriChatCancel,
  tauriChatHistory,
  onChatEvent,
  tauriReadFile,
} from "../lib/tauri";
import type { Message, ToolAnnotation, ChatEvent } from "../types";

export function useChat() {
  const [messages, setMessages] = useState<Message[]>([]);
  const [streaming, setStreaming] = useState(false);
  const [currentAssistant, setCurrentAssistant] = useState("");
  const [reasoning, setReasoning] = useState("");
  const [toolAnnotations, setToolAnnotations] = useState<ToolAnnotation[]>([]);
  const [elapsed, setElapsed] = useState(0);
  const msgId = useRef(0);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const startTimeRef = useRef(0);
  const unlistenRef = useRef<(() => void) | null>(null);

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

  useEffect(() => {
    const loadHistory = async () => {
      try {
        const history = await tauriChatHistory();
        const msgs: Message[] = [];
        let id = 0;
        for (const msg of history) {
          if (msg.content.trim()) {
            const role = msg.role === "user" || msg.role === "assistant" ? msg.role : "tool";
            msgs.push({ role, content: msg.content, id: `h-${++id}` });
          }
        }
        if (msgs.length > 0) {
          msgId.current = msgs.length;
          setMessages(msgs);
        }
      } catch {}
    };
    loadHistory();
    return () => {
      stopTimer();
      if (unlistenRef.current) unlistenRef.current();
    };
  }, [stopTimer]);

  const send = useCallback(
    async (text: string, contextFiles?: string[]) => {
      if (streaming || !text.trim()) return;

      let fullMessage = text;
      if (contextFiles && contextFiles.length > 0) {
        for (const filePath of contextFiles) {
          try {
            const content = await tauriReadFile(filePath);
            const fileName = filePath.split("/").pop() || filePath;
            fullMessage += `\n\n--- ${fileName} ---\n${content}`;
          } catch {}
        }
      }

      const userMsg: Message = {
        role: "user",
        content: text,
        id: `u-${++msgId.current}`,
      };
      setMessages((prev) => [...prev, userMsg]);
      setStreaming(true);
      setCurrentAssistant("");
      setReasoning("");
      setToolAnnotations([]);
      startTimer();

      let assistantText = "";
      const assistantId = `a-${++msgId.current}`;
      const annotations: ToolAnnotation[] = [];

      try {
        const unlisten = await onChatEvent((event: ChatEvent) => {
          switch (event.event_type) {
            case "text":
              assistantText += event.data;
              setCurrentAssistant(assistantText);
              break;
            case "tool_call": {
              const toolData = JSON.parse(event.data);
              annotations.push({ label: toolData.name, type: "call" });
              setToolAnnotations([...annotations]);
              break;
            }
            case "tool_result": {
              const toolData = JSON.parse(event.data);
              annotations.push({
                label: toolData.name,
                type: "result",
                success: toolData.success,
              });
              setToolAnnotations([...annotations]);
              break;
            }
            case "done":
              if (assistantText.trim()) {
                setMessages((prev) => [
                  ...prev,
                  { role: "assistant", content: assistantText, id: assistantId },
                ]);
              }
              setCurrentAssistant("");
              setReasoning("");
              setToolAnnotations([]);
              setStreaming(false);
              stopTimer();
              if (unlistenRef.current) {
                unlistenRef.current();
                unlistenRef.current = null;
              }
              break;
            case "error":
              setMessages((prev) => [
                ...prev,
                { role: "assistant", content: `错误: ${event.data}`, id: `e-${++msgId.current}` },
              ]);
              setStreaming(false);
              stopTimer();
              if (unlistenRef.current) {
                unlistenRef.current();
                unlistenRef.current = null;
              }
              break;
          }
        });
        unlistenRef.current = unlisten;

        await tauriChatSend(fullMessage);
      } catch (e) {
        setMessages((prev) => [
          ...prev,
          { role: "assistant", content: `错误: ${e}`, id: `e-${++msgId.current}` },
        ]);
        setStreaming(false);
        stopTimer();
        if (unlistenRef.current) {
          unlistenRef.current();
          unlistenRef.current = null;
        }
      }
    },
    [streaming, startTimer, stopTimer]
  );

  const stop = useCallback(async () => {
    await tauriChatCancel().catch(() => {});
    setStreaming(false);
    stopTimer();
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
    setReasoning("");
    setToolAnnotations([]);
    if (unlistenRef.current) {
      unlistenRef.current();
      unlistenRef.current = null;
    }
  }, [currentAssistant, stopTimer]);

  return {
    messages,
    streaming,
    currentAssistant,
    reasoning,
    toolAnnotations,
    elapsed,
    formatElapsed,
    send,
    stop,
  };
}
```

- [ ] **Step 2: 创建 MessageBubble.tsx**

从 `webui/src/components/chat/MessageBubble.tsx` 完整复制。

- [ ] **Step 3: 创建 InputArea.tsx**

从 `webui/src/components/chat/InputArea.tsx` 完整复制。

- [ ] **Step 4: 创建 ContextPicker.tsx**

Create `desktop/src/components/chat/ContextPicker.tsx`:

```tsx
import { useState, useEffect, useRef } from "react";
import { tauriSearchFiles, tauriGetProjectPath } from "../../lib/tauri";
import type { FileNode } from "../../types";

interface Props {
  onSelect: (path: string) => void;
  onClose: () => void;
}

export function ContextPicker({ onSelect, onClose }: Props) {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<FileNode[]>([]);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const rootPathRef = useRef("");

  useEffect(() => {
    inputRef.current?.focus();
    tauriGetProjectPath().then((p) => {
      rootPathRef.current = p;
      tauriSearchFiles(p, "").then(setResults).catch(() => {});
    });
  }, []);

  useEffect(() => {
    if (!query) return;
    const timer = setTimeout(() => {
      if (rootPathRef.current) {
        tauriSearchFiles(rootPathRef.current, query)
          .then(setResults)
          .catch(() => {});
      }
    }, 200);
    return () => clearTimeout(timer);
  }, [query]);

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelectedIdx((prev) => Math.min(prev + 1, results.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelectedIdx((prev) => Math.max(prev - 1, 0));
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (results[selectedIdx]) {
        onSelect(results[selectedIdx].path);
        onClose();
      }
    } else if (e.key === "Escape") {
      onClose();
    }
  };

  return (
    <div className="absolute bottom-full left-0 right-0 mb-2 bg-surface border border-border rounded shadow-md max-h-64 overflow-hidden flex flex-col z-50">
      <input
        ref={inputRef}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={handleKeyDown}
        placeholder="搜索文件..."
        className="px-3 py-2 bg-base border-b border-border text-sm text-content outline-none"
      />
      <div className="flex-1 overflow-y-auto">
        {results.slice(0, 50).map((file, i) => (
          <div
            key={file.path}
            onClick={() => {
              onSelect(file.path);
              onClose();
            }}
            className={`px-3 py-1.5 text-sm cursor-pointer truncate ${
              i === selectedIdx ? "bg-surface-3" : "hover:bg-surface-2"
            }`}
          >
            {file.path}
          </div>
        ))}
        {results.length === 0 && (
          <div className="px-3 py-4 text-center text-xs text-muted">无匹配文件</div>
        )}
      </div>
    </div>
  );
}
```

- [ ] **Step 5: 创建 ChatPanel.tsx**

Create `desktop/src/components/chat/ChatPanel.tsx`:

```tsx
import { useRef, useEffect, useState } from "react";
import { useChat } from "../../hooks/useChat";
import { MessageBubble } from "./MessageBubble";
import { InputArea } from "./InputArea";
import { ContextPicker } from "./ContextPicker";
import { Icon } from "../common/Icons";
import { renderMarkdown } from "../../lib/markdown";

export function ChatPanel() {
  const {
    messages,
    streaming,
    currentAssistant,
    reasoning,
    toolAnnotations,
    elapsed,
    formatElapsed,
    send,
    stop,
  } = useChat();

  const chatRef = useRef<HTMLDivElement>(null);
  const [showContextPicker, setShowContextPicker] = useState(false);
  const [contextFiles, setContextFiles] = useState<string[]>([]);
  const inputRef = useRef<HTMLTextAreaElement>(null);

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

  const handleInputChange = (e: React.ChangeEvent<HTMLTextAreaElement>) => {
    const value = e.target.value;
    if (value.endsWith("#") && !showContextPicker) {
      setShowContextPicker(true);
    }
  };

  const handleContextSelect = (path: string) => {
    setContextFiles((prev) => [...prev, path]);
  };

  const handleSend = (text: string) => {
    send(text, contextFiles);
    setContextFiles([]);
  };

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full relative">
      <div className="flex items-center gap-2 px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="chat" size={16} className="text-primary" />
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">AI Chat</span>
      </div>

      {contextFiles.length > 0 && (
        <div className="flex flex-wrap gap-1 px-3 py-1.5 bg-surface-2 border-b border-border">
          {contextFiles.map((f) => {
            const name = f.split("/").pop() || f;
            return (
              <span
                key={f}
                className="flex items-center gap-1 text-xs px-2 py-0.5 rounded"
                style={{ background: "var(--color-primary-light)", color: "var(--color-primary)" }}
              >
                {name}
                <button onClick={() => setContextFiles((prev) => prev.filter((x) => x !== f))}>
                  <Icon name="close" size={12} />
                </button>
              </span>
            );
          })}
        </div>
      )}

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
            {reasoning && (
              <details className="text-xs text-muted px-1 mb-1">
                <summary className="cursor-pointer hover:text-content">思考过程</summary>
                <div className="mt-1 px-2 py-1 bg-surface-2 rounded text-muted whitespace-pre-wrap">
                  {reasoning}
                </div>
              </details>
            )}
            {toolAnnotations.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {toolAnnotations.map((a, i) => (
                  <span
                    key={i}
                    className="text-xs px-2 py-0.5 rounded font-mono"
                    style={{
                      color: a.type === "result" && !a.success ? "var(--color-danger)" : "var(--color-success)",
                      background:
                        a.type === "result" && !a.success
                          ? "rgba(220,53,69,0.15)"
                          : "rgba(40,167,69,0.15)",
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
              <div>发送消息开始对话（输入 # 引用文件）</div>
            </div>
          </div>
        )}
      </div>

      {showContextPicker && (
        <ContextPicker
          onSelect={handleContextSelect}
          onClose={() => setShowContextPicker(false)}
        />
      )}

      <InputArea onSend={handleSend} onStop={stop} streaming={streaming} />
    </div>
  );
}
```

- [ ] **Step 6: Commit**

```bash
git add desktop/src/hooks/useChat.ts desktop/src/components/chat/
git commit -m "feat(desktop): add Tauri event-driven ChatPanel with ContextPicker"
```

---

### Task 6: CodeEditor — Monaco 多 Tab 编辑器

**Files:**
- Create: `desktop/src/components/editor/CodeEditor.tsx`

**Interfaces:**
- Consumes: `tauriWriteFile`, `tauriCodeCompletion` from `lib/tauri.ts`；`getLanguage` from `lib/utils.ts`
- Produces: `CodeEditor`（多 Tab、Ctrl+S 保存、AI 补全）

- [ ] **Step 1: 创建 CodeEditor.tsx**

Create `desktop/src/components/editor/CodeEditor.tsx`:

```tsx
import { useRef, useEffect, useState } from "react";
import * as monaco from "monaco-editor";
import { tauriWriteFile, tauriCodeCompletion } from "../../lib/tauri";
import { getLanguage } from "../../lib/utils";
import { Icon } from "../common/Icons";
import type { EditorTab } from "../../types";

interface CodeEditorProps {
  tabs: EditorTab[];
  activeTabPath: string | null;
  onTabSwitch: (path: string) => void;
  onTabClose: (path: string) => void;
  onContentChange: (path: string, content: string) => void;
}

export function CodeEditor({
  tabs,
  activeTabPath,
  onTabSwitch,
  onTabClose,
  onContentChange,
}: CodeEditorProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const editorRef = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const monacoModels = useRef<Map<string, monaco.editor.ITextModel>>(new Map());
  const [completionLoading, setCompletionLoading] = useState(false);

  // Initialize Monaco
  useEffect(() => {
    if (!containerRef.current || editorRef.current) return;

    editorRef.current = monaco.editor.create(containerRef.current, {
      theme: "vs-dark",
      fontSize: 14,
      fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
      minimap: { enabled: true },
      automaticLayout: true,
      scrollBeyondLastLine: false,
      tabSize: 4,
    });

    // Define a custom dark theme matching DTCloud brand
    monaco.editor.defineTheme("dtcloud-dark", {
      base: "vs-dark",
      inherit: true,
      rules: [],
      colors: {
        "editor.background": "#0f0f1a",
        "editor.lineHighlightBackground": "#1e1e36",
        "editorGutter.background": "#1a1a2e",
        "editor.selectionBackground": "#71639e55",
      },
    });
    monaco.editor.setTheme("dtcloud-dark");

    // Register AI inline completion provider
    monaco.languages.registerInlineCompletionsProvider(["python", "typescript", "javascript", "rust", "json"], {
      provideInlineCompletions: async (model, position) => {
        const textUntilPosition = model.getValueInRange({
          startLineNumber: 1,
          startColumn: 1,
          endLineNumber: position.lineNumber,
          endColumn: position.column,
        });
        const fullText = model.getValue();
        const offset = textUntilPosition.length;
        const suffix = fullText.slice(offset);
        const language = model.getLanguageId();

        try {
          setCompletionLoading(true);
          const result = await tauriCodeCompletion(
            model.uri.path,
            textUntilPosition.slice(-3000),
            suffix.slice(0, 3000),
            language
          );
          if (!result.trim()) return { items: [] };

          return {
            items: [
              {
                insertText: result,
                range: {
                  startLineNumber: position.lineNumber,
                  startColumn: position.column,
                  endLineNumber: position.lineNumber,
                  endColumn: position.column,
                },
              },
            ],
          };
        } catch {
          return { items: [] };
        } finally {
          setCompletionLoading(false);
        }
      },
      freeInlineCompletions: () => {},
    });

    // Save shortcut
    editorRef.current.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => {
      const activeModel = editorRef.current?.getModel();
      if (activeModel) {
        const path = activeModel.uri.path;
        const content = activeModel.getValue();
        tauriWriteFile(path, content).then(() => {
          onContentChange(path, content);
        });
      }
    });

    return () => {
      editorRef.current?.dispose();
      editorRef.current = null;
    };
  }, []);

  // Sync models with tabs
  useEffect(() => {
    tabs.forEach((tab) => {
      if (!monacoModels.current.has(tab.path)) {
        const language = getLanguage(tab.path);
        const model = monaco.editor.createModel(tab.content, language, monaco.Uri.parse(`file://${tab.path}`));
        monacoModels.current.set(tab.path, model);
      }
    });

    // Remove models for closed tabs
    for (const [path] of monacoModels.current) {
      if (!tabs.find((t) => t.path === path)) {
        monacoModels.current.get(path)?.dispose();
        monacoModels.current.delete(path);
      }
    }
  }, [tabs]);

  // Switch active model
  useEffect(() => {
    if (!editorRef.current || !activeTabPath) return;
    const model = monacoModels.current.get(activeTabPath);
    if (model) {
      editorRef.current.setModel(model);
    }
  }, [activeTabPath]);

  // Content change listener
  useEffect(() => {
    if (!editorRef.current) return;
    const disposable = editorRef.current.onDidChangeModelContent(() => {
      const model = editorRef.current?.getModel();
      if (model && activeTabPath) {
        onContentChange(activeTabPath, model.getValue());
      }
    });
    return () => disposable.dispose();
  }, [activeTabPath, onContentChange]);

  if (tabs.length === 0) {
    return (
      <div className="flex-1 flex items-center justify-center bg-base text-muted text-sm">
        <div className="text-center space-y-2">
          <div
            className="w-12 h-12 rounded mx-auto flex items-center justify-center text-white font-bold text-xl"
            style={{ background: "var(--color-primary)" }}
          >
            D
          </div>
          <div>DTCloud Code Agent</div>
          <div className="text-xs">打开文件开始编辑</div>
        </div>
      </div>
    );
  }

  return (
    <div className="flex flex-col flex-1 min-h-0">
      {/* Tab bar */}
      <div className="flex items-center bg-surface-2 border-b border-border shrink-0 overflow-x-auto">
        {tabs.map((tab) => (
          <div
            key={tab.path}
            onClick={() => onTabSwitch(tab.path)}
            className={`flex items-center gap-2 px-3 py-1.5 text-xs cursor-pointer border-r border-border whitespace-nowrap ${
              activeTabPath === tab.path
                ? "bg-base text-content"
                : "text-muted hover:bg-surface-3"
            }`}
          >
            <span>{tab.name}</span>
            {tab.dirty && <span className="w-1.5 h-1.5 rounded-full" style={{ background: "var(--color-warning)" }} />}
            <button
              onClick={(e) => {
                e.stopPropagation();
                onTabClose(tab.path);
              }}
              className="hover:text-content"
            >
              <Icon name="close" size={14} />
            </button>
          </div>
        ))}
        {completionLoading && (
          <div className="ml-auto px-3 text-xs text-muted flex items-center gap-1">
            <Icon name="loading" size={12} className="animate-spin" />
            AI 补全中...
          </div>
        )}
      </div>

      {/* Monaco container */}
      <div ref={containerRef} className="flex-1 min-h-0" />
    </div>
  );
}
```

- [ ] **Step 2: Commit**

```bash
git add desktop/src/components/editor/CodeEditor.tsx
git commit -m "feat(desktop): add Monaco CodeEditor with tabs and AI completion"
```

---

### Task 7: FileExplorer 文件树

**Files:**
- Create: `desktop/src/components/panels/FileExplorer.tsx`

**Interfaces:**
- Consumes: `tauriListDirectory`, `tauriReadFile`, `tauriWriteFile`, `tauriDeleteFile`, `tauriRenameFile`, `tauriGetProjectPath` from `lib/tauri.ts`；`open` from `@tauri-apps/plugin-dialog`
- Produces: `FileExplorer`（递归文件树、右键菜单、内联输入）

- [ ] **Step 1: 创建 FileExplorer.tsx**

Create `desktop/src/components/panels/FileExplorer.tsx`:

```tsx
import { useState, useEffect } from "react";
import {
  tauriListDirectory,
  tauriReadFile,
  tauriWriteFile,
  tauriDeleteFile,
  tauriRenameFile,
  tauriGetProjectPath,
} from "../../lib/tauri";
import { open } from "@tauri-apps/plugin-dialog";
import { Icon } from "../common/Icons";
import { getFileIcon } from "../../lib/utils";
import type { FileNode } from "../../types";

interface FileExplorerProps {
  onFileOpen: (path: string, name: string, content: string) => void;
}

export function FileExplorer({ onFileOpen }: FileExplorerProps) {
  const [rootPath, setRootPath] = useState("");
  const [tree, setTree] = useState<FileNode[]>([]);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number; path: string; isDir: boolean } | null>(null);

  const loadDir = async (path: string) => {
    try {
      const nodes = await tauriListDirectory(path);
      return nodes;
    } catch {
      return [];
    }
  };

  const openProject = async () => {
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string") {
      setRootPath(selected);
      const nodes = await loadDir(selected);
      setTree(nodes);
      setExpanded(new Set([selected]));
    }
  };

  useEffect(() => {
    tauriGetProjectPath()
      .then(async (p) => {
        if (p) {
          setRootPath(p);
          const nodes = await loadDir(p);
          setTree(nodes);
          setExpanded(new Set([p]));
        }
      })
      .catch(() => {});
  }, []);

  const handleFileClick = async (node: FileNode) => {
    if (node.is_dir) {
      setExpanded((prev) => {
        const next = new Set(prev);
        if (next.has(node.path)) next.delete(node.path);
        else next.add(node.path);
        return next;
      });
    } else {
      try {
        const content = await tauriReadFile(node.path);
        onFileOpen(node.path, node.name, content);
      } catch {}
    }
  };

  const toggleDir = async (node: FileNode) => {
    if (!node.is_dir) return;
    if (!expanded.has(node.path)) {
      const children = await loadDir(node.path);
      node.children = children;
    }
    handleFileClick(node);
  };

  const handleContextMenu = (e: React.MouseEvent, node: FileNode) => {
    e.preventDefault();
    e.stopPropagation();
    setContextMenu({ x: e.clientX, y: e.clientY, path: node.path, isDir: node.is_dir });
  };

  useEffect(() => {
    const close = () => setContextMenu(null);
    window.addEventListener("click", close);
    return () => window.removeEventListener("click", close);
  }, []);

  const renderNode = (node: FileNode, depth: number): React.ReactNode => {
    const isExpanded = expanded.has(node.path);
    return (
      <div key={node.path}>
        <div
          onClick={() => toggleDir(node)}
          onContextMenu={(e) => handleContextMenu(e, node)}
          className="flex items-center gap-1 px-2 py-1 text-sm cursor-pointer hover:bg-surface-2 rounded truncate"
          style={{ paddingLeft: `${depth * 12 + 8}px` }}
        >
          {node.is_dir ? (
            <>
              <Icon name={isExpanded ? "chevronDown" : "chevronRight"} size={14} className="text-muted shrink-0" />
              <Icon name="folder" size={16} className="text-primary shrink-0" />
            </>
          ) : (
            <>
              <span className="w-3.5 shrink-0" />
              <span className="shrink-0">{getFileIcon(node.name, false)}</span>
            </>
          )}
          <span className="truncate text-content-2">{node.name}</span>
        </div>
        {node.is_dir && isExpanded && node.children && (
          <div>
            {node.children
              .sort((a, b) => (a.is_dir === b.is_dir ? a.name.localeCompare(b.name) : a.is_dir ? -1 : 1))
              .map((child) => renderNode(child, depth + 1))}
          </div>
        )}
      </div>
    );
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">文件</span>
        <button
          onClick={openProject}
          className="text-xs text-muted hover:text-content"
          title="打开项目"
        >
          <Icon name="folder" size={16} />
        </button>
      </div>
      <div className="flex-1 overflow-y-auto py-1">
        {tree.length > 0 ? (
          tree
            .sort((a, b) => (a.is_dir === b.is_dir ? a.name.localeCompare(b.name) : a.is_dir ? -1 : 1))
            .map((node) => renderNode(node, 0))
        ) : (
          <div className="px-3 py-4 text-center text-xs text-muted">
            <button onClick={openProject} className="hover:text-content">
              点击打开项目
            </button>
          </div>
        )}
      </div>

      {/* Context menu */}
      {contextMenu && (
        <div
          className="fixed bg-surface border border-border rounded shadow-md py-1 z-50 text-sm"
          style={{ left: contextMenu.x, top: contextMenu.y }}
          onClick={(e) => e.stopPropagation()}
        >
          <button
            onClick={async () => {
              const name = prompt("文件名:");
              if (name) {
                await tauriWriteFile(`${contextMenu.path}/${name}`, "");
              }
              setContextMenu(null);
            }}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2 text-content-2"
          >
            新建文件
          </button>
          <button
            onClick={async () => {
              const name = prompt("目录名:");
              if (name) {
                await tauriWriteFile(`${contextMenu.path}/${name}/.gitkeep`, "");
              }
              setContextMenu(null);
            }}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2 text-content-2"
          >
            新建目录
          </button>
          <button
            onClick={async () => {
              const newName = prompt("新名称:", contextMenu.path.split("/").pop());
              if (newName) {
                const parent = contextMenu.path.split("/").slice(0, -1).join("/");
                await tauriRenameFile(contextMenu.path, `${parent}/${newName}`);
              }
              setContextMenu(null);
            }}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2 text-content-2"
          >
            重命名
          </button>
          <button
            onClick={async () => {
              await tauriDeleteFile(contextMenu.path);
              setContextMenu(null);
            }}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2"
            style={{ color: "var(--color-danger)" }}
          >
            删除
          </button>
        </div>
      )}
    </div>
  );
}
```

- [ ] **Step 2: Commit**

```bash
git add desktop/src/components/panels/FileExplorer.tsx
git commit -m "feat(desktop): add FileExplorer with tree, context menu, CRUD"
```

---

### Task 8: TerminalPanel — xterm + Tauri PTY

**Files:**
- Create: `desktop/src/components/panels/TerminalPanel.tsx`

**Interfaces:**
- Consumes: `tauriTerminalCreate`, `tauriTerminalWrite`, `tauriTerminalResize`, `tauriTerminalKill`, `onTerminalOutput` from `lib/tauri.ts`
- Produces: `TerminalPanel`（xterm.js 终端）

- [ ] **Step 1: 创建 TerminalPanel.tsx**

Create `desktop/src/components/panels/TerminalPanel.tsx`:

```tsx
import { useRef, useEffect } from "react";
import { Terminal } from "xterm";
import { FitAddon } from "xterm-addon-fit";
import "xterm/css/xterm.css";
import {
  tauriTerminalCreate,
  tauriTerminalWrite,
  tauriTerminalResize,
  tauriTerminalKill,
  onTerminalOutput,
} from "../../lib/tauri";

export function TerminalPanel() {
  const containerRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const termIdRef = useRef<number | null>(null);

  useEffect(() => {
    if (!containerRef.current || termRef.current) return;

    const term = new Terminal({
      fontSize: 13,
      fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
      theme: {
        background: "#0f0f1a",
        foreground: "#e8e6f0",
        cursor: "#71639e",
      },
      cursorBlink: true,
    });

    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(containerRef.current);
    fitAddon.fit();
    termRef.current = term;

    term.writeln("\x1b[36mDTCloud Terminal\x1b[0m");

    // Create PTY
    tauriTerminalCreate(null).then(async (id) => {
      termIdRef.current = id;

      // Listen for output
      const unlisten = await onTerminalOutput((data) => {
        if (data.id === id) {
          term.write(data.data);
        }
      });

      // Forward user input
      const disposable = term.onData((data) => {
        tauriTerminalWrite(id, data).catch(() => {});
      });

      // Handle resize
      const resizeDisposable = term.onResize(({ cols, rows }) => {
        tauriTerminalResize(id, cols, rows).catch(() => {});
      });

      // Cleanup on unmount
      return () => {
        unlisten();
        disposable.dispose();
        resizeDisposable.dispose();
        tauriTerminalKill(id).catch(() => {});
      };
    });

    // Container resize observer
    const resizeObserver = new ResizeObserver(() => {
      fitAddon.fit();
    });
    resizeObserver.observe(containerRef.current);

    return () => {
      resizeObserver.disconnect();
      if (termIdRef.current) {
        tauriTerminalKill(termIdRef.current).catch(() => {});
      }
      term.dispose();
      termRef.current = null;
    };
  }, []);

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">终端</span>
      </div>
      <div ref={containerRef} className="flex-1 min-h-0 bg-base p-1" />
    </div>
  );
}
```

- [ ] **Step 2: Commit**

```bash
git add desktop/src/components/panels/TerminalPanel.tsx
git commit -m "feat(desktop): add TerminalPanel with xterm.js + Tauri PTY"
```

---

### Task 9: GitPanel、SearchPanel、CommandPalette

**Files:**
- Create: `desktop/src/components/panels/GitPanel.tsx`
- Create: `desktop/src/components/panels/SearchPanel.tsx`
- Create: `desktop/src/components/panels/CommandPalette.tsx`

**Interfaces:**
- Consumes: `tauriGitInfo`, `tauriGitCommit`, `tauriGlobalSearch`, `tauriGetProjectPath`, `tauriSearchFiles` from `lib/tauri.ts`
- Produces: `GitPanel`、`SearchPanel`、`CommandPalette`

- [ ] **Step 1: 创建 GitPanel.tsx**

Create `desktop/src/components/panels/GitPanel.tsx`:

```tsx
import { useState, useEffect } from "react";
import { tauriGitInfo, tauriGitCommit } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import type { GitInfo } from "../../types";

export function GitPanel() {
  const [gitInfo, setGitInfo] = useState<GitInfo | null>(null);
  const [commitMsg, setCommitMsg] = useState("");

  const loadGit = async () => {
    try {
      const info = await tauriGitInfo();
      setGitInfo(info);
    } catch {}
  };

  useEffect(() => {
    loadGit();
  }, []);

  const handleCommit = async () => {
    if (!commitMsg.trim()) return;
    try {
      await tauriGitCommit(commitMsg);
      setCommitMsg("");
      loadGit();
    } catch {}
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="git" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">Git</span>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {gitInfo?.branch && (
          <div className="mb-3">
            <span className="text-xs text-muted">分支: </span>
            <span className="text-xs text-content font-mono">{gitInfo.branch}</span>
          </div>
        )}

        {gitInfo?.commits && gitInfo.commits.length > 0 && (
          <div className="space-y-2">
            <span className="text-xs font-semibold uppercase tracking-wide text-muted">提交历史</span>
            {gitInfo.commits.slice(0, 20).map((commit, i) => (
              <div key={i} className="text-xs bg-surface-2 rounded p-2">
                <div className="flex items-center gap-2">
                  <span className="font-mono text-primary">{commit.hash.slice(0, 7)}</span>
                  <span className="text-muted">{commit.author}</span>
                </div>
                <p className="text-content-2 mt-1">{commit.message}</p>
              </div>
            ))}
          </div>
        )}

        {(!gitInfo?.commits || gitInfo.commits.length === 0) && (
          <p className="text-xs text-muted text-center mt-4">暂无提交记录</p>
        )}
      </div>

      {/* Commit input */}
      <div className="p-3 border-t border-border shrink-0">
        <textarea
          value={commitMsg}
          onChange={(e) => setCommitMsg(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && e.ctrlKey) {
              e.preventDefault();
              handleCommit();
            }
          }}
          placeholder="提交信息... (Ctrl+Enter)"
          rows={2}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary resize-none"
        />
        <button
          onClick={handleCommit}
          disabled={!commitMsg.trim()}
          className="mt-2 w-full px-3 py-1.5 text-white rounded text-sm font-medium disabled:opacity-50"
          style={{ background: "var(--color-primary)" }}
        >
          提交
        </button>
      </div>
    </div>
  );
}
```

- [ ] **Step 2: 创建 SearchPanel.tsx**

Create `desktop/src/components/panels/SearchPanel.tsx`:

```tsx
import { useState, useEffect, useRef } from "react";
import { tauriGlobalSearch, tauriGetProjectPath } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import { debounce } from "../../lib/utils";
import type { SearchResult } from "../../types";

export function SearchPanel() {
  const [query, setQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [regexMode, setRegexMode] = useState(false);
  const [results, setResults] = useState<SearchResult[]>([]);
  const [loading, setLoading] = useState(false);
  const rootPathRef = useRef("");

  useEffect(() => {
    tauriGetProjectPath().then((p) => {
      rootPathRef.current = p;
    });
  }, []);

  const doSearch = debounce(async (q: string) => {
    if (!q.trim() || !rootPathRef.current) {
      setResults([]);
      return;
    }
    setLoading(true);
    try {
      const res = await tauriGlobalSearch(rootPathRef.current, q, caseSensitive, regexMode);
      setResults(res);
    } catch {
      setResults([]);
    } finally {
      setLoading(false);
    }
  }, 300);

  useEffect(() => {
    doSearch(query);
  }, [query, caseSensitive, regexMode]);

  return (
    <div className="flex flex-col h-full">
      <div className="p-2 border-b border-border shrink-0 space-y-2">
        <div className="flex items-center gap-1">
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索..."
            className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary"
          />
          {loading && <Icon name="loading" size={16} className="animate-spin text-muted" />}
        </div>
        <div className="flex items-center gap-2 text-xs">
          <button
            onClick={() => setCaseSensitive(!caseSensitive)}
            className={`px-2 py-0.5 rounded ${caseSensitive ? "bg-surface-3 text-content" : "text-muted"}`}
          >
            Aa
          </button>
          <button
            onClick={() => setRegexMode(!regexMode)}
            className={`px-2 py-0.5 rounded ${regexMode ? "bg-surface-3 text-content" : "text-muted"}`}
          >
            .*
          </button>
          {results.length > 0 && <span className="text-muted ml-auto">{results.length} 个结果</span>}
        </div>
      </div>

      <div className="flex-1 overflow-y-auto">
        {results.map((result, i) => (
          <div
            key={i}
            className="px-3 py-2 hover:bg-surface-2 cursor-pointer border-b border-border/50"
          >
            <div className="text-xs text-muted truncate">{result.path}:{result.line}</div>
            <div className="text-sm text-content-2 font-mono truncate mt-0.5">{result.context.trim()}</div>
          </div>
        ))}
        {results.length === 0 && query && (
          <p className="text-xs text-muted text-center mt-4">无结果</p>
        )}
      </div>
    </div>
  );
}
```

- [ ] **Step 3: 创建 CommandPalette.tsx**

Create `desktop/src/components/panels/CommandPalette.tsx`:

```tsx
import { useState, useEffect, useRef } from "react";
import { tauriSearchFiles, tauriGetProjectPath } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import type { FileNode } from "../../types";

interface CommandPaletteProps {
  open: boolean;
  mode: "file" | "command";
  onClose: () => void;
  onFileSelect: (path: string) => void;
  onCommand?: (cmd: string) => void;
}

const COMMANDS = [
  { id: "save", label: "保存文件", icon: "save" as const },
  { id: "search", label: "全局搜索", icon: "search" as const },
  { id: "terminal", label: "打开终端", icon: "terminal" as const },
  { id: "git", label: "Git 面板", icon: "git" as const },
] as const;

export function CommandPalette({ open, mode, onClose, onFileSelect, onCommand }: CommandPaletteProps) {
  const [query, setQuery] = useState("");
  const [files, setFiles] = useState<FileNode[]>([]);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (open) {
      setQuery("");
      setSelectedIdx(0);
      setTimeout(() => inputRef.current?.focus(), 10);
      if (mode === "file") {
        tauriGetProjectPath().then((p) => {
          tauriSearchFiles(p, "").then(setFiles).catch(() => {});
        });
      }
    }
  }, [open, mode]);

  if (!open) return null;

  const filteredFiles = query
    ? files.filter((f) => f.path.toLowerCase().includes(query.toLowerCase())).slice(0, 30)
    : files.slice(0, 30);

  const filteredCommands = query
    ? COMMANDS.filter((c) => c.label.toLowerCase().includes(query.toLowerCase()))
    : COMMANDS;

  const items = mode === "file" ? filteredFiles : filteredCommands;
  const maxIdx = items.length - 1;

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelectedIdx((p) => Math.min(p + 1, maxIdx));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelectedIdx((p) => Math.max(p - 1, 0));
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (mode === "file" && filteredFiles[selectedIdx]) {
        onFileSelect(filteredFiles[selectedIdx].path);
        onClose();
      } else if (mode === "command" && filteredCommands[selectedIdx]) {
        onCommand?.(filteredCommands[selectedIdx].id);
        onClose();
      }
    } else if (e.key === "Escape") {
      onClose();
    }
  };

  return (
    <div
      className="fixed inset-0 flex items-start justify-center pt-20 z-50"
      onClick={onClose}
    >
      <div
        className="w-full max-w-lg bg-surface border border-border rounded shadow-md overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center gap-2 px-4 py-3 border-b border-border">
          <Icon name={mode === "file" ? "file" : "settings"} size={18} className="text-muted" />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelectedIdx(0);
            }}
            onKeyDown={handleKeyDown}
            placeholder={mode === "file" ? "跳转到文件..." : "输入命令..."}
            className="flex-1 bg-transparent text-sm text-content outline-none"
          />
        </div>
        <div className="max-h-80 overflow-y-auto py-1">
          {mode === "file"
            ? filteredFiles.map((file, i) => (
                <div
                  key={file.path}
                  onClick={() => {
                    onFileSelect(file.path);
                    onClose();
                  }}
                  className={`px-4 py-2 text-sm cursor-pointer truncate ${
                    i === selectedIdx ? "bg-surface-3" : "hover:bg-surface-2"
                  }`}
                >
                  {file.path}
                </div>
              ))
            : filteredCommands.map((cmd, i) => (
                <div
                  key={cmd.id}
                  onClick={() => {
                    onCommand?.(cmd.id);
                    onClose();
                  }}
                  className={`flex items-center gap-2 px-4 py-2 text-sm cursor-pointer ${
                    i === selectedIdx ? "bg-surface-3" : "hover:bg-surface-2"
                  }`}
                >
                  <Icon name={cmd.icon} size={16} className="text-muted" />
                  {cmd.label}
                </div>
              ))}
          {items.length === 0 && (
            <p className="px-4 py-4 text-center text-xs text-muted">无匹配项</p>
          )}
        </div>
      </div>
    </div>
  );
}
```

- [ ] **Step 4: Commit**

```bash
git add desktop/src/components/panels/GitPanel.tsx desktop/src/components/panels/SearchPanel.tsx desktop/src/components/panels/CommandPalette.tsx
git commit -m "feat(desktop): add GitPanel, SearchPanel, CommandPalette"
```

---

### Task 10: App 组装 — 5 区布局 + 全局快捷键

**Files:**
- Modify: `desktop/src/App.tsx`（替换占位）
- Delete: `desktop/index.html` 中的 Vue 引用（如有）

**Interfaces:**
- Consumes: 所有前序任务的组件
- Produces: 完整可运行的桌面 IDE

- [ ] **Step 1: 检查 index.html**

Read `desktop/index.html` and ensure the script tag points to `/src/main.tsx` (not `main.ts`). If it uses Vue's mount point, update accordingly. Typical content:

```html
<div id="app"></div>
<script type="module" src="/src/main.tsx"></script>
```

- [ ] **Step 2: 替换 App.tsx**

Replace `desktop/src/App.tsx`:

```tsx
import { useState, useEffect, useCallback } from "react";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { CodeEditor } from "./components/editor/CodeEditor";
import { ChatPanel } from "./components/chat/ChatPanel";
import { FileExplorer } from "./components/panels/FileExplorer";
import { TerminalPanel } from "./components/panels/TerminalPanel";
import { GitPanel } from "./components/panels/GitPanel";
import { SearchPanel } from "./components/panels/SearchPanel";
import { CommandPalette } from "./components/panels/CommandPalette";
import { tauriReadFile } from "./lib/tauri";
import { getLanguage } from "./lib/utils";
import type { SidebarPanel, BottomPanelTab, AppMode, EditorTab } from "./types";

export function App() {
  const [mode, setMode] = useState<AppMode>("build");
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanel | null>("explorer");
  const [activeBottomPanel, setActiveBottomPanel] = useState<BottomPanelTab | null>(null);
  const [tabs, setTabs] = useState<EditorTab[]>([]);
  const [activeTabPath, setActiveTabPath] = useState<string | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteMode, setPaletteMode] = useState<"file" | "command">("file");

  const handlePanelClick = (panel: SidebarPanel) => {
    setActiveSidebar((prev) => (prev === panel ? null : panel));
  };

  const handleBottomPanelClick = (tab: BottomPanelTab) => {
    setActiveBottomPanel((prev) => (prev === tab ? null : tab));
  };

  const handleFileOpen = useCallback(async (path: string, name: string, content: string) => {
    setTabs((prev) => {
      if (prev.find((t) => t.path === path)) return prev;
      return [...prev, { path, name, content, dirty: false, language: getLanguage(path) }];
    });
    setActiveTabPath(path);
  }, []);

  const handleFileSelect = useCallback(async (path: string) => {
    const existing = tabs.find((t) => t.path === path);
    if (existing) {
      setActiveTabPath(path);
      return;
    }
    try {
      const content = await tauriReadFile(path);
      const name = path.split("/").pop() || path;
      handleFileOpen(path, name, content);
    } catch {}
  }, [tabs, handleFileOpen]);

  const handleTabClose = useCallback((path: string) => {
    setTabs((prev) => {
      const filtered = prev.filter((t) => t.path !== path);
      if (activeTabPath === path) {
        setActiveTabPath(filtered.length > 0 ? filtered[filtered.length - 1].path : null);
      }
      return filtered;
    });
  }, [activeTabPath]);

  const handleContentChange = useCallback((path: string, content: string) => {
    setTabs((prev) =>
      prev.map((t) => {
        if (t.path === path) {
          return { ...t, content, dirty: true };
        }
        return t;
      })
    );
  }, []);

  // Keyboard shortcuts
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey) {
        if (e.key === "p" && !e.shiftKey) {
          e.preventDefault();
          setPaletteMode("file");
          setPaletteOpen(true);
        } else if (e.key === "P" && e.shiftKey) {
          e.preventDefault();
          setPaletteMode("command");
          setPaletteOpen(true);
        } else if (e.key === "b") {
          e.preventDefault();
          setActiveSidebar((prev) => (prev ? null : "explorer"));
        } else if (e.key === "j") {
          e.preventDefault();
          setActiveBottomPanel((prev) => (prev ? null : "terminal"));
        }
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, []);

  const sidebarContent = () => {
    switch (activeSidebar) {
      case "explorer": return <FileExplorer onFileOpen={handleFileOpen} />;
      case "search": return <SearchPanel />;
      case "git": return <GitPanel />;
      default:
        return (
          <div className="p-3">
            <h2 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">{activeSidebar}</h2>
            <p className="text-xs text-muted">此面板将在后续计划中实现。</p>
          </div>
        );
    }
  };

  const bottomPanelContent = () => {
    switch (activeBottomPanel) {
      case "terminal": return <TerminalPanel />;
      default: return null;
    }
  };

  return (
    <ErrorBoundary>
      <div className="flex flex-col h-full">
        <TitleBar mode={mode} onModeChange={setMode} model="DeepSeek" />

        <div className="flex flex-1 min-h-0">
          <ActivityBar activePanel={activeSidebar} onPanelClick={handlePanelClick} />

          {activeSidebar && (
            <aside className="w-60 bg-surface border-r border-border shrink-0 overflow-y-auto">
              {sidebarContent()}
            </aside>
          )}

          <main className="flex flex-1 min-w-0 flex-col">
            <CodeEditor
              tabs={tabs}
              activeTabPath={activeTabPath}
              onTabSwitch={setActiveTabPath}
              onTabClose={handleTabClose}
              onContentChange={handleContentChange}
            />

            {/* Bottom panel */}
            {activeBottomPanel && (
              <>
                <div className="h-1 bg-border cursor-row-resize shrink-0" />
                <div className="h-72 shrink-0 border-t border-border">
                  <div className="flex items-center bg-surface-2 border-b border-border h-9 shrink-0">
                    {(["terminal"] as BottomPanelTab[]).map((tab) => (
                      <button
                        key={tab}
                        onClick={() => handleBottomPanelClick(tab)}
                        className={`px-3 h-full text-xs font-medium ${
                          activeBottomPanel === tab
                            ? "text-content border-b-2"
                            : "text-muted hover:text-content"
                        }`}
                        style={activeBottomPanel === tab ? { borderColor: "var(--color-primary)" } : undefined}
                      >
                        {tab}
                      </button>
                    ))}
                  </div>
                  <div className="h-[calc(100%-2.25rem)]">{bottomPanelContent()}</div>
                </div>
              </>
            )}
          </main>

          {/* AI Chat Panel */}
          <aside className="w-96 bg-surface border-l border-border shrink-0 min-w-0">
            <ChatPanel />
          </aside>
        </div>

        <StatusBar mode={mode} />

        <CommandPalette
          open={paletteOpen}
          mode={paletteMode}
          onClose={() => setPaletteOpen(false)}
          onFileSelect={handleFileSelect}
        />
      </div>
    </ErrorBoundary>
  );
}
```

- [ ] **Step 3: 类型检查**

```bash
cd desktop && npx tsc --noEmit
```

Expected: 0 errors

- [ ] **Step 4: 构建验证**

```bash
cd desktop && npm run build
```

Expected: 构建成功

- [ ] **Step 5: Commit**

```bash
cd /home/nebula-dell/codes/dtcloud_code_agent
git add desktop/
git commit -m "feat(desktop): assemble 5-zone IDE layout with all P0-P1 components"
```

---

## Self-Review Checklist

- [ ] `npx tsc --noEmit` 通过
- [ ] `npm run build` 构建成功
- [ ] `npm run dev` 启动后 Tauri 窗口正常显示
- [ ] 标题栏拖拽移动窗口正常
- [ ] 窗口控制按钮（最小化/最大化/关闭）正常
- [ ] 文件树展开/折叠/打开文件正常
- [ ] Monaco 编辑器 Tab 切换、编辑、Ctrl+S 保存正常
- [ ] AI 聊天发送/接收/停止正常
- [ ] # 上下文引用弹出文件选择器
- [ ] 终端可输入输出
- [ ] Ctrl+P / Ctrl+Shift+P 命令面板正常
- [ ] Ctrl+B / Ctrl+J 面板切换正常
- [ ] 无残留 Vue 文件或引用
