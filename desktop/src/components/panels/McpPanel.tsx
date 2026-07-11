import { useState, useEffect } from "react";
import { tauriListMcpServers, tauriInstallMcpServer, tauriUninstallMcpServer } from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function McpPanel() {
  const [servers, setServers] = useState<Array<{ name: string; git_url: string; status: string }>>([]);
  const [gitUrl, setGitUrl] = useState("");
  const [installing, setInstalling] = useState(false);

  const load = async () => {
    try { setServers(await tauriListMcpServers()); } catch {}
  };

  useEffect(() => { load(); }, []);

  const handleInstall = async () => {
    if (!gitUrl.trim()) return;
    setInstalling(true);
    try {
      await tauriInstallMcpServer(gitUrl);
      setGitUrl("");
      load();
    } catch {} finally {
      setInstalling(false);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="mcp" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">插件 (MCP)</span>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {servers.map((srv) => (
          <div key={srv.name} className="flex items-center gap-2 px-3 py-2 hover:bg-surface-2 rounded group">
            <Icon name="mcp" size={16} className="text-muted shrink-0" />
            <div className="flex-1 min-w-0">
              <div className="text-sm text-content truncate">{srv.name}</div>
              <div className="text-xs text-muted truncate">{srv.git_url}</div>
            </div>
            <span className="text-xs px-1.5 py-0.5 rounded shrink-0"
              style={{ background: srv.status === "running" ? "rgba(40,167,69,0.15)" : "var(--bg-tertiary)",
                       color: srv.status === "running" ? "var(--color-success)" : "var(--text-muted)" }}>
              {srv.status}
            </span>
            <button onClick={async () => { await tauriUninstallMcpServer(srv.name); load(); }}
              className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
              <Icon name="close" size={14} />
            </button>
          </div>
        ))}
        {servers.length === 0 && <p className="text-xs text-muted text-center mt-4">暂无插件</p>}
      </div>

      <div className="p-2 border-t border-border shrink-0 flex gap-2">
        <input value={gitUrl} onChange={(e) => setGitUrl(e.target.value)} placeholder="Git 仓库 URL..."
          className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
        <button onClick={handleInstall} disabled={installing}
          className="px-3 py-1.5 text-white rounded text-sm disabled:opacity-50"
          style={{ background: "var(--color-primary)" }}>
          {installing ? "安装中..." : "安装"}
        </button>
      </div>
    </div>
  );
}
