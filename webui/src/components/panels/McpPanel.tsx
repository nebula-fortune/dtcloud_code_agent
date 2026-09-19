import { useRef, useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { PanelEmptyState, PanelHeader } from "@dtcloud/shared-ui/components/panels/PanelPrimitives";
import { usePanelRefresh } from "@dtcloud/shared-ui/hooks/usePanelRefresh";
import { fetchPlugins, type PluginEntry } from "../../lib/sidebarApi";

/** MCP 插件列表（数据来自 /api/plugins）。 */
export function McpPanel() {
  const { t } = useTranslation();
  const [plugins, setPlugins] = useState<PluginEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const mountedRef = useRef(true);
  const inFlightRef = useRef(false);

  useEffect(() => () => { mountedRef.current = false; }, []);

  const load = () => {
    if (inFlightRef.current) return;
    inFlightRef.current = true;
    setLoading(true);
    fetchPlugins()
      .then((entries) => {
        if (!mountedRef.current) return;
        setPlugins(entries);
        setError(false);
      })
      .catch(() => {
        if (mountedRef.current) setError(true);
      })
      .finally(() => {
        inFlightRef.current = false;
        if (mountedRef.current) setLoading(false);
      });
  };
  // 统一刷新策略：挂载加载 + 窗口重聚焦/恢复可见重载（与其余面板一致）。
  usePanelRefresh(load);

  return (
    <div>
      <PanelHeader icon="mcp" title={t("sidebarPanel.mcpTitle")} />
      <div className="p-3">
        <p className="text-xs text-content-4">{t("sidebarPanel.mcpHelp")}</p>
        {loading && <p className="mt-2 text-xs text-content-4">{t("sidebarPanel.loading")}</p>}
        {error && <p className="mt-2 text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="ml-1 underline" onClick={load}>{t("sidebarPanel.retry")}</button></p>}
        {!loading && !error && plugins.length === 0 && (
          <PanelEmptyState>{t("sidebarPanel.noPlugins")}</PanelEmptyState>
        )}
        {plugins.length > 0 && (
          <div className="mt-2 space-y-1">
            {plugins.map((p) => (
              <div key={p.name} className="text-xs text-content-3 font-mono">
                {p.name}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
