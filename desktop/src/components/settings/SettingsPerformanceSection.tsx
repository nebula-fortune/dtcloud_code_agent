import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  clearPerformanceMetrics,
  readPerformanceMetrics,
  summarizePerformanceMetrics,
  type PerformanceMetric,
} from "@dtcloud/shared-ui/lib/performanceMetrics";

const LABEL_KEYS: Record<string, string> = {
  "app.ready_ms": "settings.performance.metricAppReady",
  "chat.first_token_ms": "settings.performance.metricFirstToken",
  "chat.tool_duration_ms": "settings.performance.metricToolDuration",
};

function formatMetric(value: number, unit: PerformanceMetric["unit"]): string {
  return unit === "count" ? String(Math.round(value)) : `${Math.round(value)} ms`;
}

export function SettingsPerformanceSection() {
  const { t } = useTranslation();
  const [metrics, setMetrics] = useState<readonly PerformanceMetric[]>(readPerformanceMetrics);
  const summaries = useMemo(() => summarizePerformanceMetrics(metrics), [metrics]);

  useEffect(() => {
    const refresh = () => setMetrics(readPerformanceMetrics());
    globalThis.addEventListener("dtcloud:performance", refresh);
    return () => globalThis.removeEventListener("dtcloud:performance", refresh);
  }, []);

  const clear = () => {
    clearPerformanceMetrics();
    setMetrics([]);
  };

  return (
    <section aria-labelledby="settings-performance-title" className="space-y-3">
      <div className="flex items-center justify-between gap-3">
        <div>
          <h3 id="settings-performance-title" className="text-xs font-semibold uppercase tracking-wide text-muted">
            {t("settings.performance.title")}
          </h3>
          <p className="mt-1 text-xs text-muted">{t("settings.performance.localHint")}</p>
        </div>
        {summaries.length > 0 && (
          <button type="button" onClick={clear} className="rounded border border-border px-2 py-1 text-xs text-muted hover:text-content">
            {t("settings.performance.clear")}
          </button>
        )}
      </div>

      {summaries.length === 0 ? (
        <p className="rounded border border-border bg-surface-2 p-3 text-xs text-muted">
          {t("settings.performance.empty")}
        </p>
      ) : (
        <div className="divide-y divide-border rounded border border-border bg-surface-2" role="list">
          {summaries.map((summary) => (
            <div key={summary.name} role="listitem" className="grid grid-cols-[minmax(0,1fr)_auto] gap-x-4 gap-y-1 p-3 text-xs">
              <span className="truncate text-content-2">
                {t(LABEL_KEYS[summary.name] ?? "settings.performance.metricOther", { name: summary.name })}
              </span>
              <span className="font-mono text-content">{formatMetric(summary.latest, summary.unit)}</span>
              <span className="text-muted">{t("settings.performance.samples", { count: summary.count })}</span>
              <span className="font-mono text-muted">
                {t("settings.performance.percentiles", {
                  p50: formatMetric(summary.p50, summary.unit),
                  p95: formatMetric(summary.p95, summary.unit),
                })}
              </span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
