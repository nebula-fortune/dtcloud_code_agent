/**
 * 资源面板的纯逻辑：类型、CPU 占用推导、数值格式化。不依赖 React / Tauri，可单测。
 */

/** 与 `core::ProcessStats` 同构：daemon `/daemon/status` 的 `resources` 块。 */
export interface ProcessStats {
  rss_bytes: number | null;
  peak_rss_bytes: number | null;
  cpu_secs: number | null;
  threads: number | null;
  cpu_cores: number;
}

/** 会话池快照（daemon `/api/admin/stats` 的 `sessions` 块）。 */
export interface SessionPoolStats {
  total: number;
  busy: number;
  idle: number;
  max: number;
}

/** `resource_stats` 命令的返回：共享模式看 daemon，否则看应用自己的进程。 */
export interface ResourceSnapshot {
  source: "app" | "daemon";
  /** `source === "daemon"` 时 daemon 可能没在运行——如实上报，不隐式拉起。 */
  running: boolean;
  pid: number | null;
  uptime_secs: number | null;
  draining: boolean | null;
  resources: ProcessStats | null;
  sessions: SessionPoolStats | null;
}

/** 带采样时刻的一份快照：CPU 占用率要靠相邻两份求差。 */
export interface ResourceSample {
  snapshot: ResourceSnapshot;
  sampledAtMs: number;
}

/**
 * 相邻两次采样之间的 CPU 占用，口径是「占全机算力的百分比」：
 * Δcpu / Δt / 逻辑处理器数。首次采样、时间没有推进或取不到 CPU 时间时为 null。
 */
export function cpuPercentBetween(
  prev: ResourceSample | null | undefined,
  next: ResourceSample | null | undefined,
): number | null {
  const before = prev?.snapshot.resources?.cpu_secs;
  const after = next?.snapshot.resources?.cpu_secs;
  const cores = next?.snapshot.resources?.cpu_cores;
  if (before == null || after == null || !cores) return null;
  const seconds = ((next?.sampledAtMs ?? 0) - (prev?.sampledAtMs ?? 0)) / 1000;
  if (seconds <= 0) return null;
  return Math.min(100, Math.max(0, ((after - before) / seconds / cores) * 100));
}

/** 字节数 → 人读格式。单位与语言无关（kB / MB / GB），取不到显示为「—」。 */
export function formatBytes(bytes: number | null): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["kB", "MB", "GB", "TB"] as const;
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 100 ? 0 : 1)} ${units[unit]}`;
}

/** 运行时长 → `2d 3h` / `3h 12m` / `45s`；取不到显示为「—」。 */
export function formatUptime(secs: number | null): string {
  if (secs == null || !Number.isFinite(secs) || secs < 0) return "—";
  const total = Math.floor(secs);
  const days = Math.floor(total / 86400);
  const hours = Math.floor((total % 86400) / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${minutes}m`;
  if (minutes > 0) return `${minutes}m ${total % 60}s`;
  return `${total}s`;
}
