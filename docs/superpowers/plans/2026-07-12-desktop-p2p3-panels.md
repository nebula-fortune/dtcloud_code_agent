# DTCloud 桌面端 P2-P3 组件 — 计划 3

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan. Steps use checkbox (`- [ ]`) syntax.

**Goal:** 实现桌面端 13 个 P2-P3 面板组件，并集成到 App.tsx 中。

**Architecture:** 所有面板遵循统一模式：`lib/tauri.ts` 封装命令 → `hooks/useXxx.ts` 管理状态 → `components/panels/XxxPanel.tsx` 渲染 UI。先扩展 Tauri API 层，再分批实现面板，最后集成到 App.tsx。

**Tech Stack:** React 18, TypeScript, Tauri v2 API

## Global Constraints

- 所有面板使用 design tokens（CSS 变量 + Tailwind 类），不硬编码颜色
- `noUnusedLocals: true` — 无未使用的导入
- Tauri 参数 camelCase（`rootPath` → Rust `root_path`）
- 流式面板使用 `listen()` 监听事件，返回 `UnlistenFn` 需在卸载时清理
- 统一面板结构：header（36px）+ body（flex-1 overflow-y-auto）

---

### Task 1: 扩展 Tauri API 层 + SettingsPanel

**Files:**
- Modify: `desktop/src/lib/tauri.ts`（追加 P2-P3 命令封装）
- Create: `desktop/src/components/panels/SettingsPanel.tsx`

- [ ] **Step 1: 扩展 tauri.ts**

在 `desktop/src/lib/tauri.ts` 末尾追加：

```ts
// ── Git Diff ──
export const tauriGitDiff = (path: string) =>
  invoke<string>("git_diff", { path });

export const tauriGitStatus = () =>
  invoke<Record<string, string>>("git_status");

// ── Review ──
export const tauriCodeReview = () =>
  invoke<void>("code_review");

// ── Solo ──
export const tauriSoloStart = (prompt: string) =>
  invoke<void>("solo_start", { prompt });

export const tauriSoloConfirm = () =>
  invoke<void>("solo_confirm");

export const tauriSoloCancel = () =>
  invoke<void>("solo_cancel");

// ── Tasks ──
export const tauriTaskCreate = (title: string, prompt: string) =>
  invoke<string>("task_create", { title, prompt });

export const tauriListTasks = () =>
  invoke<Array<{ id: string; title: string; status: string }>>("list_tasks");

export const tauriDeleteTask = (id: string) =>
  invoke<void>("delete_task", { id });

// ── Agents ──
export const tauriListAgents = () =>
  invoke<Array<{ name: string; description: string; model?: string; builtin: boolean }>>("list_agents");

export const tauriCreateAgent = (name: string, description: string, systemPrompt: string, model?: string) =>
  invoke<void>("create_agent", { name, description, systemPrompt, model: model ?? null });

export const tauriDeleteAgent = (name: string) =>
  invoke<void>("delete_agent", { name });

export const tauriListSubagents = () =>
  invoke<Array<Record<string, unknown>>>("list_subagents");

export const tauriSubagentRun = (agentName: string, task: string) =>
  invoke<void>("subagent_run", { agentName, task });

// ── Skills ──
export const tauriListSkills = () =>
  invoke<Array<{ name: string; description: string; source: string }>>("list_skills");

export const tauriCreateSkill = (name: string, description: string, content: string) =>
  invoke<void>("create_skill", { name, description, content });

export const tauriDeleteSkill = (name: string) =>
  invoke<void>("delete_skill", { name });

// ── Rules ──
export const tauriListRules = () =>
  invoke<Array<{ path: string; name: string; content: string }>>("list_rules");

export const tauriSaveRule = (path: string, content: string) =>
  invoke<void>("save_rule", { path, content });

export const tauriCreateRule = (name: string, content: string) =>
  invoke<void>("create_rule", { name, content });

export const tauriDeleteRule = (path: string) =>
  invoke<void>("delete_rule", { path });

// ── Memories ──
export const tauriListMemories = () =>
  invoke<Array<{ key: string; value: string }>>("list_memories");

export const tauriSetMemory = (key: string, value: string) =>
  invoke<void>("set_memory", { key, value });

export const tauriDeleteMemory = (key: string) =>
  invoke<void>("delete_memory", { key });

// ── MCP ──
export const tauriListMcpServers = () =>
  invoke<Array<{ name: string; git_url: string; status: string }>>("list_mcp_servers");

export const tauriInstallMcpServer = (gitUrl: string, name?: string) =>
  invoke<void>("install_mcp_server", { gitUrl, name: name ?? null });

export const tauriUninstallMcpServer = (name: string) =>
  invoke<void>("uninstall_mcp_server", { name });

// ── Figma ──
export const tauriFigmaToCode = (figmaUrl: string, framework: string, componentOnly: boolean) =>
  invoke<void>("figma_to_code", { figmaUrl, framework, componentOnly });

// ── SSH ──
export const tauriSshTest = (host: string, port: number, user: string) =>
  invoke<string>("ssh_test", { host, port, user });

export const tauriSshSave = (name: string, host: string, port: number, user: string) =>
  invoke<void>("ssh_save", { name, host, port, user });

export const tauriSshList = () =>
  invoke<Array<{ name: string; host: string; port: number; user: string }>>("ssh_list");

// ── Spec ──
export const tauriSpecGenerate = (requirement: string) =>
  invoke<void>("spec_generate", { requirement });

// ── DTCloud ──
export const tauriDtcloudCreateModule = (moduleName: string, targetDir?: string) =>
  invoke<string>("dtcloud_create_module", { moduleName, targetDir: targetDir ?? null });

export const tauriDtcloudParseManifest = (modulePath: string) =>
  invoke<Record<string, unknown>>("dtcloud_parse_manifest", { modulePath });

// ── Additional Event Listeners ──
export function onReviewEvent(handler: (data: string) => void): Promise<UnlistenFn> {
  return listen<string>("review-event", (e) => handler(e.payload));
}

export function onSoloEvent(handler: (data: { event_type: string; data: string }) => void): Promise<UnlistenFn> {
  return listen<{ event_type: string; data: string }>("solo-event", (e) => handler(e.payload));
}

export function onTaskEvent(handler: (data: { id: string; status: string; title: string }) => void): Promise<UnlistenFn> {
  return listen<{ id: string; status: string; title: string }>("task-event", (e) => handler(e.payload));
}

export function onSubagentEvent(handler: (data: string) => void): Promise<UnlistenFn> {
  return listen<string>("subagent-event", (e) => handler(e.payload));
}

export function onFigmaEvent(handler: (data: string) => void): Promise<UnlistenFn> {
  return listen<string>("figma-event", (e) => handler(e.payload));
}

export function onSpecEvent(handler: (data: string) => void): Promise<UnlistenFn> {
  return listen<string>("spec-event", (e) => handler(e.payload));
}
```

