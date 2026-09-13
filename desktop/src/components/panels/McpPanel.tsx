import { useState } from "react";
import { useTranslation } from "react-i18next";
import { tauriListMcpServers, tauriInstallMcpServer, tauriUninstallMcpServer, type McpServer } from "../../lib/tauri";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";
import { PanelEmptyState, PanelHeader, PanelInput } from "./PanelPrimitives";

export function McpPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [servers, setServers] = useState<McpServer[]>([]);
  const [url, setUrl] = useState("");
  const [installing, setInstalling] = useState(false);
  const [expandedName, setExpandedName] = useState<string | null>(null);
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const load = async () => {
    try {
      setServers(await tauriListMcpServers());
    } catch (e) {
      toast(formatError(e, t("error.loadFailed")), "error");
    }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(load);

  const handleInstall = async () => {
    if (!url.trim()) return;
    setInstalling(true);
    try {
      await tauriInstallMcpServer(url);
      setUrl("");
      toast(t("mcp.installed"), "success");
      await load();
    } catch (e) {
      // 安装来源不可达/清单不合法等失败必须可见。t() 在外、formatError 在内——
      // 此前 formatError 在外，e 带 message 时直接返回裸 message，翻译包装整体丢失
      toast(t("mcp.installFailed", { error: formatError(e, t("error.operationFailed")) }), "error");
    } finally {
      setInstalling(false);
    }
  };

  const handleUninstall = async (name: string) => {
    if (!await confirm({ message: t("error.deleteConfirm", { name }), confirmText: t("common.delete"), danger: true })) return;
    try {
      await tauriUninstallMcpServer(name);
      toast(t("mcp.uninstalled", { name }), "success");
      await load();
    } catch (e) {
      toast(formatError(e, t("error.deleteFailed")), "error");
    }
  };

  return (
    <div className="flex flex-col h-full">
      <PanelHeader icon="mcp" title={t("mcp.title")} />

      <div className="flex-1 overflow-y-auto p-3">
        {servers.length === 0 ? (
          <PanelEmptyState>{t("mcp.empty")}</PanelEmptyState>
        ) : (
          <ul className="space-y-1">
            {servers.map((s) => {
              const isExpanded = expandedName === s.name;
              return (
              <li key={s.name} className="group rounded">
                <div className="flex items-center gap-2 px-2 py-2 hover:bg-surface-2">
                  <button
                    type="button"
                    onClick={() => setExpandedName(isExpanded ? null : s.name)}
                    aria-expanded={isExpanded}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left"
                  >
                    <Icon name={isExpanded ? "chevronDown" : "chevronRight"} size={13} className="shrink-0 text-muted" />
                    <div className="min-w-0 flex-1">
                      <div className="text-sm text-content">{s.name}</div>
                      <div className="truncate font-mono text-xs text-muted">{s.command} {s.args.join(" ")}</div>
                    </div>
                  </button>
                  <span className="shrink-0 text-xs text-muted">{s.source}</span>
                  <Tooltip content={t("mcp.uninstall", { name: s.name })}>
                    <button
                      onClick={() => handleUninstall(s.name)}
                      aria-label={t("mcp.uninstall", { name: s.name })}
                      className="shrink-0 p-1 text-muted opacity-0 transition-opacity hover:text-danger group-hover:opacity-100 focus-visible:opacity-100"
                    >
                      <Icon name="trash" size={12} />
                    </button>
                  </Tooltip>
                </div>
                {isExpanded && (
                  <div className="border-t border-border/60 px-2 py-2 pl-7">
                    <p className="mb-1 text-xs text-muted">{t("mcp.commandLine")}</p>
                    <pre className="overflow-x-auto whitespace-pre-wrap break-all rounded bg-base p-2 font-mono text-xs text-content-2">
                      {s.command}{s.args.length > 0 ? `\n${s.args.join("\n")}` : ""}
                    </pre>
                  </div>
                )}
              </li>
              );
            })}
          </ul>
        )}
      </div>

      <div className="flex items-center gap-2 border-t border-border bg-surface-2 px-3 py-2">
        <PanelInput
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder={t("mcp.installPlaceholder")}
          className="!h-8 flex-1"
          onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) handleInstall(); }}
        />
        <button
          onClick={handleInstall}
          disabled={installing}
          className="h-8 shrink-0 rounded px-3 text-xs text-white disabled:opacity-50"
          style={{ background: "var(--color-primary)" }}
        >
          {installing ? t("mcp.installing") : t("mcp.install")}
        </button>
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
