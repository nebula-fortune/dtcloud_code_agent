import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "../../lib/errorMessage";
import { renderMarkdown } from "../../lib/markdown";
import { Icon } from "../Icons";
import type { PanelStreamEvent } from "../../types/review";

/**
 * 审查面板的端适配层：订阅审查事件流并启动审查，返回清理函数
 * （取消订阅/中断请求）。desktop 注入 Tauri 事件，webui 注入 SSE。
 */
export interface ReviewTransport {
  start(paths: string[], onEvent: (event: PanelStreamEvent) => void): Promise<() => void>;
}

interface ReviewPanelProps {
  transport: ReviewTransport;
  /** 聊天入口传入的本轮文件；空 = 审查整个工作区 */
  paths?: string[];
}

export function ReviewPanel({ transport, paths = [] }: ReviewPanelProps) {
  const { t } = useTranslation();
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState("");
  const [error, setError] = useState("");
  const cleanupRef = useRef<(() => void) | null>(null);
  // B3：SSE chunk 合帧缓冲——逐 chunk setState 全量复制+每 token 重渲染；
  // 缓冲到 ref，rAF（无 rAF 环境退化 setTimeout 16ms）合帧 flush。
  const pendingChunkRef = useRef("");
  const flushHandleRef = useRef<number | null>(null);
  const flushChunk = () => {
    flushHandleRef.current = null;
    const chunk = pendingChunkRef.current;
    if (!chunk) return;
    pendingChunkRef.current = "";
    setResult((prev) => prev + chunk);
  };
  const scheduleFlush = () => {
    if (flushHandleRef.current !== null) return;
    flushHandleRef.current =
      typeof requestAnimationFrame === "function"
        ? requestAnimationFrame(flushChunk)
        : (setTimeout(flushChunk, 16) as unknown as number);
  };
  const cancelFlush = () => {
    if (flushHandleRef.current === null) return;
    if (typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(flushHandleRef.current);
    } else {
      clearTimeout(flushHandleRef.current);
    }
    flushHandleRef.current = null;
  };
  // start() 是异步的：await 期间卸载时 cleanupRef 尚为 null，
  // 卸载清理拿不到它——用 disposedRef 在 start resolve 后补做清理。
  const disposedRef = useRef(false);
  const transportRef = useRef(transport);
  transportRef.current = transport;

  useEffect(() => {
    return () => {
      disposedRef.current = true;
      cancelFlush();
      flushChunk(); // 残余缓冲落地（组件已卸载，setState 为 no-op 安全）
      cleanupRef.current?.();
    };
  }, []);

  const handleReview = async () => {
    // 进入前先清掉上一次未结算的监听器，避免重试时旧 handler 残留导致结果重复拼接
    cleanupRef.current?.();
    cleanupRef.current = null;
    cancelFlush();
    flushChunk();
    setRunning(true);
    setResult("");
    setError("");
    const settleCleanup = () => {
      cleanupRef.current?.();
      cleanupRef.current = null;
    };
    try {
      const cleanup = await transportRef.current.start(paths, (event) => {
        switch (event.event_type) {
          case "chunk":
            pendingChunkRef.current += event.data;
            scheduleFlush();
            break;
          case "done":
            cancelFlush();
            flushChunk();
            setRunning(false);
            settleCleanup();
            break;
          case "error":
            cancelFlush();
            flushChunk();
            setError(event.data);
            setRunning(false);
            settleCleanup();
            break;
        }
      });
      if (disposedRef.current) {
        // await start 期间组件已卸载：立即清理，不写已死组件的 ref。
        cleanup();
        return;
      }
      cleanupRef.current = cleanup;
    } catch (e) {
      // start 调用失败：监听器必须清理；错误必须可见（不能只弹回按钮）
      settleCleanup();
      setError(errorMessage(e, t("error.operationFailed")));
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

      {/* role=log（隐含 aria-live=polite）：审查结果流式追加时读屏可感知，
          与聊天消息区同款语义；错误另有 role=alert。 */}
      <div className="flex-1 overflow-y-auto p-4" role="log">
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