- [ ] **Step 2: 创建 SettingsPanel.tsx**

Create `desktop/src/components/panels/SettingsPanel.tsx`:

```tsx
import { useState, useEffect } from "react";
import { Icon } from "../common/Icons";

interface Settings {
  fontSize: number;
  tabSize: number;
  wordWrap: boolean;
  minimap: boolean;
  apiProvider: string;
  apiModel: string;
  apiBaseUrl: string;
  apiKey: string;
  language: string;
}

const DEFAULT_SETTINGS: Settings = {
  fontSize: 14,
  tabSize: 4,
  wordWrap: false,
  minimap: true,
  apiProvider: "deepseek",
  apiModel: "deepseek-coder",
  apiBaseUrl: "https://api.deepseek.com/v1",
  apiKey: "",
  language: "zh-CN",
};

export function SettingsPanel() {
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<string>("");

  useEffect(() => {
    const saved = localStorage.getItem("dtcloud-settings");
    if (saved) {
      try {
        setSettings({ ...DEFAULT_SETTINGS, ...JSON.parse(saved) });
      } catch {}
    }
  }, []);

  const update = (key: keyof Settings, value: unknown) => {
    const next = { ...settings, [key]: value };
    setSettings(next);
    localStorage.setItem("dtcloud-settings", JSON.stringify(next));
  };

  const testApi = async () => {
    setTesting(true);
    setTestResult("");
    try {
      const res = await fetch(`${settings.apiBaseUrl}/models`, {
        headers: { Authorization: `Bearer ${settings.apiKey}` },
      });
      if (res.ok) {
        setTestResult("✓ 连接成功");
      } else {
        setTestResult(`✗ HTTP ${res.status}`);
      }
    } catch (e) {
      setTestResult(`✗ ${e}`);
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="settings" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">设置</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4 space-y-6">
        {/* Editor settings */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">编辑器</h3>
          <div className="space-y-2">
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">字体大小</span>
              <input
                type="number"
                value={settings.fontSize}
                onChange={(e) => update("fontSize", parseInt(e.target.value) || 14)}
                className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Tab 大小</span>
              <input
                type="number"
                value={settings.tabSize}
                onChange={(e) => update("tabSize", parseInt(e.target.value) || 4)}
                className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">自动换行</span>
              <input
                type="checkbox"
                checked={settings.wordWrap}
                onChange={(e) => update("wordWrap", e.target.checked)}
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">小地图</span>
              <input
                type="checkbox"
                checked={settings.minimap}
                onChange={(e) => update("minimap", e.target.checked)}
              />
            </label>
          </div>
        </section>

        {/* API settings */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">AI 模型</h3>
          <div className="space-y-2">
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Provider</span>
              <input
                value={settings.apiProvider}
                onChange={(e) => update("apiProvider", e.target.value)}
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">模型</span>
              <input
                value={settings.apiModel}
                onChange={(e) => update("apiModel", e.target.value)}
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Base URL</span>
              <input
                value={settings.apiBaseUrl}
                onChange={(e) => update("apiBaseUrl", e.target.value)}
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">API Key</span>
              <input
                type="password"
                value={settings.apiKey}
                onChange={(e) => update("apiKey", e.target.value)}
                placeholder="sk-..."
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <div className="flex items-center gap-3">
              <span className="w-24" />
              <button
                onClick={testApi}
                disabled={testing}
                className="px-3 py-1 text-white rounded text-xs disabled:opacity-50"
                style={{ background: "var(--color-primary)" }}
              >
                {testing ? "测试中..." : "测试连接"}
              </button>
              {testResult && (
                <span className={`text-xs ${testResult.startsWith("✓") ? "text-success" : ""}`}
                  style={!testResult.startsWith("✓") ? { color: "var(--color-danger)" } : undefined}
                >
                  {testResult}
                </span>
              )}
            </div>
          </div>
        </section>

        {/* Interface */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">界面</h3>
          <label className="flex items-center gap-3 text-sm">
            <span className="w-24 text-content-2">语言</span>
            <select
              value={settings.language}
              onChange={(e) => update("language", e.target.value)}
              className="px-2 py-1 bg-base border border-border rounded text-content text-sm"
            >
              <option value="zh-CN">简体中文</option>
              <option value="en-US">English</option>
            </select>
          </label>
        </section>
      </div>
    </div>
  );
}
```

- [ ] **Step 3: Commit**

```bash
git add desktop/src/lib/tauri.ts desktop/src/components/panels/SettingsPanel.tsx
git commit -m "feat(desktop): extend Tauri API layer, add SettingsPanel"
```

---

### Task 2: SkillsPanel + RulesPanel + MemoriesPanel

**Files:**
- Create: `desktop/src/components/panels/SkillsPanel.tsx`
- Create: `desktop/src/components/panels/RulesPanel.tsx`
- Create: `desktop/src/components/panels/MemoriesPanel.tsx`

All three follow a CRUD pattern: list items, create new, delete existing.

- [ ] **Step 1: 创建 SkillsPanel.tsx**

Skills have: name, description, source (global/project). List view + create form + delete.

```tsx
import { useState, useEffect } from "react";
import { tauriListSkills, tauriCreateSkill, tauriDeleteSkill } from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function SkillsPanel() {
  const [skills, setSkills] = useState<Array<{ name: string; description: string; source: string }>>([]);
  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newContent, setNewContent] = useState("");

  const load = async () => {
    try { setSkills(await tauriListSkills()); } catch {}
  };

  useEffect(() => { load(); }, []);

  const handleCreate = async () => {
    if (!newName.trim()) return;
    try {
      await tauriCreateSkill(newName, newDesc, newContent);
      setNewName(""); setNewDesc(""); setNewContent("");
      setShowCreate(false);
      load();
    } catch {}
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <div className="flex items-center">
          <Icon name="skills" size={16} className="text-primary" />
          <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">技能</span>
        </div>
        <button onClick={() => setShowCreate(!showCreate)} className="text-xs text-muted hover:text-content">
          {showCreate ? "取消" : "+ 新建"}
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {showCreate && (
          <div className="mb-4 p-3 bg-surface-2 rounded space-y-2">
            <input value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="技能名称"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <input value={newDesc} onChange={(e) => setNewDesc(e.target.value)} placeholder="描述"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <textarea value={newContent} onChange={(e) => setNewContent(e.target.value)} placeholder="技能内容 (Markdown)" rows={4}
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary resize-none" />
            <button onClick={handleCreate} className="w-full px-3 py-1.5 text-white rounded text-sm"
              style={{ background: "var(--color-primary)" }}>
              创建
            </button>
          </div>
        )}

        {skills.map((skill) => (
          <div key={skill.name} className="flex items-center gap-2 px-3 py-2 hover:bg-surface-2 rounded group">
            <Icon name="skills" size={16} className="text-muted shrink-0" />
            <div className="flex-1 min-w-0">
              <div className="text-sm text-content truncate">{skill.name}</div>
              <div className="text-xs text-muted truncate">{skill.description}</div>
            </div>
            <span className="text-xs px-1.5 py-0.5 rounded shrink-0"
              style={{ background: "var(--color-primary-light)", color: "var(--color-primary)" }}>
              {skill.source === "global" ? "🌍" : "📦"}
            </span>
            <button onClick={async () => { await tauriDeleteSkill(skill.name); load(); }}
              className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
              <Icon name="close" size={14} />
            </button>
          </div>
        ))}

        {skills.length === 0 && !showCreate && (
          <p className="text-xs text-muted text-center mt-4">暂无技能</p>
        )}
      </div>
    </div>
  );
}
```

