import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { fetchPlugins, type PluginEntry } from "../../lib/sidebarApi";

function HelpPanel({ label, text, children }: { label: string; text: string; children?: React.ReactNode }) {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{label}</h3>
      <p className="text-xs text-content-4">{text}</p>
      {children}
    </div>
  );
}

/** MCP 插件列表（数据来自 /api/plugins）。 */
export function McpPanel() {
  const { t } = useTranslation();
  const [plugins, setPlugins] = useState<PluginEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);

  const load = () => {
    setLoading(true);
    fetchPlugins()
      .then((entries) => { setPlugins(entries); setError(false); })
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);

  return (
    <HelpPanel label={t("sidebarPanel.mcpTitle")} text={t("sidebarPanel.mcpHelp")}>
      {loading && <p className="mt-2 text-xs text-content-4">{t("sidebarPanel.loading")}</p>}
      {error && <p className="mt-2 text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="ml-1 underline" onClick={load}>{t("sidebarPanel.retry")}</button></p>}
      {!loading && !error && plugins.length === 0 && <p className="mt-2 text-xs text-content-4">{t("sidebarPanel.noPlugins")}</p>}
      {plugins.length > 0 && (
        <div className="mt-2 space-y-1">
          {plugins.map((p) => (
            <div key={p.name} className="text-xs text-content-3 font-mono">
              {p.name}
            </div>
          ))}
        </div>
      )}
    </HelpPanel>
  );
}
