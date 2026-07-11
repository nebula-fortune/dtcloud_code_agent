import { useState, useRef } from "react";
import { Icon } from "../common/Icons";

const QUICK_LINKS = [
  { name: "百度", url: "https://www.baidu.com" },
  { name: "Gitee", url: "https://gitee.com" },
  { name: "GitHub", url: "https://github.com" },
  { name: "MDN", url: "https://developer.mozilla.org" },
];

export function BrowserPanel() {
  const [url, setUrl] = useState("https://www.baidu.com");
  const [inputUrl, setInputUrl] = useState("https://www.baidu.com");
  const iframeRef = useRef<HTMLIFrameElement>(null);

  const navigate = (target: string) => {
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
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center gap-1 px-2 h-9 bg-surface-2 border-b border-border shrink-0">
        <button onClick={() => window.history.back()} className="p-1 text-muted hover:text-content">
          <Icon name="chevronRight" size={16} className="rotate-180" />
        </button>
        <button onClick={() => iframeRef.current?.contentWindow?.location.reload()} className="p-1 text-muted hover:text-content">
          <Icon name="refresh" size={14} />
        </button>
        <input
          value={inputUrl}
          onChange={(e) => setInputUrl(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && navigate(inputUrl)}
          placeholder="输入 URL 或搜索..."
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
      </div>

      <iframe ref={iframeRef} src={url} className="flex-1 w-full bg-white" sandbox="allow-scripts allow-same-origin allow-forms" />
    </div>
  );
}