- [ ] **Step 2: 创建 RulesPanel.tsx**

Rules have: path, name, content. List + edit + create + delete.

```tsx
import { useState, useEffect } from "react";
import { tauriListRules, tauriSaveRule, tauriCreateRule, tauriDeleteRule } from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function RulesPanel() {
  const [rules, setRules] = useState<Array<{ path: string; name: string; content: string }>>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [editContent, setEditContent] = useState("");
  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");

  const load = async () => {
    try {
      const list = await tauriListRules();
      setRules(list);
      if (list.length > 0 && !selected) {
        setSelected(list[0].path);
        setEditContent(list[0].content);
      }
    } catch {}
  };

  useEffect(() => { load(); }, []);

  const handleSelect = (path: string, content: string) => {
    setSelected(path);
    setEditContent(content);
  };

  const handleSave = async () => {
    if (!selected) return;
    try {
      await tauriSaveRule(selected, editContent);
    } catch {}
  };

  const handleCreate = async () => {
    if (!newName.trim()) return;
    try {
      await tauriCreateRule(newName, "");
      setNewName("");
      setShowCreate(false);
      load();
    } catch {}
  };

  const selectedRule = rules.find((r) => r.path === selected);

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <div className="flex items-center">
          <Icon name="rules" size={16} className="text-primary" />
          <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">规则</span>
        </div>
        <button onClick={() => setShowCreate(!showCreate)} className="text-xs text-muted hover:text-content">
          {showCreate ? "取消" : "+ 新建"}
        </button>
      </div>

      <div className="flex flex-1 min-h-0">
        {/* Rule list */}
        <div className="w-48 border-r border-border overflow-y-auto">
          {showCreate && (
            <div className="p-2 border-b border-border">
              <input value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="规则名称"
                onKeyDown={(e) => e.key === "Enter" && handleCreate()}
                className="w-full px-2 py-1 bg-base border border-border rounded text-sm text-content outline-none" />
            </div>
          )}
          {rules.map((rule) => (
            <div key={rule.path} onClick={() => handleSelect(rule.path, rule.content)}
              className={`flex items-center gap-2 px-3 py-2 cursor-pointer group ${selected === rule.path ? "bg-surface-2" : "hover:bg-surface-2"}`}>
              <Icon name="rules" size={14} className="text-muted shrink-0" />
              <span className="text-sm text-content-2 truncate flex-1">{rule.name}</span>
              <button onClick={(e) => { e.stopPropagation(); tauriDeleteRule(rule.path).then(load); }}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
                <Icon name="close" size={12} />
              </button>
            </div>
          ))}
        </div>

        {/* Editor */}
        <div className="flex-1 flex flex-col">
          {selectedRule ? (
            <>
              <div className="flex items-center justify-between px-3 py-1.5 border-b border-border">
                <span className="text-xs text-muted">{selectedRule.name}</span>
                <button onClick={handleSave} className="text-xs text-muted hover:text-content flex items-center gap-1">
                  <Icon name="save" size={14} /> 保存
                </button>
              </div>
              <textarea
                value={editContent}
                onChange={(e) => setEditContent(e.target.value)}
                className="flex-1 px-3 py-2 bg-base text-content text-sm font-mono outline-none resize-none"
                placeholder="规则内容 (Markdown)..."
              />
            </>
          ) : (
            <div className="flex-1 flex items-center justify-center text-muted text-sm">选择一个规则</div>
          )}
        </div>
      </div>
    </div>
  );
}
```

- [ ] **Step 3: 创建 MemoriesPanel.tsx**

Memories are key-value pairs stored in SQLite. List + search + add + edit + delete.

```tsx
import { useState, useEffect } from "react";
import { tauriListMemories, tauriSetMemory, tauriDeleteMemory } from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function MemoriesPanel() {
  const [memories, setMemories] = useState<Array<{ key: string; value: string }>>([]);
  const [query, setQuery] = useState("");
  const [newKey, setNewKey] = useState("");
  const [newValue, setNewValue] = useState("");

  const load = async () => {
    try { setMemories(await tauriListMemories()); } catch {}
  };

  useEffect(() => { load(); }, []);

  const handleAdd = async () => {
    if (!newKey.trim()) return;
    try {
      await tauriSetMemory(newKey, newValue);
      setNewKey(""); setNewValue("");
      load();
    } catch {}
  };

  const filtered = query ? memories.filter((m) => m.key.toLowerCase().includes(query.toLowerCase()) || m.value.toLowerCase().includes(query.toLowerCase())) : memories;

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="memories" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">记忆</span>
      </div>

      <div className="p-2 border-b border-border">
        <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="搜索记忆..."
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
      </div>

      <div className="flex-1 overflow-y-auto p-2">
        {filtered.map((mem) => (
          <div key={mem.key} className="px-2 py-2 hover:bg-surface-2 rounded group">
            <div className="flex items-start gap-2">
              <div className="flex-1 min-w-0">
                <div className="text-sm text-content font-mono">{mem.key}</div>
                <div className="text-xs text-muted mt-0.5 truncate">{mem.value}</div>
              </div>
              <button onClick={async () => { await tauriDeleteMemory(mem.key); load(); }}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
                <Icon name="close" size={14} />
              </button>
            </div>
          </div>
        ))}
        {filtered.length === 0 && <p className="text-xs text-muted text-center mt-4">暂无记忆</p>}
      </div>

      <div className="p-2 border-t border-border space-y-2 shrink-0">
        <input value={newKey} onChange={(e) => setNewKey(e.target.value)} placeholder="键"
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
        <input value={newValue} onChange={(e) => setNewValue(e.target.value)} placeholder="值"
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
        <button onClick={handleAdd} className="w-full px-3 py-1.5 text-white rounded text-sm"
          style={{ background: "var(--color-primary)" }}>
          添加
        </button>
      </div>
    </div>
  );
}
```

