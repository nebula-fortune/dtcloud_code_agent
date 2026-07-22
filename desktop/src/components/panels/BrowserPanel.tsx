import { useState, useRef, useCallback, useEffect } from "react";
import { Icon } from "../common/Icons";

interface ConsoleMessage {
  type: "error" | "warn" | "info";
  text: string;
  time: string;
}

interface BrowserPanelProps {
  onSendToChat?: (message: string) => void;
}

const QUICK_LINKS = [
  { name: "本地开发", url: "http://localhost:1420" },
  { name: "DTCloud", url: "http://www.dtcloud360.com" },
  { name: "百度", url: "https://www.baidu.com" },
  { name: "MDN", url: "https://developer.mozilla.org" },
];

export function BrowserPanel({ onSendToChat }: BrowserPanelProps) {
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
      onSendToChat(`浏览器控制台错误，请帮我分析并修复：\n\n[${msg.time}] ${msg.text}`);
    }
  }, [onSendToChat]);

  const refresh = useCallback(() => {
    const iframe = iframeRef.current;
    if (iframe?.contentWindow) {
      try { iframe.contentWindow.location.reload(); } catch {}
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
        <button onClick={goBack} className="p-1 text-muted hover:text-content" title="后退">
          <Icon name="chevronRight" size={16} className="rotate-180" />
        </button>
        <button onClick={goForward} className="p-1 text-muted hover:text-content" title="前进">
          <Icon name="chevronRight" size={16} />
        </button>
        <button onClick={refresh} className="p-1 text-muted hover:text-content" title="刷新">
          <Icon name="refresh" size={14} />
        </button>
        <input
          value={inputUrl}
          onChange={(e) => setInputUrl(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && navigate(inputUrl)}
          placeholder="输入 URL..."
          className="flex-1 px-2 py-1 bg-base border border-border rounded text-xs text-content outline-none focus:border-primary"
        />
        <div className="flex items-center gap-1">
          {QUICK_LINKS.map((link) => (
            <button key={link.url} onClick={() => navigate(link.url)} title={link.name}
              className="px-1.5 py-0.5 text-xs text-muted hover:text-content rounded hover:bg-surface-3">
              {link.name}
            </button>
          ))}
        </div>
        <button
          onClick={() => setShowLogs(!showLogs)}
          className={`px-1.5 py-0.5 text-xs rounded flex items-center gap-1 ${errorCount > 0 ? "text-red-400 bg-red-400/10" : "text-muted hover:text-content"}`}
          title="控制台日志"
        >
          <Icon name="terminal" size={12} />
          {errorCount > 0 && <span>{errorCount}</span>}
        </button>
      </div>

      {/* Content area: iframe + console */}
      <div className="flex-1 flex min-h-0">
        {/* Main iframe */}
        <iframe
          ref={iframeRef}
          src={url}
          className="flex-1 w-full bg-white"
          sandbox="allow-scripts allow-same-origin allow-forms allow-popups"
          onLoad={() => addLog("info", `页面已加载: ${url}`)}
          onError={() => addLog("error", `加载失败: ${url}`)}
        />

        {/* Console panel */}
        {showLogs && (
          <div className="w-80 border-l border-border bg-surface flex flex-col">
            <div className="flex items-center justify-between px-2 h-7 bg-surface-2 border-b border-border shrink-0">
              <span className="text-xs font-medium text-muted">控制台</span>
              <div className="flex items-center gap-1">
                <button onClick={() => setLogs([])} className="text-xs text-muted hover:text-content">清空</button>
                {onSendToChat && errorCount > 0 && (
                  <button
                    onClick={() => {
                      const errors = logs.filter((l) => l.type === "error");
                      const text = errors.map((e) => `[${e.time}] ${e.text}`).join("\n");
                      onSendToChat(`浏览器控制台错误，请帮我分析并修复：\n\n${text}`);
                    }}
                    className="text-xs text-blue-400 hover:text-blue-300"
                  >
                    发送到AI
                  </button>
                )}
              </div>
            </div>
            <div className="flex-1 overflow-y-auto font-mono text-xs p-1">
              {logs.length === 0 && (
                <div className="text-muted p-2">暂无日志。页面控制台输出会显示在这里。</div>
              )}
              {logs.map((msg, i) => (
                <div
                  key={i}
                  className={`px-1 py-0.5 border-b border-border/30 cursor-pointer hover:bg-surface-3 ${
                    msg.type === "error" ? "text-red-400" : msg.type === "warn" ? "text-yellow-400" : "text-muted"
                  }`}
                  onClick={() => msg.type === "error" && sendErrorToChat(msg)}
                  title={msg.type === "error" ? "点击发送到AI分析" : undefined}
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
