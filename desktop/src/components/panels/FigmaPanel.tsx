import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { tauriFigmaToCode, onFigmaEvent } from "../../lib/tauri";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { renderMarkdown } from "../../lib/markdown";

export function FigmaPanel() {
  const { t } = useTranslation();
  const [figmaUrl, setFigmaUrl] = useState("");
  const [framework, setFramework] = useState("vue3");
  const [componentOnly, setComponentOnly] = useState(false);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState("");
  const [error, setError] = useState("");
  const unlistenRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => { if (unlistenRef.current) unlistenRef.current(); };
  }, []);

  const handleGenerate = async () => {
    if (!figmaUrl.trim()) return;
    // 先清上一次监听，避免重试时旧 handler 残留导致结果重复拼接
    if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
    setRunning(true);
    setResult("");
    setError("");
    try {
      // 契约：payload = {"event_type": "chunk|done|error", "data": "..."}
      const unlisten = await onFigmaEvent((event) => {
        switch (event.event_type) {
          case "chunk":
            setResult((prev) => prev + event.data);
            break;
          case "done":
            setRunning(false);
            if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
            break;
          case "error":
            setError(event.data);
            setRunning(false);
            if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
            break;
        }
      });
      unlistenRef.current = unlisten;
      await tauriFigmaToCode(figmaUrl, framework, componentOnly);
    } catch {
      // start 失败：已注册监听必须清理，避免重试叠加
      if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
      setRunning(false);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="figma" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("figma.restore")}</span>
      </div>

      <div className="p-3 border-b border-border space-y-2 shrink-0">
        <input value={figmaUrl} onChange={(e) => setFigmaUrl(e.target.value)} disabled={running}
          placeholder={t("figma.urlPlaceholder")}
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
            {t("figma.componentOnly")}
          </label>
          <button onClick={handleGenerate} disabled={running}
            className="ml-auto px-3 py-1.5 text-white rounded text-sm disabled:opacity-50"
            style={{ background: "var(--color-primary)" }}>
            {running ? t("figma.generating") : t("figma.generateCode")}
          </button>
        </div>
      </div>

      <div className="flex-1 overflow-y-auto p-4">
        {error && (
          <div className="mb-3 px-3 py-2 rounded text-sm"
            style={{ background: "var(--color-danger-light)", color: "var(--color-danger)" }}>
            {error}
          </div>
        )}
        {result ? (
          running ? (
            // 流式期间渲染纯文本，避免每个 chunk 全量 renderMarkdown（O(N²)）
            <pre className="text-sm text-content whitespace-pre-wrap break-words font-sans">{result}</pre>
          ) : (
            <div className="md-content text-content" dangerouslySetInnerHTML={{ __html: renderMarkdown(result) }} />
          )
        ) : (
          !error && (
            <div className="flex items-center justify-center h-full text-muted text-sm">
              <div className="text-center">
                <Icon name="figma" size={32} className="mx-auto mb-2 opacity-50" />
                <p>{t("figma.empty")}</p>
              </div>
            </div>
          )
        )}
      </div>
    </div>
  );
}
