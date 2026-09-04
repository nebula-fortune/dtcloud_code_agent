import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { tauriCodeReview, onReviewEvent } from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { renderMarkdown } from "../../lib/markdown";

interface ReviewPanelProps {
  paths?: string[];
}

export function ReviewPanel({ paths = [] }: ReviewPanelProps) {
  const { t } = useTranslation();
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState("");
  const [error, setError] = useState("");
  const unlistenRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => { if (unlistenRef.current) unlistenRef.current(); };
  }, []);

  const handleReview = async () => {
    // 进入前先清掉上一次未结算的监听器，避免重试时旧 handler 残留导致结果重复拼接
    if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
    setRunning(true);
    setResult("");
    setError("");
    try {
      // 契约：payload = {"event_type": "chunk|done|error", "data": "..."}
      const unlisten = await onReviewEvent((event) => {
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
      await tauriCodeReview(paths);
    } catch (e) {
      // start 调用失败：已注册的监听器必须清理，否则下次重试会叠加；
      // 同时给出可见错误——此前失败后按钮弹回但页面无任何反馈
      if (unlistenRef.current) { unlistenRef.current(); unlistenRef.current = null; }
      setError(formatError(e, t("error.operationFailed")));
      setRunning(false);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="review" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("review.header")}</span>
        <button onClick={handleReview} disabled={running}
          className="ml-auto px-3 py-1 text-white rounded text-xs disabled:opacity-50"
          style={{ background: "var(--color-primary)" }}>
          {running ? t("review.running") : t("review.start")}
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-4">
        {paths.length > 0 && (
          <div className="mb-3 text-xs text-muted">
            {t("review.scope", { count: paths.length })}
          </div>
        )}
        {error && (
          <div
            className="mb-3 px-3 py-2 rounded text-sm"
            style={{ background: "var(--color-danger-light)", color: "var(--color-danger)" }}
            role="alert"
          >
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
                <Icon name="review" size={32} className="mx-auto mb-2 opacity-50" />
                <p>{t("review.empty")}</p>
              </div>
            </div>
          )
        )}
      </div>
    </div>
  );
}
