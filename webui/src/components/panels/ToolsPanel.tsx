import { useRef, useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { PanelHeader } from "@dtcloud/shared-ui/components/panels/PanelPrimitives";
import { usePanelRefresh } from "@dtcloud/shared-ui/hooks/usePanelRefresh";
import { fetchTools } from "../../lib/sidebarApi";

/** 可用工具列表（数据来自 /api/tools）。 */
export function ToolsPanel() {
  const { t } = useTranslation();
  const [tools, setTools] = useState<string[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const mountedRef = useRef(true);
  const inFlightRef = useRef(false);

  useEffect(() => () => { mountedRef.current = false; }, []);

  const load = () => {
    if (inFlightRef.current) return;
    inFlightRef.current = true;
    setLoading(true);
    fetchTools()
      .then((entries) => {
        if (!mountedRef.current) return;
        setTools(entries);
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
      <PanelHeader icon="tools" title={t("sidebarPanel.availableTools", { count: tools.length })} />
      <div className="p-3">
        {loading && <p className="text-xs text-content-4">{t("sidebarPanel.loading")}</p>}
        {error && <p className="text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="ml-1 underline" onClick={load}>{t("sidebarPanel.retry")}</button></p>}
        {!loading && !error && tools.length === 0 && (
          <p className="text-xs text-content-4">{t("sidebarPanel.noTools")}</p>
        )}
        <div className="space-y-0.5">
          {tools.map((tool) => (
            <div key={tool} className="text-xs font-mono text-content-3 py-0.5">{tool}</div>
          ))}
        </div>
      </div>
    </div>
  );
}
