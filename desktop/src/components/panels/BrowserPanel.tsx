import { useState, useRef, useCallback, useEffect, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";

interface ConsoleMessage {
  type: "error" | "warn" | "info";
  text: string;
  time: string;
}

interface BrowserPanelProps {
  onSendToChat?: (message: string) => void;
}

const QUICK_LINKS = [
  { labelKey: "browser.quickLink.local", url: "http://localhost:1420" },
  { labelKey: "browser.quickLink.dtcloud", url: "http://www.dtcloud360.com" },
  { labelKey: "browser.quickLink.baidu", url: "https://www.baidu.com" },
  { labelKey: "browser.quickLink.mdn", url: "https://developer.mozilla.org" },
];

export function BrowserPanel({ onSendToChat }: BrowserPanelProps) {
  const { t } = useTranslation();
  const quickLinks = useMemo(
    () => QUICK_LINKS.map((l) => ({ ...l, name: t(l.labelKey) })),
    [t]
  );
  const [url, setUrl] = useState("http://localhost:1420");
  const [inputUrl, setInputUrl] = useState("http://localhost:1420");
  const [logs, setLogs] = useState<ConsoleMessage[]>([]);
  const [showLogs, setShowLogs] = useState(true);
  const iframeRef = useRef<HTMLIFrameElement>(null);
  const logsEndRef = useRef<HTMLDivElement>(null);

  const navigate = useCallback((target: string) => {
    let finalUrl = target.trim();
    if (!finalUrl) return;
    if (!/^https?:\/\//.test(finalUrl)) {
      if (finalUrl.includes(".") && !finalUrl.includes(" ")) {
        finalUrl = `https://${finalUrl}`;
      } else {
        finalUrl = `https://www.baidu.com/s?wd=${encodeURIComponent(finalUrl)}`;
      }
    }
    setUrl(finalUrl);
    setInputUrl(finalUrl);
    setLogs([]);
  }, []);

  const addLog = useCallback((type: ConsoleMessage["type"], text: string) => {
    const time = new Date().toLocaleTimeString("zh-CN", { hour12: false });
    setLogs((prev) => [...prev.slice(-100), { type, text, time }]);
  }, []);

  const sendErrorToChat = useCallback((msg: ConsoleMessage) => {
    if (onSendToChat) {
      onSendToChat(`${t("browser.consoleErrorPrefix")}\n\n[${msg.time}] ${msg.text}`);
    }
  }, [onSendToChat, t]);

  const refresh = useCallback(() => {
    // 重赋 src 触发重载，比 location.reload() 更可靠（不依赖跨源访问权限）
    const iframe = iframeRef.current;
    if (iframe?.contentWindow) {
      try { iframe.contentWindow.location.reload(); return; } catch {}
    }
    // 兜底：重赋 src（注意保留当前 src 而非 url state，避免与地址栏不同步）
    if (iframe) {
      const current = iframe.src;
      iframe.src = "about:blank";
      iframe.src = current;
    }
  }, []);

  const goBack = useCallback(() => {
    const iframe = iframeRef.current;
    if (iframe?.contentWindow) {
      try { iframe.contentWindow.history.back(); } catch {}
    }
  }, []);

  const goForward = useCallback(() => {
    const iframe = iframeRef.current;
    if (iframe?.contentWindow) {
      try { iframe.contentWindow.history.forward(); } catch {}
    }
  }, []);

  useEffect(() => {
    logsEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [logs]);

  const errorCount = logs.filter((l) => l.type === "error").length;

  return (
    <div className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="flex items-center gap-1 px-2 h-9 bg-surface-2 border-b border-border shrink-0">
        <Tooltip content={t("browser.back")}>
          <button onClick={goBack} aria-label={t("browser.back")} className="p-1 text-muted hover:text-content">
            <Icon name="chevronRight" size={16} className="rotate-180" />
          </button>
        </Tooltip>
        <Tooltip content={t("browser.forward")}>
          <button onClick={goForward} aria-label={t("browser.forward")} className="p-1 text-muted hover:text-content">
            <Icon name="chevronRight" size={16} />
          </button>
        </Tooltip>
        <Tooltip content={t("browser.reload")}>
          <button onClick={refresh} aria-label={t("browser.reload")} className="p-1 text-muted hover:text-content">
            <Icon name="refresh" size={14} />
          </button>
        </Tooltip>
        <input
          value={inputUrl}
          onChange={(e) => setInputUrl(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) navigate(inputUrl); }}
          placeholder={t("browser.urlPlaceholder")}
          className="flex-1 px-2 py-1 bg-base border border-border rounded text-xs text-content outline-none focus:border-primary"
        />
        <div className="flex items-center gap-1">
          {quickLinks.map((link) => (
            <Tooltip key={link.url} content={link.name}>
              <button onClick={() => navigate(link.url)}
                className="px-1.5 py-0.5 text-xs text-muted hover:text-content rounded hover:bg-surface-3">
                {link.name}
              </button>
            </Tooltip>
          ))}
        </div>
        <Tooltip content={t("browser.consoleLogs")}>
          <button
            onClick={() => setShowLogs(!showLogs)}
            aria-label={t("browser.consoleLogs")}
            className={`px-1.5 py-0.5 text-xs rounded flex items-center gap-1 ${errorCount > 0 ? "" : "text-muted hover:text-content"}`}
            style={errorCount > 0 ? { color: "var(--color-danger)", background: "var(--color-danger-light)" } : undefined}
          >
            <Icon name="terminal" size={12} />
            {errorCount > 0 && <span>{errorCount}</span>}
          </button>
        </Tooltip>
      </div>

      {/* Content area: iframe + console */}
      <div className="flex-1 flex min-h-0">
        {/* Main iframe.
            保留 allow-same-origin：浏览器面板主要承载 localhost webui（自身 SPA，需同源+脚本），
            去掉它会让 webui 无法运行 + 后退/前进/刷新 API 全失效。
            外部 URL 的 XSS 风险由桌面端 Tauri 沙箱整体兜底。 */}
        <iframe
          ref={iframeRef}
          src={url}
          className="flex-1 w-full bg-white"
          sandbox="allow-scripts allow-same-origin allow-forms allow-popups"
          onLoad={() => addLog("info", t("browser.pageLoaded", { url }))}
        />

        {/* Console panel */}
        {showLogs && (
          <div className="w-80 border-l border-border bg-surface flex flex-col">
            <div className="flex items-center justify-between px-2 h-7 bg-surface-2 border-b border-border shrink-0">
              <span className="text-xs font-medium text-muted">{t("browser.console")}</span>
              <div className="flex items-center gap-1">
                <button onClick={() => setLogs([])} className="text-xs text-muted hover:text-content">{t("browser.clear")}</button>
                {onSendToChat && errorCount > 0 && (
                  <button
                    onClick={() => {
                      const errors = logs.filter((l) => l.type === "error");
                      const text = errors.map((e) => `[${e.time}] ${e.text}`).join("\n");
                      onSendToChat(`${t("browser.consoleErrorPrefix")}\n\n${text}`);
                    }}
                    className="text-xs hover:opacity-80"
                    style={{ color: "var(--color-info)" }}
                  >
                    {t("browser.sendToChat")}
                  </button>
                )}
              </div>
            </div>
            <div className="flex-1 overflow-y-auto font-mono text-xs p-1">
              {logs.length === 0 && (
                <div className="text-muted p-2">{t("browser.noLogs")}</div>
              )}
              {logs.map((msg, i) => (
                <div
                  key={`${i}:${msg.type}:${msg.text.slice(0, 20)}`}
                  className={`px-1 py-0.5 border-b border-border/30 cursor-pointer hover:bg-surface-3 ${
                    msg.type === "error" || msg.type === "warn" ? "" : "text-muted"
                  }`}
                  style={msg.type === "error" ? { color: "var(--color-danger)" } : msg.type === "warn" ? { color: "var(--color-warning)" } : undefined}
                  onClick={() => msg.type === "error" && sendErrorToChat(msg)}
                  title={msg.type === "error" ? t("browser.clickToSend") : undefined}
                >
                  <span className="text-muted/60">{msg.time}</span> {msg.text}
                </div>
              ))}
              <div ref={logsEndRef} />
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
