import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { tauriFigmaToCode, onFigmaEvent } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import { renderMarkdown } from "../../lib/markdown";

export function FigmaPanel() {
  const { t } = useTranslation();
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
        {result ? (
          <div className="md-content text-content" dangerouslySetInnerHTML={{ __html: renderMarkdown(result) }} />
        ) : (
          <div className="flex items-center justify-center h-full text-muted text-sm">
            <div className="text-center">
              <Icon name="figma" size={32} className="mx-auto mb-2 opacity-50" />
              <p>{t("figma.empty")}</p>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