- [ ] **Step 4: Commit**

```bash
git add desktop/src/components/panels/SkillsPanel.tsx desktop/src/components/panels/RulesPanel.tsx desktop/src/components/panels/MemoriesPanel.tsx
git commit -m "feat(desktop): add SkillsPanel, RulesPanel, MemoriesPanel (CRUD)"
```

---

### Task 3: McpPanel + ToolsPanel

**Files:**
- Create: `desktop/src/components/panels/McpPanel.tsx`
- Create: `desktop/src/components/panels/ToolsPanel.tsx`

- [ ] **Step 1: 创建 McpPanel.tsx**

MCP servers: list, install from git URL, uninstall.

```tsx
import { useState, useEffect } from "react";
import { tauriListMcpServers, tauriInstallMcpServer, tauriUninstallMcpServer } from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function McpPanel() {
  const [servers, setServers] = useState<Array<{ name: string; git_url: string; status: string }>>([]);
  const [gitUrl, setGitUrl] = useState("");
  const [installing, setInstalling] = useState(false);

  const load = async () => {
    try { setServers(await tauriListMcpServers()); } catch {}
  };

  useEffect(() => { load(); }, []);

  const handleInstall = async () => {
    if (!gitUrl.trim()) return;
    setInstalling(true);
    try {
      await tauriInstallMcpServer(gitUrl);
      setGitUrl("");
      load();
    } catch {} finally {
      setInstalling(false);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="mcp" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">插件 (MCP)</span>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {servers.map((srv) => (
          <div key={srv.name} className="flex items-center gap-2 px-3 py-2 hover:bg-surface-2 rounded group">
            <Icon name="mcp" size={16} className="text-muted shrink-0" />
            <div className="flex-1 min-w-0">
              <div className="text-sm text-content truncate">{srv.name}</div>
              <div className="text-xs text-muted truncate">{srv.git_url}</div>
            </div>
            <span className="text-xs px-1.5 py-0.5 rounded shrink-0"
              style={{ background: srv.status === "running" ? "rgba(40,167,69,0.15)" : "var(--bg-tertiary)",
                       color: srv.status === "running" ? "var(--color-success)" : "var(--text-muted)" }}>
              {srv.status}
            </span>
            <button onClick={async () => { await tauriUninstallMcpServer(srv.name); load(); }}
              className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
              <Icon name="close" size={14} />
            </button>
          </div>
        ))}
        {servers.length === 0 && <p className="text-xs text-muted text-center mt-4">暂无插件</p>}
      </div>

      <div className="p-2 border-t border-border shrink-0 flex gap-2">
        <input value={gitUrl} onChange={(e) => setGitUrl(e.target.value)} placeholder="Git 仓库 URL..."
          className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
        <button onClick={handleInstall} disabled={installing}
          className="px-3 py-1.5 text-white rounded text-sm disabled:opacity-50"
          style={{ background: "var(--color-primary)" }}>
          {installing ? "安装中..." : "安装"}
        </button>
      </div>
    </div>
  );
}
```

- [ ] **Step 2: 创建 ToolsPanel.tsx**

Tools panel has: SSH remote connections, Spec generator, DTCloud module creator.

```tsx
import { useState, useEffect } from "react";
import {
  tauriSshTest, tauriSshSave, tauriSshList,
  tauriSpecGenerate,
  tauriDtcloudCreateModule, tauriDtcloudParseManifest,
  onSpecEvent,
} from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function ToolsPanel() {
  // SSH
  const [sshHost, setSshHost] = useState("");
  const [sshPort, setSshPort] = useState(22);
  const [sshUser, setSshUser] = useState("");
  const [sshName, setSshName] = useState("");
  const [sshList, setSshList] = useState<Array<{ name: string; host: string; port: number; user: string }>>([]);
  const [sshTesting, setSshTesting] = useState(false);
  const [sshResult, setSshResult] = useState("");

  // Spec
  const [specReq, setSpecReq] = useState("");
  const [specResult, setSpecResult] = useState("");
  const [specRunning, setSpecRunning] = useState(false);

  // DTCloud
  const [moduleName, setModuleName] = useState("");
  const [moduleResult, setModuleResult] = useState("");

  const loadSsh = async () => {
    try { setSshList(await tauriSshList()); } catch {}
  };

  useEffect(() => {
    loadSsh();
    const setupListener = async () => {
      const unlisten = await onSpecEvent((data) => {
        setSpecResult((prev) => prev + data);
      });
      return unlisten;
    };
    const promise = setupListener();
    return () => { promise.then((fn) => fn()); };
  }, []);

  const handleSshTest = async () => {
    setSshTesting(true); setSshResult("");
    try {
      const result = await tauriSshTest(sshHost, sshPort, sshUser);
      setSshResult(`✓ ${result}`);
    } catch (e) { setSshResult(`✗ ${e}`); } finally { setSshTesting(false); }
  };

  const handleSshSave = async () => {
    if (!sshName.trim()) return;
    try {
      await tauriSshSave(sshName, sshHost, sshPort, sshUser);
      setSshName(""); loadSsh();
    } catch {}
  };

  const handleSpec = async () => {
    if (!specReq.trim()) return;
    setSpecRunning(true); setSpecResult("");
    try { await tauriSpecGenerate(specReq); } catch {} finally { setSpecRunning(false); }
  };

  const handleCreateModule = async () => {
    if (!moduleName.trim()) return;
    try {
      const result = await tauriDtcloudCreateModule(moduleName);
      setModuleResult(`✓ ${result}`);
    } catch (e) { setModuleResult(`✗ ${e}`); }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="tools" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">工具</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4 space-y-6">
        {/* SSH */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">SSH 远程连接</h3>
          <div className="space-y-2">
            <div className="flex gap-2">
              <input value={sshHost} onChange={(e) => setSshHost(e.target.value)} placeholder="主机" className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
              <input type="number" value={sshPort} onChange={(e) => setSshPort(parseInt(e.target.value) || 22)} className="w-20 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
              <input value={sshUser} onChange={(e) => setSshUser(e.target.value)} placeholder="用户名" className="w-28 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            </div>
            <div className="flex gap-2 items-center">
              <button onClick={handleSshTest} disabled={sshTesting}
                className="px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
                style={{ background: "var(--color-primary)" }}>
                {sshTesting ? "测试中..." : "测试连接"}
              </button>
              <input value={sshName} onChange={(e) => setSshName(e.target.value)} placeholder="保存名称" className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
              <button onClick={handleSshSave} className="px-3 py-1.5 rounded text-xs border border-border text-muted hover:text-content">保存</button>
            </div>
            {sshResult && <p className="text-xs" style={{ color: sshResult.startsWith("✓") ? "var(--color-success)" : "var(--color-danger)" }}>{sshResult}</p>}
            {sshList.map((s) => (
              <div key={s.name} className="text-xs text-muted px-2 py-1 bg-surface-2 rounded">
                {s.name}: {s.user}@{s.host}:{s.port}
              </div>
            ))}
          </div>
        </section>

        {/* Spec Generator */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">Spec 规格生成器</h3>
          <textarea value={specReq} onChange={(e) => setSpecReq(e.target.value)} placeholder="描述你的需求..." rows={3}
            className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none resize-none" />
          <button onClick={handleSpec} disabled={specRunning}
            className="mt-2 px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
            style={{ background: "var(--color-primary)" }}>
            {specRunning ? "生成中..." : "生成规格"}
          </button>
          {specResult && (
            <pre className="mt-2 p-2 bg-base rounded text-xs text-content-2 font-mono whitespace-pre-wrap max-h-40 overflow-y-auto">{specResult}</pre>
          )}
        </section>

        {/* DTCloud Module Creator */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">DTCloud 模块创建</h3>
          <div className="flex gap-2">
            <input value={moduleName} onChange={(e) => setModuleName(e.target.value)} placeholder="模块技术名 (如 library_book)"
              className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            <button onClick={handleCreateModule}
              className="px-3 py-1.5 text-white rounded text-xs"
              style={{ background: "var(--color-primary)" }}>
              创建
            </button>
          </div>
          {moduleResult && <p className="mt-2 text-xs" style={{ color: moduleResult.startsWith("✓") ? "var(--color-success)" : "var(--color-danger)" }}>{moduleResult}</p>}
        </section>
      </div>
    </div>
  );
}
```

