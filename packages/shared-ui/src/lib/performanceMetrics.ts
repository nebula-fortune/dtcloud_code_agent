export interface PerformanceMetric {
  name: string;
  value: number;
  timestamp: number;
  detail?: Record<string, string | number | boolean>;
}

export interface PerformanceMetricSummary {
  name: string;
  latest: number;
  average: number;
  count: number;
}

const MAX_METRICS = 100;
const STORE_KEY = "__DTCODE_PERFORMANCE_METRICS__";

type MetricHost = typeof globalThis & {
  [STORE_KEY]?: PerformanceMetric[];
};

export function recordPerformanceMetric(
  name: string,
  value: number,
  detail?: PerformanceMetric["detail"]
): PerformanceMetric | null {
  if (!Number.isFinite(value) || value < 0) return null;
  const metric: PerformanceMetric = {
    name,
    value,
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
  const groups = new Map<string, { total: number; latest: number; count: number }>();
  for (const metric of metrics) {
    const current = groups.get(metric.name) ?? { total: 0, latest: metric.value, count: 0 };
    current.total += metric.value;
    current.latest = metric.value;
    current.count += 1;
    groups.set(metric.name, current);
  }
  return [...groups.entries()].map(([name, group]) => ({
    name,
    latest: group.latest,
    average: group.total / group.count,
    count: group.count,
  }));
}
