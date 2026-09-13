import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { fetchTools } from "../../lib/sidebarApi";

/** 可用工具列表（数据来自 /api/tools）。 */
export function ToolsPanel() {
  const { t } = useTranslation();
  const [tools, setTools] = useState<string[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const load = () => {
    setLoading(true);
    fetchTools()
      .then((entries) => { setTools(entries); setError(false); })
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{t("sidebarPanel.availableTools", { count: tools.length })}</h3>
      {loading && <p className="text-xs text-content-4">{t("sidebarPanel.loading")}</p>}
      {error && <p className="text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="ml-1 underline" onClick={load}>{t("sidebarPanel.retry")}</button></p>}
      <div className="space-y-0.5">
        {tools.map((t) => (
          <div key={t} className="text-xs font-mono text-content-3 py-0.5">{t}</div>
        ))}
      </div>
    </div>
  );
}