- [ ] **Step 3: Commit**

```bash
git add desktop/src/components/panels/McpPanel.tsx desktop/src/components/panels/ToolsPanel.tsx
git commit -m "feat(desktop): add McpPanel and ToolsPanel (SSH, Spec, DTCloud module)"
```

---

### Task 4: DiffPanel + ReviewPanel

**Files:**
- Create: `desktop/src/components/panels/DiffPanel.tsx`
- Create: `desktop/src/components/panels/ReviewPanel.tsx`

- [ ] **Step 1: 创建 DiffPanel.tsx**

Shows git diff for changed files. Uses tauriGitStatus to list changed files, tauriGitDiff to get diff content.

```tsx
import { useState, useEffect } from "react";
import { tauriGitStatus, tauriGitDiff } from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function DiffPanel() {
  const [changes, setChanges] = useState<Record<string, string>>({});
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const [diff, setDiff] = useState("");

  const load = async () => {
    try {
      const status = await tauriGitStatus();
      setChanges(status);
      const files = Object.keys(status);
      if (files.length > 0 && !selectedFile) {
        setSelectedFile(files[0]);
      }
    } catch {}
  };

  useEffect(() => { load(); }, []);

  useEffect(() => {
    if (!selectedFile) return;
    tauriGitDiff(selectedFile).then(setDiff).catch(() => setDiff(""));
  }, [selectedFile]);

  const getStatusColor = (status: string) => {
    switch (status) {
      case "M": return "var(--color-warning)";
      case "A": return "var(--color-success)";
      case "D": return "var(--color-danger)";
      default: return "var(--text-muted)";
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="diff" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">Git Diff</span>
        <button onClick={load} className="ml-auto text-muted hover:text-content">
          <Icon name="refresh" size={14} />
        </button>
      </div>

      <div className="flex flex-1 min-h-0">
        {/* File list */}
        <div className="w-56 border-r border-border overflow-y-auto">
          {Object.entries(changes).map(([file, status]) => (
            <div key={file} onClick={() => setSelectedFile(file)}
              className={`flex items-center gap-2 px-3 py-1.5 cursor-pointer text-sm ${selectedFile === file ? "bg-surface-2" : "hover:bg-surface-2"}`}>
              <span className="font-mono text-xs w-4 shrink-0" style={{ color: getStatusColor(status) }}>{status}</span>
              <span className="truncate text-content-2">{file}</span>
            </div>
          ))}
          {Object.keys(changes).length === 0 && (
            <p className="px-3 py-4 text-xs text-muted text-center">无变更</p>
          )}
        </div>

        {/* Diff content */}
        <div className="flex-1 overflow-auto bg-base">
          {diff ? (
            <pre className="p-2 text-xs font-mono whitespace-pre">
              {diff.split("\n").map((line, i) => (
                <div key={i} className={
                  line.startsWith("+") ? "text-success" :
                  line.startsWith("-") ? "" :
                  line.startsWith("@@") ? "text-primary" : "text-content-2"
                } style={
                  line.startsWith("-") ? { color: "var(--color-danger)" } : undefined
                }>{line || " "}</div>
              ))}
            </pre>
          ) : (
            <p className="flex items-center justify-center h-full text-muted text-sm">选择文件查看 diff</p>
          )}
        </div>
      </div>
    </div>
  );
}
```

- [ ] **Step 2: 创建 ReviewPanel.tsx**

Triggers AI code review and streams results via review-event.

```tsx
import { useState, useEffect, useRef } from "react";
import { tauriCodeReview, onReviewEvent } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import { renderMarkdown } from "../../lib/markdown";

export function ReviewPanel() {
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState("");
  const unlistenRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => { if (unlistenRef.current) unlistenRef.current(); };
  }, []);

  const handleReview = async () => {
    setRunning(true);
    setResult("");
    try {
      const unlisten = await onReviewEvent((data) => {
        if (data === "__DONE__") {
          setRunning(false);
          if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
        } else if (data === "__ERROR__") {
          setRunning(false);
          if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
        } else {
          setResult((prev) => prev + data);
        }
      });
      unlistenRef.current = unlisten;
      await tauriCodeReview();
    } catch {
      setRunning(false);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="review" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">AI 代码审查</span>
        <button onClick={handleReview} disabled={running}
          className="ml-auto px-3 py-1 text-white rounded text-xs disabled:opacity-50"
          style={{ background: "var(--color-primary)" }}>
          {running ? "审查中..." : "开始审查"}
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-4">
        {result ? (
          <div className="md-content text-content" dangerouslySetInnerHTML={{ __html: renderMarkdown(result) }} />
        ) : (
          <div className="flex items-center justify-center h-full text-muted text-sm">
            <div className="text-center">
              <Icon name="review" size={32} className="mx-auto mb-2 opacity-50" />
              <p>点击"开始审查"进行 AI 代码审查</p>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
```

- [ ] **Step 3: Commit**

```bash
git add desktop/src/components/panels/DiffPanel.tsx desktop/src/components/panels/ReviewPanel.tsx
git commit -m "feat(desktop): add DiffPanel and ReviewPanel"
```

---

### Task 5: SoloPanel + TasksPanel

