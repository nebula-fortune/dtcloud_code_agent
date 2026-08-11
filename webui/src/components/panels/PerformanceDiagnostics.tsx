import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  clearPerformanceMetrics,
  readPerformanceMetrics,
  summarizePerformanceMetrics,
  type PerformanceMetric,
} from "@dtcloud/shared-ui/lib/performanceMetrics";

const LABEL_KEYS: Record<string, string> = {
  "app.ready_ms": "settings.metricAppReady",
  "chat.first_token_ms": "settings.metricFirstToken",
  "chat.tool_duration_ms": "settings.metricToolDuration",
  "session.reconnect_attempt": "settings.metricReconnectAttempt",
};

function formatMetric(value: number, unit: PerformanceMetric["unit"], t: (key: string, options?: Record<string, unknown>) => string): string {
  return unit === "count"
    ? t("settings.metricCount", { value: Math.round(value) })
    : `${Math.round(value)} ms`;
}

export function PerformanceDiagnostics() {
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
    <section className="border-t border-border-1 pt-4" aria-labelledby="performance-diagnostics-title">
      <div className="flex items-center justify-between gap-2">
        <h4 id="performance-diagnostics-title" className="text-sm font-medium text-content-2">{t("settings.performance")}</h4>
        {summaries.length > 0 && (
          <button type="button" onClick={clear} className="text-xs text-content-4 hover:text-content-1">
            {t("settings.clearMetrics")}
          </button>
        )}
      </div>
      {summaries.length === 0 ? (
        <p className="mt-2 text-xs text-content-4">{t("settings.noMetrics")}</p>
      ) : (
        <div className="mt-2 divide-y divide-border-1" role="list">
          {summaries.map((summary) => (
            <div key={summary.name} role="listitem" className="grid grid-cols-[minmax(0,1fr)_auto] gap-x-3 gap-y-1 py-2 text-xs">
              <span className="truncate text-content-2">{t(LABEL_KEYS[summary.name] ?? "settings.metricOther", { name: summary.name })}</span>
              <span className="font-mono text-content-1">{formatMetric(summary.latest, summary.unit, t)}</span>
              <span className="text-content-4">{t("settings.metricSamples", { count: summary.count })}</span>
              <span className="font-mono text-content-4">
                {t("settings.metricPercentiles", {
                  p50: formatMetric(summary.p50, summary.unit, t),
                  p95: formatMetric(summary.p95, summary.unit, t),
                })}
              </span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
