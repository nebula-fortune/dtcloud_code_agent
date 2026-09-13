import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { tauriSoloStart, tauriSoloConfirm, tauriSoloCancel, onSoloEvent } from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { PanelHeader, PanelPrimaryButton } from "./PanelPrimitives";
import { renderMarkdown } from "../../lib/markdown";

interface SoloStep {
  title: string;
  status: "pending" | "running" | "done" | "error";
}

export function SoloPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [prompt, setPrompt] = useState("");
  const [plan, setPlan] = useState("");
  const [steps, setSteps] = useState<SoloStep[]>([]);
  const [running, setRunning] = useState(false);
  const unlistenRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => { if (unlistenRef.current) unlistenRef.current(); };
  }, []);

  const handleStart = async () => {
    if (!prompt.trim()) return;
    // 先清上一次监听，避免重试时旧 handler 残留导致步骤/计划重复拼接
    if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
    setRunning(true);
    setPlan("");
    setSteps([]);

    try {
      const unlisten = await onSoloEvent((event) => {
        switch (event.event_type) {
          case "plan":
            setPlan((prev) => prev + event.data);
            break;
          case "step_start":
            // step_start 的 data 是纯文本步骤标题（如 "步骤 1"），不是 JSON
            setSteps((prev) => [...prev, { title: event.data, status: "running" }]);
            break;
          case "step_done":
            // 不可变更新：返回新数组 + 新对象；乱序事件（无 running 项）时跳过
            setSteps((prev) => {
              if (prev.length === 0) return prev;
              return prev.map((s, idx) =>
                idx === prev.length - 1 ? { ...s, status: "done" as const } : s
              );
            });
            break;
          case "step_error":
            setSteps((prev) => {
              if (prev.length === 0) return prev;
              return prev.map((s, idx) =>
                idx === prev.length - 1 ? { ...s, status: "error" as const } : s
              );
            });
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
    } catch (e) {
      // start 失败：已注册监听必须清理，避免重试叠加
      if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
      setRunning(false);
      toast(formatError(e, t("error.operationFailed")), "error");
    }
  };

  const handleConfirm = async () => {
    try { await tauriSoloConfirm(); } catch (e) {
      toast(formatError(e, t("error.operationFailed")), "error");
    }
  };

  const handleCancel = async () => {
    try { await tauriSoloCancel(); } catch (e) {
      toast(formatError(e, t("error.operationFailed")), "error");
    }
    setRunning(false);
    if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
  };

  return (
    <div className="flex flex-col h-full">
      <PanelHeader icon="solo" title={t("solo.header")} />

      <div className="flex-1 overflow-y-auto p-4 space-y-4">
        {/* Input */}
        <div className="flex gap-2">
          <input value={prompt} onChange={(e) => setPrompt(e.target.value)} disabled={running}
            placeholder={t("solo.placeholder")}
            aria-label={t("solo.placeholder")}
            className="flex-1 px-3 py-2 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary disabled:opacity-50" />
          {!running ? (
            <PanelPrimaryButton onClick={handleStart} disabled={!prompt.trim()} className="!h-9 !w-auto shrink-0">
              <Icon name="play" size={16} /> {t("solo.start")}
            </PanelPrimaryButton>
          ) : (
            <>
              <button onClick={handleConfirm} className="shrink-0 rounded bg-success px-4 py-2 text-sm text-white">
                {t("solo.confirm")}
              </button>
              <button onClick={handleCancel} className="shrink-0 rounded bg-danger px-4 py-2 text-sm text-white">
                {t("solo.stop")}
              </button>
            </>
          )}
        </div>

        {/* Plan */}
        {plan && (
          <div>
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">{t("solo.plan")}</h3>
            {running ? (
              // 流式期间渲染纯文本，结束后才一次性 renderMarkdown
              <pre className="p-3 bg-surface-2 rounded text-sm text-content whitespace-pre-wrap break-words font-sans">{plan}</pre>
            ) : (
              <div className="md-content p-3 bg-surface-2 rounded text-content" dangerouslySetInnerHTML={{ __html: renderMarkdown(plan) }} />
            )}
          </div>
        )}

        {/* Steps */}
        {steps.length > 0 && (
          <div>
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">{t("solo.steps")}</h3>
            <div className="space-y-1">
              {steps.map((step, i) => (
                <div key={`${i}:${step.title}`} className="flex items-center gap-2 px-3 py-1.5 bg-surface-2 rounded">
                  {step.status === "running" && <Icon name="loading" size={14} className="animate-spin text-primary shrink-0" />}
                  {step.status === "done" && (
                    <span className="shrink-0 text-success">
                      <Icon name="check" size={14} />
                    </span>
                  )}
                  {step.status === "error" && (
                    <span className="shrink-0 text-danger">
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
      </div>
    </div>
  );
}