**Files:**
- Create: `desktop/src/components/panels/SoloPanel.tsx`
- Create: `desktop/src/components/panels/TasksPanel.tsx`

- [ ] **Step 1: 创建 SoloPanel.tsx**

SOLO mode: input requirement → AI generates plan → confirm → execute step by step. Uses solo-event.

```tsx
import { useState, useEffect, useRef } from "react";
import { tauriSoloStart, tauriSoloConfirm, tauriSoloCancel, onSoloEvent } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import { renderMarkdown } from "../../lib/markdown";

interface SoloStep {
  title: string;
  status: "pending" | "running" | "done" | "error";
}

export function SoloPanel() {
  const [prompt, setPrompt] = useState("");
  const [plan, setPlan] = useState("");
  const [steps, setSteps] = useState<SoloStep[]>([]);
  const [running, setRunning] = useState(false);
  const [output, setOutput] = useState("");
  const unlistenRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => { if (unlistenRef.current) unlistenRef.current(); };
  }, []);

  const handleStart = async () => {
    if (!prompt.trim()) return;
    setRunning(true);
    setPlan("");
    setSteps([]);
    setOutput("");

    try {
      const unlisten = await onSoloEvent((event) => {
        switch (event.event_type) {
          case "plan":
            setPlan((prev) => prev + event.data);
            break;
          case "step_start": {
            const step = JSON.parse(event.data);
            setSteps((prev) => [...prev, { title: step.title, status: "running" }]);
            break;
          }
          case "step_done":
            setSteps((prev) => {
              const next = [...prev];
              if (next.length > 0) next[next.length - 1].status = "done";
              return next;
            });
            break;
          case "step_error":
            setSteps((prev) => {
              const next = [...prev];
              if (next.length > 0) next[next.length - 1].status = "error";
              return next;
            });
            break;
          case "output":
            setOutput((prev) => prev + event.data);
            break;
          case "done":
            setRunning(false);
            if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
            break;
          case "error":
            setRunning(false);
            if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
            break;
        }
      });
      unlistenRef.current = unlisten;
      await tauriSoloStart(prompt);
    } catch {
      setRunning(false);
    }
  };

  const handleConfirm = async () => {
    try { await tauriSoloConfirm(); } catch {}
  };

  const handleCancel = async () => {
    try { await tauriSoloCancel(); } catch {}
    setRunning(false);
    if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="solo" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">SOLO 自动开发</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4 space-y-4">
        {/* Input */}
        <div className="flex gap-2">
          <input value={prompt} onChange={(e) => setPrompt(e.target.value)} disabled={running}
            placeholder="描述你的开发需求..."
            className="flex-1 px-3 py-2 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary disabled:opacity-50" />
          {!running ? (
            <button onClick={handleStart} className="px-4 py-2 text-white rounded text-sm flex items-center gap-1"
              style={{ background: "var(--color-primary)" }}>
              <Icon name="play" size={16} /> 开始
            </button>
          ) : (
            <>
              <button onClick={handleConfirm} className="px-4 py-2 text-white rounded text-sm"
                style={{ background: "var(--color-success)" }}>
                确认
              </button>
              <button onClick={handleCancel} className="px-4 py-2 text-white rounded text-sm"
                style={{ background: "var(--color-danger)" }}>
                停止
              </button>
            </>
          )}
        </div>

        {/* Plan */}
        {plan && (
          <div>
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">AI 计划</h3>
            <div className="md-content p-3 bg-surface-2 rounded text-content" dangerouslySetInnerHTML={{ __html: renderMarkdown(plan) }} />
          </div>
        )}

        {/* Steps */}
        {steps.length > 0 && (
          <div>
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">执行步骤</h3>
            <div className="space-y-1">
              {steps.map((step, i) => (
                <div key={i} className="flex items-center gap-2 px-3 py-1.5 bg-surface-2 rounded">
                  {step.status === "running" && <Icon name="loading" size={14} className="animate-spin text-primary shrink-0" />}
                  {step.status === "done" && <Icon name="check" size={14} className="shrink-0" style={{ color: "var(--color-success)" }} />}
                  {step.status === "error" && <Icon name="error" size={14} className="shrink-0" style={{ color: "var(--color-danger)" }} />}
                  {step.status === "pending" && <span className="w-3.5 h-3.5 rounded-full border border-border shrink-0" />}
                  <span className="text-sm text-content-2">{step.title}</span>
                </div>
              ))}
            </div>
          </div>
        )}

        {/* Output */}
        {output && (
          <div>
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">输出</h3>
            <pre className="p-3 bg-base rounded text-xs text-content-2 font-mono whitespace-pre-wrap max-h-60 overflow-y-auto">{output}</pre>
          </div>
        )}
      </div>
    </div>
  );
}
```

- [ ] **Step 2: 创建 TasksPanel.tsx**

Multi-task parallel execution. Create task, list, listen for status updates.

```tsx
import { useState, useEffect, useRef } from "react";
import { tauriTaskCreate, tauriListTasks, tauriDeleteTask, onTaskEvent } from "../../lib/tauri";
import { Icon } from "../common/Icons";

interface Task {
  id: string;
  title: string;
  status: string;
}

export function TasksPanel() {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [newTitle, setNewTitle] = useState("");
  const [newPrompt, setNewPrompt] = useState("");
  const unlistenRef = useRef<(() => void) | null>(null);

  const load = async () => {
    try { setTasks(await tauriListTasks()); } catch {}
  };

  useEffect(() => {
    load();
    const setup = async () => {
      const unlisten = await onTaskEvent((data) => {
        setTasks((prev) => prev.map((t) => (t.id === data.id ? { ...t, status: data.status } : t)));
      });
      unlistenRef.current = unlisten;
    };
    setup();
    return () => { if (unlistenRef.current) unlistenRef.current(); };
  }, []);

  const handleCreate = async () => {
    if (!newTitle.trim()) return;
    try {
      await tauriTaskCreate(newTitle, newPrompt);
      setNewTitle(""); setNewPrompt("");
      load();
    } catch {}
  };

  const getStatusColor = (status: string) => {
    switch (status) {
      case "running": return "var(--color-primary)";
      case "done": return "var(--color-success)";
      case "error": return "var(--color-danger)";
      default: return "var(--text-muted)";
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="tasks" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">并行任务</span>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {tasks.map((task) => (
          <div key={task.id} className="px-3 py-2 mb-2 bg-surface-2 rounded group">
            <div className="flex items-center gap-2">
              <span className="w-2 h-2 rounded-full shrink-0" style={{ background: getStatusColor(task.status) }} />
              <span className="text-sm text-content flex-1 truncate">{task.title}</span>
              <span className="text-xs text-muted shrink-0">{task.status}</span>
              <button onClick={async () => { await tauriDeleteTask(task.id); load(); }}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
                <Icon name="close" size={14} />
              </button>
            </div>
          </div>
        ))}
        {tasks.length === 0 && <p className="text-xs text-muted text-center mt-4">暂无任务</p>}
      </div>

      <div className="p-2 border-t border-border space-y-2 shrink-0">
        <input value={newTitle} onChange={(e) => setNewTitle(e.target.value)} placeholder="任务标题"
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
        <input value={newPrompt} onChange={(e) => setNewPrompt(e.target.value)} placeholder="任务描述"
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
        <button onClick={handleCreate} className="w-full px-3 py-1.5 text-white rounded text-sm"
          style={{ background: "var(--color-primary)" }}>
          创建任务
        </button>
      </div>
    </div>
  );
}
```

