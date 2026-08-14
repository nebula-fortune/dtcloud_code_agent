import { useState } from "react";
import { useTranslation } from "react-i18next";
import { tauriListMcpServers, tauriInstallMcpServer, tauriUninstallMcpServer, type McpServer } from "../../lib/tauri";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";

export function McpPanel() {
  const { t } = useTranslation();
  const [servers, setServers] = useState<McpServer[]>([]);
  const [url, setUrl] = useState("");
  const [installing, setInstalling] = useState(false);
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const load = async () => {
    try { setServers(await tauriListMcpServers()); } catch {}
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(load);

  const handleInstall = async () => {
    if (!url.trim()) return;
    setInstalling(true);
    try {
      await tauriInstallMcpServer(url);
      setUrl("");
      await load();
    } catch {} finally { setInstalling(false); }
  };

  const handleUninstall = async (name: string) => {
    if (!await confirm({ message: t("error.deleteConfirm", { name }), confirmText: t("common.delete"), danger: true })) return;
    try { await tauriUninstallMcpServer(name); await load(); } catch {}
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="mcp" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("mcp.title")}</span>
      </div>
      <div className="flex-1 overflow-y-auto p-2">
        {servers.length === 0 ? (
          <div className="flex items-center justify-center h-full text-muted text-xs">{t("mcp.empty")}</div>
        ) : (
          servers.map((s) => (
            <div key={s.name} className="group flex items-center gap-2 px-2 py-1.5 rounded hover:bg-surface-2 text-xs">
              <Icon name="mcp" size={14} className="text-muted shrink-0" />
              <span className="font-medium text-content">{s.name}</span>
              <span className="text-muted truncate flex-1">{s.command} {s.args.join(" ")}</span>
              <span className="text-muted text-xs shrink-0">{s.source}</span>
              <button onClick={() => handleUninstall(s.name)}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger transition-opacity shrink-0">
                <Icon name="close" size={12} />
              </button>
            </div>
          ))
        )}
      </div>
      <div className="flex items-center gap-1 px-2 py-1.5 border-t border-border bg-surface-2">
        <input value={url} onChange={(e) => setUrl(e.target.value)}
          placeholder={t("mcp.installPlaceholder")}
          className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-xs outline-none focus:border-primary"
          onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) handleInstall(); }} />
        <button onClick={handleInstall} disabled={installing}
          className="px-2 py-1 text-white rounded text-xs disabled:opacity-50"
          style={{ background: "var(--color-primary)" }}>
          {installing ? "..." : t("mcp.install")}
        </button>
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
