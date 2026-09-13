import { useRef, useEffect, useState, forwardRef, useImperativeHandle } from "react";
import { useTranslation } from "react-i18next";
import "./monacoEnvironment";
// 只引入 Monaco editor API，避免把未使用的全部语言实现打进延迟 chunk。
import * as monaco from "monaco-editor/esm/vs/editor/editor.api";
import { tauriWriteFile, tauriCodeCompletion } from "../../lib/tauri";
import { getLanguage } from "../../lib/utils";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { EditorEmptyState } from "./EditorEmptyState";
import { loadMonacoLanguage } from "./monacoLanguages";
import type { EditorTab } from "../../types";

/** 从 localStorage 读编辑器设置（与设置中心 DesktopSettingsModal 写入的 key 一致） */
function readEditorSettings() {
  const DEFAULT = { fontSize: 14, tabSize: 4, wordWrap: false, minimap: true };
  try {
    const raw = localStorage.getItem("dtcloud-settings");
    if (raw) {
      const s = JSON.parse(raw);
      return {
        fontSize: Number(s.fontSize) || DEFAULT.fontSize,
        tabSize: Number(s.tabSize) || DEFAULT.tabSize,
        wordWrap: Boolean(s.wordWrap),
        minimap: s.minimap !== false,
      };
    }
  } catch {
    // localStorage 不可用或解析失败
  }
  return DEFAULT;
}

export interface CodeEditorHandle {
  /** 从 Monaco model 读实时内容（model 才是编辑中的真相，tab.content 只是初始快照）。 */
  getContent: (path: string) => string | null;
}

interface CodeEditorProps {
  tabs: EditorTab[];
  activeTabPath: string | null;
  onTabSwitch: (path: string) => void;
  onTabClose: (path: string) => void;
  /** 内容变化时只上报 dirty（内容留在 Monaco model，不再每次按键全量上传）。 */
  onDirty: (path: string) => void;
  onSave?: (path: string) => void;
  onSaveError?: (path: string) => void;
  revealPosition?: { path: string; line: number; column: number } | null;
  onRevealHandled?: () => void;
}