- [ ] **Step 3: Commit**

```bash
git add desktop/src/components/panels/SoloPanel.tsx desktop/src/components/panels/TasksPanel.tsx
git commit -m "feat(desktop): add SoloPanel and TasksPanel"
```

---

### Task 6: AgentPanel + BrowserPanel + FigmaPanel

**Files:**
- Create: `desktop/src/components/panels/AgentPanel.tsx`
- Create: `desktop/src/components/panels/BrowserPanel.tsx`
- Create: `desktop/src/components/panels/FigmaPanel.tsx`

- [ ] **Step 1: 创建 AgentPanel.tsx**

Agent management: list builtin + custom agents, create, delete, run subagent.

```tsx
import { useState, useEffect } from "react";
import { tauriListAgents, tauriCreateAgent, tauriDeleteAgent, tauriListSubagents, tauriSubagentRun } from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function AgentPanel() {
  const [agents, setAgents] = useState<Array<{ name: string; description: string; model?: string; builtin: boolean }>>([]);
  const [subagents, setSubagents] = useState<Array<Record<string, unknown>>>([]);
  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newPrompt, setNewPrompt] = useState("");
  const [newModel, setNewModel] = useState("");

  const load = async () => {
    try {
      setAgents(await tauriListAgents());
      setSubagents(await tauriListSubagents());
    } catch {}
  };

  useEffect(() => { load(); }, []);

  const handleCreate = async () => {
    if (!newName.trim()) return;
    try {
      await tauriCreateAgent(newName, newDesc, newPrompt, newModel || undefined);
      setNewName(""); setNewDesc(""); setNewPrompt(""); setNewModel("");
      setShowCreate(false);
      load();
    } catch {}
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <div className="flex items-center">
          <Icon name="agent" size={16} className="text-primary" />
          <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">Agent</span>
        </div>
        <button onClick={() => setShowCreate(!showCreate)} className="text-xs text-muted hover:text-content">
          {showCreate ? "取消" : "+ 新建"}
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {showCreate && (
          <div className="mb-4 p-3 bg-surface-2 rounded space-y-2">
            <input value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="Agent 名称"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            <input value={newDesc} onChange={(e) => setNewDesc(e.target.value)} placeholder="描述"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            <input value={newModel} onChange={(e) => setNewModel(e.target.value)} placeholder="模型 (可选)"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            <textarea value={newPrompt} onChange={(e) => setNewPrompt(e.target.value)} placeholder="System Prompt" rows={4}
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none resize-none" />
            <button onClick={handleCreate} className="w-full px-3 py-1.5 text-white rounded text-sm"
              style={{ background: "var(--color-primary)" }}>
              创建
            </button>
          </div>
        )}

        {agents.map((agent) => (
          <div key={agent.name} className="flex items-center gap-2 px-3 py-2 hover:bg-surface-2 rounded group">
            <Icon name="agent" size={16} className="text-muted shrink-0" />
            <div className="flex-1 min-w-0">
              <div className="text-sm text-content truncate">{agent.name}</div>
              <div className="text-xs text-muted truncate">{agent.description}</div>
            </div>
            {agent.builtin ? (
              <span className="text-xs px-1.5 py-0.5 rounded shrink-0" style={{ background: "var(--bg-tertiary)", color: "var(--text-muted)" }}>内置</span>
            ) : (
              <button onClick={async () => { await tauriDeleteAgent(agent.name); load(); }}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
                <Icon name="close" size={14} />
              </button>
            )}
          </div>
        ))}
      </div>
    </div>
  );
}
```

- [ ] **Step 2: 创建 BrowserPanel.tsx**

Built-in browser via iframe with URL bar, navigation, and quick links.

```tsx
import { useState, useRef } from "react";
import { Icon } from "../common/Icons";

const QUICK_LINKS = [
  { name: "百度", url: "https://www.baidu.com" },
  { name: "Gitee", url: "https://gitee.com" },
  { name: "GitHub", url: "https://github.com" },
  { name: "MDN", url: "https://developer.mozilla.org" },
];

export function BrowserPanel() {
  const [url, setUrl] = useState("https://www.baidu.com");
  const [inputUrl, setInputUrl] = useState("https://www.baidu.com");
  const iframeRef = useRef<HTMLIFrameElement>(null);

  const navigate = (target: string) => {
    let finalUrl = target.trim();
    if (!finalUrl) return;
    if (!/^https?:\/\//.test(finalUrl)) {
      if (finalUrl.includes(".") && !finalUrl.includes(" ")) {
        finalUrl = `https://${finalUrl}`;
      } else {
        finalUrl = `https://www.baidu.com/s?wd=${encodeURIComponent(finalUrl)}`;
      }
    }
    setUrl(finalUrl);
    setInputUrl(finalUrl);
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center gap-1 px-2 h-9 bg-surface-2 border-b border-border shrink-0">
        <button onClick={() => window.history.back()} className="p-1 text-muted hover:text-content">
          <Icon name="chevronRight" size={16} className="rotate-180" />
        </button>
        <button onClick={() => iframeRef.current?.contentWindow?.location.reload()} className="p-1 text-muted hover:text-content">
          <Icon name="refresh" size={14} />
        </button>
        <input
          value={inputUrl}
          onChange={(e) => setInputUrl(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && navigate(inputUrl)}
          placeholder="输入 URL 或搜索..."
          className="flex-1 px-2 py-1 bg-base border border-border rounded text-xs text-content outline-none focus:border-primary"
        />
        <div className="flex items-center gap-1">
          {QUICK_LINKS.map((link) => (
            <button key={link.url} onClick={() => navigate(link.url)} title={link.name}
              className="px-1.5 py-0.5 text-xs text-muted hover:text-content rounded hover:bg-surface-3">
              {link.name}
            </button>
          ))}
        </div>
      </div>

      <iframe ref={iframeRef} src={url} className="flex-1 w-full bg-white" sandbox="allow-scripts allow-same-origin allow-forms" />
    </div>
  );
}
```

- [ ] **Step 3: 创建 FigmaPanel.tsx**

Figma URL → AI generates code. Framework selector + streaming output via figma-event.

```tsx
import { useState, useEffect, useRef } from "react";
import { tauriFigmaToCode, onFigmaEvent } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import { renderMarkdown } from "../../lib/markdown";

