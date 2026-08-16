import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { tauriSpecGenerate, onSpecEvent } from "../../lib/tauri";
import { formatError, parseCommandError } from "../../lib/utils";
import { Icon } from "@dtcloud/shared-ui/components/Icons";

/**
 * Spec 规格生成器面板（独立侧边栏项）。
 *
 * 从原 ToolsPanel 拆出。输入需求描述，调用大模型流式生成结构化技术规格文档，
 * 结果逐字浮现（SSE delta）。错误走 SPEC_* 错误码 + i18n 映射。
 */
export function SpecPanel() {
  const { t } = useTranslation();
  const [specReq, setSpecReq] = useState("");
  const [specResult, setSpecResult] = useState("");
  const [specRunning, setSpecRunning] = useState(false);

  const handleSpec = async () => {
    if (!specReq.trim()) return;
    setSpecRunning(true);
    setSpecResult("");
    // 先注册监听，再发起调用，确保捕获结果事件
    let unlisten: UnlistenFn | undefined;
    try {
      unlisten = await onSpecEvent((data) => {
        setSpecResult((prev) => prev + data);
      });
      await tauriSpecGenerate(specReq);
    } catch (e) {
      // 后端返回 SPEC_* 错误码时走 i18n 映射，否则用 formatError 兜底
      const parsed = parseCommandError(e, "spec.errors");
      if (parsed) {
        setSpecResult(t(parsed.i18nKey, parsed.params ?? {}));
      } else {
        setSpecResult(t("spec.failed", { error: formatError(e, t("error.operationFailed")) }));
      }
    } finally {
      setSpecRunning(false);
      unlisten?.();
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="files" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("spec.title")}</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4">
        <div className="space-y-2">
          <textarea value={specReq} onChange={(e) => setSpecReq(e.target.value)}
            placeholder={t("spec.placeholder")}
            rows={4}
            className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none resize-y focus:border-primary" />
          <button onClick={handleSpec} disabled={specRunning}
            className="px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
            style={{ background: "var(--color-primary)" }}>
            {specRunning ? t("spec.generating") : t("spec.generate")}
          </button>
          {specResult && (
            <pre className="mt-2 p-2 bg-base rounded text-xs text-content-2 font-mono whitespace-pre-wrap max-h-[60vh] overflow-y-auto">{specResult}</pre>
          )}
        </div>
      </div>
    </div>
  );
}