export const CodeEditor = forwardRef<CodeEditorHandle, CodeEditorProps>(function CodeEditor({
  tabs,
  activeTabPath,
  onTabSwitch,
  onTabClose,
  onDirty,
  onSave,
  onSaveError,
  revealPosition,
  onRevealHandled,
}, ref) {
  const containerRef = useRef<HTMLDivElement>(null);
  const editorRef = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const monacoModels = useRef<Map<string, monaco.editor.ITextModel>>(new Map());
  const tabRefs = useRef<Map<string, HTMLDivElement>>(new Map());
  const [completionLoading, setCompletionLoading] = useState(false);
  const { t } = useTranslation();

  useImperativeHandle(ref, () => ({
    getContent: (path: string) =>
      monacoModels.current.get(path)?.getValue() ?? null,
  }), []);

  // 用 ref 持有最新回调，避免回调引用变化触发 Monaco 重建（重建代价极大）。
  const onSaveRef = useRef(onSave);
  const onSaveErrorRef = useRef(onSaveError);
  const onDirtyRef = useRef(onDirty);
  useEffect(() => {
    onSaveRef.current = onSave;
    onSaveErrorRef.current = onSaveError;
    onDirtyRef.current = onDirty;
  }, [onSave, onSaveError, onDirty]);

  // Initialize Monaco（只在挂载时执行一次）
  useEffect(() => {
    if (!containerRef.current || editorRef.current) return;

    const es = readEditorSettings();
    // 颜色值与 @dtcloud/design-tokens/globals.css 保持一致（Monaco 主题只接受静态 hex）
    monaco.editor.defineTheme("dtcloud-dark", {
      base: "vs-dark",
      inherit: true,
      rules: [],
      colors: {
        "editor.background": "#111315",
        "editor.foreground": "#e6e9e9",
        "editor.lineHighlightBackground": "#1c2023",
        "editorGutter.background": "#111315",
        "editor.selectionBackground": "#49a58d45",
        "editor.inactiveSelectionBackground": "#49a58d25",
        "editorLineNumber.foreground": "#879196",
        "editorLineNumber.activeForeground": "#adb4b7",
        "editorCursor.foreground": "#5bb69e",
        "editorIndentGuide.background1": "#2d3337",
      },
    });
    monaco.editor.defineTheme("dtcloud-light", {
      base: "vs",
      inherit: true,
      rules: [],
      colors: {
        "editor.background": "#f4f6f6",
        "editor.foreground": "#202527",
        "editor.lineHighlightBackground": "#e8eceb",
        "editorGutter.background": "#f4f6f6",
        "editor.selectionBackground": "#197c6938",
        "editor.inactiveSelectionBackground": "#197c691f",
        "editorLineNumber.foreground": "#626d72",
        "editorLineNumber.activeForeground": "#4e585c",
        "editorCursor.foreground": "#197c69",
        "editorIndentGuide.background1": "#d8dddc",
      },
    });

    const applyEditorTheme = () => {
      const light = document.documentElement.getAttribute("data-theme") === "light";
      monaco.editor.setTheme(light ? "dtcloud-light" : "dtcloud-dark");
    };
    const themeName = document.documentElement.getAttribute("data-theme") === "light" ? "dtcloud-light" : "dtcloud-dark";
    editorRef.current = monaco.editor.create(containerRef.current, {
      theme: themeName,
      fontSize: es.fontSize,
      fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
      minimap: { enabled: es.minimap },
      wordWrap: es.wordWrap ? "on" : "off",
      automaticLayout: true,
      scrollBeyondLastLine: false,
      tabSize: es.tabSize,
    });
    const themeObserver = new MutationObserver(applyEditorTheme);
    themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });

    // Register AI inline completion provider
    // 防抖定时器：连续触发（连续打字）时取消上一次等待，减少补全请求次数
    let completionTimer: number | null = null;
    monaco.languages.registerInlineCompletionsProvider(["python", "typescript", "javascript", "rust", "json"], {
      provideInlineCompletions: async (model, position, _context, token) => {
        if (completionTimer !== null) window.clearTimeout(completionTimer);
        await new Promise<void>((resolve) => {
          completionTimer = window.setTimeout(() => {
            completionTimer = null;
            resolve();
          }, 300);
        });
        if (token.isCancellationRequested) return { items: [] };

        // 只读取光标前后各约 3000 字符，避免每次触发都 getValue() 全量拷贝文档
        const offset = model.getOffsetAt(position);
        const prefixStart = model.getPositionAt(Math.max(0, offset - 3000));
        const suffixEnd = model.getPositionAt(Math.min(model.getValueLength(), offset + 3000));
        const prefix = model.getValueInRange(monaco.Range.fromPositions(prefixStart, position));
        const suffix = model.getValueInRange(monaco.Range.fromPositions(position, suffixEnd));
        const language = model.getLanguageId();

        try {
          setCompletionLoading(true);
          const result = await tauriCodeCompletion(
            model.uri.fsPath,
            prefix,
            suffix,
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
        const path = activeModel.uri.fsPath;
        const content = activeModel.getValue();
        tauriWriteFile(path, content).then(() => {
          onSaveRef.current?.(path);
        }).catch(() => {
          // 保存失败时保留 dirty 状态，避免误导用户。
          onSaveErrorRef.current?.(path);
        });
      }
    });

    // 监听设置变化（设置中心改字号/Tab/换行/小地图时实时跟随）：
    // storage 事件只跨窗口触发，同窗口写入靠设置中心派发的 dtcloud:settings 自定义事件。
    const applyEditorSettings = () => {
      if (!editorRef.current) return;
      const es = readEditorSettings();
      editorRef.current.updateOptions({
        fontSize: es.fontSize,
        tabSize: es.tabSize,
        wordWrap: es.wordWrap ? "on" : "off",
        minimap: { enabled: es.minimap },
      });
    };
    const onStorage = (e: StorageEvent) => {
      if (e.key === "dtcloud-settings") applyEditorSettings();
    };
    window.addEventListener("storage", onStorage);
    window.addEventListener("dtcloud:settings", applyEditorSettings);

    // 拷贝到局部变量供 cleanup 使用（ref.current 在 cleanup 时已可能变化）。
    const models = monacoModels.current;
    return () => {
      window.removeEventListener("storage", onStorage);
      window.removeEventListener("dtcloud:settings", applyEditorSettings);
      themeObserver.disconnect();
      // 卸载时清掉未决的补全防抖定时器
      if (completionTimer !== null) window.clearTimeout(completionTimer);
      // 卸载时连 model 一起释放，否则 monacoModels 里的 model 永久泄漏。
      editorRef.current?.dispose();
      editorRef.current = null;
      for (const [, model] of models) {
        model.dispose();
      }
      models.clear();
    };
  }, []);

  // Sync models with tabs
  useEffect(() => {
    tabs.forEach((tab) => {
      if (!monacoModels.current.has(tab.path)) {
        const language = getLanguage(tab.path);
        const model = monaco.editor.createModel(tab.content, "plaintext", monaco.Uri.file(tab.path));
        monacoModels.current.set(tab.path, model);
        void loadMonacoLanguage(language).then(() => {
          if (!model.isDisposed()) monaco.editor.setModelLanguage(model, language);
        }).catch(() => {
          // 语言包加载失败时保留纯文本编辑能力，不阻断文件打开。
        });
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

  // 搜索结果打开文件后定位到命中行列，消费位置后避免重复跳转。
  useEffect(() => {
    if (!revealPosition || revealPosition.path !== activeTabPath || !editorRef.current) return;
    const model = monacoModels.current.get(revealPosition.path);
    if (!model) return;
    const line = Math.min(Math.max(revealPosition.line, 1), model.getLineCount());
    const column = Math.min(Math.max(revealPosition.column, 1), model.getLineMaxColumn(line));
    editorRef.current.setPosition({ lineNumber: line, column });
    editorRef.current.revealPositionInCenter({ lineNumber: line, column });
    onRevealHandled?.();
  }, [activeTabPath, onRevealHandled, revealPosition, tabs]);

  // Content change listener：只标 dirty，不把整个文件字符串塞进 React state
  // （旧实现每个按键都 getValue() 全量上传 → App 整棵树重渲染）。
  useEffect(() => {
    if (!editorRef.current) return;
    const disposable = editorRef.current.onDidChangeModelContent(() => {
      const model = editorRef.current?.getModel();
      if (model && activeTabPath) {
        onDirtyRef.current(activeTabPath);
      }
    });
    return () => disposable.dispose();
  }, [activeTabPath]);

  if (tabs.length === 0) {
    return <EditorEmptyState />;
  }

  return (
    <div className="flex flex-col flex-1 min-h-0">
      {/* Tab bar */}
      <div
        className="flex items-center bg-surface-2 border-b border-border shrink-0 overflow-x-auto"
        role="tablist"
        aria-label={t("codeEditor.openFiles")}
      >
        {tabs.map((tab) => (
          <div
            key={tab.path}
            ref={(element) => {
              if (element) tabRefs.current.set(tab.path, element);
              else tabRefs.current.delete(tab.path);
            }}
            onClick={() => onTabSwitch(tab.path)}
            onMouseDown={(e) => {
              if (e.button === 1) {
                e.preventDefault();
                onTabClose(tab.path);
              }
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                onTabSwitch(tab.path);
                return;
              }
              if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) return;
              e.preventDefault();
              const currentIndex = tabs.findIndex((item) => item.path === tab.path);
              const nextIndex = e.key === "Home"
                ? 0
                : e.key === "End"
                  ? tabs.length - 1
                  : (currentIndex + (e.key === "ArrowLeft" ? -1 : 1) + tabs.length) % tabs.length;
              const nextPath = tabs[nextIndex]?.path;
              if (!nextPath) return;
              onTabSwitch(nextPath);
              requestAnimationFrame(() => tabRefs.current.get(nextPath)?.focus());
            }}
            onFocus={() => {
              if (activeTabPath !== tab.path) onTabSwitch(tab.path);
            }}
            role="tab"
            aria-selected={activeTabPath === tab.path}
            tabIndex={activeTabPath === tab.path ? 0 : -1}
            className={`flex items-center gap-2 px-3 py-1.5 text-xs cursor-pointer border-r border-border whitespace-nowrap focus-visible:outline-none ${
              activeTabPath === tab.path
                ? "bg-base text-content"
                : "text-muted hover:bg-surface-3"
            }`}
          >
            <span>{tab.name}</span>
            {tab.dirty && <span className="w-1.5 h-1.5 rounded-full" style={{ background: "var(--color-warning)" }} />}
            <Tooltip content={t("codeEditor.closeTab", { name: tab.name })}>
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  onTabClose(tab.path);
                }}
                className="w-5 h-5 inline-flex items-center justify-center rounded hover:text-content hover:bg-surface-3"
                aria-label={t("codeEditor.closeTab", { name: tab.name })}
              >
                <Icon name="close" size={14} />
              </button>
            </Tooltip>
          </div>
        ))}
        {completionLoading && (
          <div className="ml-auto px-3 text-xs text-muted flex items-center gap-1">
            <Icon name="loading" size={12} className="animate-spin" />
            {t("codeEditor.aiCompleting")}
          </div>
        )}
      </div>

      {/* Monaco container */}
      <div ref={containerRef} className="flex-1 min-h-0" />
    </div>
  );
});
