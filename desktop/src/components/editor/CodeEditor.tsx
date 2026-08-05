import { useRef, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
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
  onSave?: (path: string) => void;
  onSaveError?: (path: string) => void;
}

export function CodeEditor({
  tabs,
  activeTabPath,
  onTabSwitch,
  onTabClose,
  onContentChange,
  onSave,
  onSaveError,
}: CodeEditorProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const editorRef = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const monacoModels = useRef<Map<string, monaco.editor.ITextModel>>(new Map());
  const [completionLoading, setCompletionLoading] = useState(false);
  const { t } = useTranslation();

  // 用 ref 持有最新回调，避免回调引用变化触发 Monaco 重建（重建代价极大）。
  const onSaveRef = useRef(onSave);
  const onSaveErrorRef = useRef(onSaveError);
  useEffect(() => {
    onSaveRef.current = onSave;
    onSaveErrorRef.current = onSaveError;
  }, [onSave, onSaveError]);

  // Initialize Monaco（只在挂载时执行一次）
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
          onSaveRef.current?.(path);
        }).catch(() => {
          // 保存失败时保留 dirty 状态，避免误导用户。
          onSaveErrorRef.current?.(path);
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
          <div>{t("app.name")}</div>
          <div className="text-xs">{t("codeEditor.openFileToEdit")}</div>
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
              }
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
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onTabClose(tab.path);
              }}
              className="w-5 h-5 inline-flex items-center justify-center rounded hover:text-content hover:bg-surface-3"
              title={t("codeEditor.closeTab", { name: tab.name })}
              aria-label={t("codeEditor.closeTab", { name: tab.name })}
            >
              <Icon name="close" size={14} />
            </button>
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
}
