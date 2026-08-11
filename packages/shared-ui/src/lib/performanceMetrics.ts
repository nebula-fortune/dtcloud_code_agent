export interface PerformanceMetric {
  name: string;
  value: number;
  unit: PerformanceMetricUnit;
  timestamp: number;
  detail?: Record<string, string | number | boolean>;
}

export interface PerformanceMetricSummary {
  name: string;
  unit: PerformanceMetricUnit;
  latest: number;
  average: number;
  p50: number;
  p95: number;
  count: number;
}

export type PerformanceMetricUnit = "milliseconds" | "count";

const MAX_METRICS = 100;
const STORE_KEY = "__DTCODE_PERFORMANCE_METRICS__";

type MetricHost = typeof globalThis & {
  [STORE_KEY]?: PerformanceMetric[];
};

export function recordPerformanceMetric(
  name: string,
  value: number,
  detail?: PerformanceMetric["detail"],
  unit: PerformanceMetricUnit = "milliseconds",
): PerformanceMetric | null {
  if (!Number.isFinite(value) || value < 0) return null;
  const metric: PerformanceMetric = {
    name,
    value,
    unit,
    timestamp: Date.now(),
    ...(detail ? { detail } : {}),
  };
  const host = globalThis as MetricHost;
  const metrics = host[STORE_KEY] ?? [];
  metrics.push(metric);
  if (metrics.length > MAX_METRICS) metrics.splice(0, metrics.length - MAX_METRICS);
  host[STORE_KEY] = metrics;
  if (typeof globalThis.dispatchEvent === "function" && typeof CustomEvent === "function") {
    globalThis.dispatchEvent(new CustomEvent("dtcloud:performance", { detail: metric }));
  }
  return metric;
}

export function readPerformanceMetrics(): readonly PerformanceMetric[] {
  return [...((globalThis as MetricHost)[STORE_KEY] ?? [])];
}

export function clearPerformanceMetrics(): void {
  delete (globalThis as MetricHost)[STORE_KEY];
}

export function summarizePerformanceMetrics(
  metrics: readonly PerformanceMetric[]
): PerformanceMetricSummary[] {
  const groups = new Map<string, { unit: PerformanceMetricUnit; values: number[] }>();
  for (const metric of metrics) {
    const current = groups.get(metric.name) ?? { unit: metric.unit, values: [] };
    current.values.push(metric.value);
    groups.set(metric.name, current);
  }
  return [...groups.entries()].map(([name, group]) => ({
    name,
    unit: group.unit,
    latest: group.values[group.values.length - 1] ?? 0,
    average: group.values.reduce((total, value) => total + value, 0) / group.values.length,
    p50: percentile(group.values, 0.5),
    p95: percentile(group.values, 0.95),
    count: group.values.length,
  }));
}

function percentile(values: readonly number[], quantile: number): number {
  if (values.length === 0) return 0;
  const sorted = [...values].sort((left, right) => left - right);
  const index = Math.max(0, Math.ceil(quantile * sorted.length) - 1);
  return sorted[index] ?? 0;
}
