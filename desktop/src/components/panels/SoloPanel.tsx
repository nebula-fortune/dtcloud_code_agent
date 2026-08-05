import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { tauriSoloStart, tauriSoloConfirm, tauriSoloCancel, onSoloEvent } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import { renderMarkdown } from "../../lib/markdown";

interface SoloStep {
  title: string;
  status: "pending" | "running" | "done" | "error";
}

export function SoloPanel() {
  const { t } = useTranslation();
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
              const last = next[next.length - 1];
              if (last) last.status = "done";
              return next;
            });
            break;
          case "step_error":
            setSteps((prev) => {
              const next = [...prev];
              const last = next[next.length - 1];
              if (last) last.status = "error";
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
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("solo.header")}</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4 space-y-4">
        {/* Input */}
        <div className="flex gap-2">
          <input value={prompt} onChange={(e) => setPrompt(e.target.value)} disabled={running}
            placeholder={t("solo.placeholder")}
            className="flex-1 px-3 py-2 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary disabled:opacity-50" />
          {!running ? (
            <button onClick={handleStart} className="px-4 py-2 text-white rounded text-sm flex items-center gap-1"
              style={{ background: "var(--color-primary)" }}>
              <Icon name="play" size={16} /> {t("solo.start")}
            </button>
          ) : (
            <>
              <button onClick={handleConfirm} className="px-4 py-2 text-white rounded text-sm"
                style={{ background: "var(--color-success)" }}>
                {t("solo.confirm")}
              </button>
              <button onClick={handleCancel} className="px-4 py-2 text-white rounded text-sm"
                style={{ background: "var(--color-danger)" }}>
                {t("solo.stop")}
              </button>
            </>
          )}
        </div>

        {/* Plan */}
        {plan && (
          <div>
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">{t("solo.plan")}</h3>
            <div className="md-content p-3 bg-surface-2 rounded text-content" dangerouslySetInnerHTML={{ __html: renderMarkdown(plan) }} />
          </div>
        )}

        {/* Steps */}
        {steps.length > 0 && (
          <div>
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">{t("solo.steps")}</h3>
            <div className="space-y-1">
              {steps.map((step, i) => (
                <div key={i} className="flex items-center gap-2 px-3 py-1.5 bg-surface-2 rounded">
                  {step.status === "running" && <Icon name="loading" size={14} className="animate-spin text-primary shrink-0" />}
                  {step.status === "done" && (
                    <span className="shrink-0" style={{ color: "var(--color-success)" }}>
                      <Icon name="check" size={14} />
                    </span>
                  )}
                  {step.status === "error" && (
                    <span className="shrink-0" style={{ color: "var(--color-danger)" }}>
                      <Icon name="error" size={14} />
                    </span>
                  )}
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
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">{t("solo.output")}</h3>
            <pre className="p-3 bg-base rounded text-xs text-content-2 font-mono whitespace-pre-wrap max-h-60 overflow-y-auto">{output}</pre>
          </div>
        )}
      </div>
    </div>
  );
}