export function FigmaPanel() {
  const [figmaUrl, setFigmaUrl] = useState("");
  const [framework, setFramework] = useState("vue3");
  const [componentOnly, setComponentOnly] = useState(false);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState("");
  const unlistenRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => { if (unlistenRef.current) unlistenRef.current(); };
  }, []);

  const handleGenerate = async () => {
    if (!figmaUrl.trim()) return;
    setRunning(true);
    setResult("");
    try {
      const unlisten = await onFigmaEvent((data) => {
        if (data === "__DONE__") {
          setRunning(false);
          if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
        } else if (data === "__ERROR__") {
          setRunning(false);
          if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
        } else {
          setResult((prev) => prev + data);
        }
      });
      unlistenRef.current = unlisten;
      await tauriFigmaToCode(figmaUrl, framework, componentOnly);
    } catch {
      setRunning(false);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="figma" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">Figma 还原</span>
      </div>

      <div className="p-3 border-b border-border space-y-2 shrink-0">
        <input value={figmaUrl} onChange={(e) => setFigmaUrl(e.target.value)} disabled={running}
          placeholder="Figma 设计稿 URL..."
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary disabled:opacity-50" />
        <div className="flex items-center gap-2">
          <select value={framework} onChange={(e) => setFramework(e.target.value)} disabled={running}
            className="px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none">
            <option value="vue3">Vue 3</option>
            <option value="react">React</option>
            <option value="html">HTML/CSS</option>
          </select>
          <label className="flex items-center gap-1 text-xs text-muted">
            <input type="checkbox" checked={componentOnly} onChange={(e) => setComponentOnly(e.target.checked)} disabled={running} />
            仅组件
          </label>
          <button onClick={handleGenerate} disabled={running}
            className="ml-auto px-3 py-1.5 text-white rounded text-sm disabled:opacity-50"
            style={{ background: "var(--color-primary)" }}>
            {running ? "生成中..." : "生成代码"}
          </button>
        </div>
      </div>

      <div className="flex-1 overflow-y-auto p-4">
        {result ? (
          <div className="md-content text-content" dangerouslySetInnerHTML={{ __html: renderMarkdown(result) }} />
        ) : (
          <div className="flex items-center justify-center h-full text-muted text-sm">
            <div className="text-center">
              <Icon name="figma" size={32} className="mx-auto mb-2 opacity-50" />
              <p>输入 Figma URL 生成代码</p>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
```

- [ ] **Step 4: Commit**

```bash
git add desktop/src/components/panels/AgentPanel.tsx desktop/src/components/panels/BrowserPanel.tsx desktop/src/components/panels/FigmaPanel.tsx
git commit -m "feat(desktop): add AgentPanel, BrowserPanel, FigmaPanel"
```

---

### Task 7: 集成到 App.tsx

**Files:**
- Modify: `desktop/src/App.tsx`

- [ ] **Step 1: 更新 App.tsx 的 import 和 sidebarContent/bottomPanelContent**

在 `desktop/src/App.tsx` 中：

1. 追加 import 所有新面板：

```tsx
import { SettingsPanel } from "./components/panels/SettingsPanel";
import { SkillsPanel } from "./components/panels/SkillsPanel";
import { RulesPanel } from "./components/panels/RulesPanel";
import { MemoriesPanel } from "./components/panels/MemoriesPanel";
import { McpPanel } from "./components/panels/McpPanel";
import { ToolsPanel } from "./components/panels/ToolsPanel";
import { DiffPanel } from "./components/panels/DiffPanel";
import { ReviewPanel } from "./components/panels/ReviewPanel";
import { SoloPanel } from "./components/panels/SoloPanel";
import { TasksPanel } from "./components/panels/TasksPanel";
import { AgentPanel } from "./components/panels/AgentPanel";
import { BrowserPanel } from "./components/panels/BrowserPanel";
import { FigmaPanel } from "./components/panels/FigmaPanel";
```

2. 更新 `sidebarContent` 函数，替换默认 case：

```tsx
const sidebarContent = () => {
  switch (activeSidebar) {
    case "explorer": return <FileExplorer onFileOpen={handleFileOpen} />;
    case "search": return <SearchPanel />;
    case "git": return <GitPanel />;
    case "skills": return <SkillsPanel />;
    case "rules": return <RulesPanel />;
    case "memories": return <MemoriesPanel />;
    case "mcp": return <McpPanel />;
    case "tools": return <ToolsPanel />;
    case "settings": return <SettingsPanel />;
    default: return null;
  }
};
```

3. 更新 `bottomPanelContent` 函数：

```tsx
const bottomPanelContent = () => {
  switch (activeBottomPanel) {
    case "terminal": return <TerminalPanel />;
    case "diff": return <DiffPanel />;
    case "review": return <ReviewPanel />;
    case "solo": return <SoloPanel />;
    case "tasks": return <TasksPanel />;
    case "agent": return <AgentPanel />;
    case "browser": return <BrowserPanel />;
    case "figma": return <FigmaPanel />;
    default: return null;
  }
};
```

4. 更新底部面板 tab 按钮列表，展开为完整 8 个 tab：

找到底部面板的 tab 按钮区域，将 `(["terminal"] as BottomPanelTab[])` 替换为：

```tsx
{(["terminal", "diff", "review", "solo", "tasks", "agent", "browser", "figma"] as BottomPanelTab[]).map((tab) => (
```

5. 更新 `BottomPanelTab` 类型在 `types/index.ts` 中如果需要。

- [ ] **Step 2: 验证**

```bash
cd desktop && npx tsc --noEmit
```

Expected: 0 errors

- [ ] **Step 3: 构建验证**

```bash
cd desktop && npm run build
```

Expected: 成功

- [ ] **Step 4: Commit**

```bash
git add desktop/src/App.tsx
git commit -m "feat(desktop): integrate all P2-P3 panels into App layout"
```

---

## Self-Review Checklist

- [ ] `npx tsc --noEmit` 通过
- [ ] `npm run build` 构建成功
- [ ] 所有 13 个面板可从活动栏/底部面板访问
- [ ] SettingsPanel 可编辑并持久化到 localStorage
- [ ] SkillsPanel/RulesPanel/MemoriesPanel CRUD 正常
- [ ] DiffPanel 显示文件变更和 diff 内容
- [ ] ReviewPanel 可触发 AI 审查并流式显示
- [ ] SoloPanel 可启动/确认/取消 SOLO 模式
- [ ] BrowserPanel iframe 加载正常
- [ ] FigmaPanel 可触发代码生成
