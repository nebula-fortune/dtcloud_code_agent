import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { tauriSpecGenerate, onSpecEvent } from "../../lib/tauri";
import { formatError, parseCommandError } from "../../lib/utils";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { useToast } from "../common/useToast";
import { PanelHeader, PanelPrimaryButton } from "./PanelPrimitives";

/** Spec 规格生成器面板。
 *
 *  运行态拆成两层：busy = 后端调用未返回（停止按钮可用，停止后等待收尾），
 *  listening = 前端还在接收流式结果。停止只卸载监听，后端任务照常跑完；
 *  在 busy 结束前禁止再次生成，避免新旧两次的结果流混进同一个输出区。
 */
export function SpecPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [specReq, setSpecReq] = useState("");
  const [specResult, setSpecResult] = useState("");
  const [specError, setSpecError] = useState("");
  const [busy, setBusy] = useState(false);
  const [listening, setListening] = useState(false);
  const unlistenRef = useRef<UnlistenFn | null>(null);

  const handleStop = () => {
    unlistenRef.current?.();
    unlistenRef.current = null;
    setListening(false);
  };

  const handleSpec = async () => {
    if (!specReq.trim() || busy) return;
    setBusy(true);
    setListening(true);
    setSpecResult("");
    setSpecError("");
    // 先注册监听，再发起调用，确保捕获结果事件
    try {
      unlistenRef.current = await onSpecEvent((data) => {
        setSpecResult((prev) => prev + data);
      });
      await tauriSpecGenerate(specReq);
    } catch (e) {
      // 后端返回 SPEC_* 错误码时走 i18n 映射，否则用 formatError 兜底
      const parsed = parseCommandError(e, "spec.errors");
      if (parsed) {
        setSpecError(t(parsed.i18nKey, parsed.params ?? {}));
      } else {
        setSpecError(t("spec.failed", { error: formatError(e, t("error.operationFailed")) }));
      }
    } finally {
      unlistenRef.current?.();
      unlistenRef.current = null;
      setListening(false);
      setBusy(false);
    }
  };

  const handleCopy = async () => {
    if (!specResult) return;
    try {
      await navigator.clipboard.writeText(specResult);
      toast(t("spec.copied"), "success");
    } catch {
      toast(t("spec.copyFailed"), "error");
    }
  };

  return (
    <div className="flex flex-col h-full">
      <PanelHeader icon="fileCode" title={t("spec.title")} />

      <div className="flex-1 overflow-y-auto p-4">
        <div className="space-y-2">
          <textarea
            value={specReq}
            onChange={(e) => setSpecReq(e.target.value)}
            placeholder={t("spec.placeholder")}
            aria-label={t("spec.placeholder")}
            rows={4}
            className="w-full resize-y rounded border border-border bg-base px-2 py-1.5 text-sm text-content outline-none focus:border-primary"
          />
          <div className="flex items-center gap-2">
            {busy && listening && (
              <button
                onClick={handleStop}
                className="rounded border border-border px-3 py-1.5 text-xs text-muted transition-colors hover:text-content"
              >
                {t("spec.stop")}
              </button>
            )}
            {(() => {
              const generateButton = (
                <PanelPrimaryButton
                  onClick={handleSpec}
                  disabled={busy || !specReq.trim()}
                  className="!h-8 !w-auto shrink-0 !text-xs !font-normal"
                >
                  {busy ? (listening ? t("spec.generating") : t("spec.stopping")) : t("spec.generate")}
                </PanelPrimaryButton>
              );
              // 停止中（busy 但事件流已收尾）才提示"正在停止"；其余状态无 tooltip
              return busy && !listening
                ? <Tooltip content={t("spec.stopping")}>{generateButton}</Tooltip>
                : generateButton;
            })()}
          </div>
          {specError && (
            <p className="text-xs text-danger" role="alert">{specError}</p>
          )}
          {specResult && (
            <div className="mt-2">
              <div className="mb-1 flex items-center justify-between">
                <span className="text-xs text-muted">{t("spec.result")}</span>
                <Tooltip content={t("common.copy")}>
                  <button
                    onClick={handleCopy}
                    aria-label={t("common.copy")}
                    className="flex items-center gap-1 rounded px-1.5 py-0.5 text-xs text-muted hover:text-content"
                  >
                    <Icon name="copy" size={12} />
                    {t("common.copy")}
                  </button>
                </Tooltip>
              </div>
              <pre className="max-h-[55vh] overflow-y-auto whitespace-pre-wrap rounded bg-base p-2 font-mono text-xs text-content-2">{specResult}</pre>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
