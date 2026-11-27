import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { PanelEmptyState, PanelHeader } from "./PanelPrimitives";
import { ensureResourcesPanelI18n } from "./registerResourcesPanelI18n";
import { tauriResourceStats } from "../../lib/tauri";
import {
  cpuPercentBetween,
  formatBytes,
  formatUptime,
  type ResourceSample,
} from "../../lib/resourceStats";

/** 轮询间隔：资源数值以秒级变化才有意义；面板关闭或窗口不可见即停。 */
const POLL_MS = 3000;

// i18n 资源随本面板的懒 chunk 注册（见 registerResourcesPanelI18n）；必须在任何
// t() 之前执行。
ensureResourcesPanelI18n();

function StatRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-baseline justify-between gap-3 border-b border-border/60 py-1.5 last:border-b-0">
      <dt className="shrink-0 text-xs text-muted">{label}</dt>
      <dd className="min-w-0 break-all text-right font-mono text-xs tabular-nums text-content">
        {value}
      </dd>
    </div>
  );
}

/**
 * 资源监控面板（平台矩阵缺口 G2）：内存 / CPU / 线程 / 运行时长，以及共享模式下
 * daemon 的会话池。共享模式看的是 daemon 进程，本进程模式看应用自己。
 * 数据每 3s 轮询一次；CPU 占用由相邻两份采样求差，所以首次只显示「—」。
 */
interface ResourcePanelProps {
  /** 轮询间隔；测试用短间隔，生产走缺省值。 */
  pollIntervalMs?: number;
}

export function ResourcePanel({ pollIntervalMs = POLL_MS }: ResourcePanelProps = {}) {
  const { t } = useTranslation();
  // 只留最近两份：CPU 占用率只需要相邻两份求差。
  const [samples, setSamples] = useState<ResourceSample[]>([]);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);

  const load = useCallback(async () => {
    // 上一次请求还没回来就不叠加（慢请求时避免越积越多）。
    if (inFlight.current) return;
    inFlight.current = true;
    try {
      // 浏览器 / e2e 的命令 mock 对未知命令回 null：当作不可用，不让面板崩掉。
      const snapshot = await tauriResourceStats();
      if (!snapshot || typeof snapshot !== "object") {
        throw new Error("resource stats unavailable");
      }
      const next = { snapshot, sampledAtMs: Date.now() };
      setSamples((previous) => [...previous.slice(-1), next]);
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      inFlight.current = false;
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    // 用 setTimeout 接力而不是 setInterval：上一次请求未返回时不会叠发。
    const tick = async () => {
      await load();
      if (!cancelled) timer = setTimeout(() => void tick(), pollIntervalMs);
    };
    // 窗口不可见时暂停轮询（省电 / CPU）；恢复可见立即补一次。
    const onVisibility = () => {
      if (timer) clearTimeout(timer);
      timer = null;
      if (!document.hidden) void tick();
    };
    void tick();
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      cancelled = true;
      if (timer) clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [load, pollIntervalMs]);

  // 最新一份负责显示；只有相邻两份都齐了才推导 CPU 占用（首次显示「—」）。
  const current = samples[samples.length - 1];
  const previous = samples.length > 1 ? samples[0] : undefined;
  const snapshot = current?.snapshot;
  const resources = snapshot?.resources ?? null;
  const cpu = cpuPercentBetween(previous, current);

  return (
    <div className="flex h-full flex-col">
      <PanelHeader
        icon="activity"
        title={t("resources.title")}
        action={
          <button
            type="button"
            onClick={() => void load()}
            aria-label={t("resources.refresh")}
            className="rounded border border-border px-2 py-1 text-xs text-muted hover:text-content focus-visible:outline focus-visible:outline-2 focus-visible:outline-[var(--color-brand)]"
          >
            {t("resources.refresh")}
          </button>
        }
      />

      <div className="flex-1 overflow-y-auto p-3">
        {error ? (
          <p role="alert" className="break-words text-xs text-error">{error}</p>
        ) : !snapshot ? (
          <PanelEmptyState>—</PanelEmptyState>
        ) : !snapshot.running ? (
          <PanelEmptyState>{t("resources.daemonOff")}</PanelEmptyState>
        ) : (
          <dl aria-live="off">
            <StatRow
              label={t("resources.process")}
              value={`${snapshot.source === "daemon" ? t("resources.sourceDaemon") : t("resources.sourceApp")}${snapshot.pid == null ? "" : ` · PID ${snapshot.pid}`}`}
            />
            <StatRow label={t("resources.uptime")} value={formatUptime(snapshot.uptime_secs)} />
            <StatRow
              label={t("resources.memory")}
              value={`${formatBytes(resources?.rss_bytes ?? null)}${
                resources?.peak_rss_bytes ? ` · ${t("resources.peak", { value: formatBytes(resources.peak_rss_bytes) })}` : ""
              }`}
            />
            <StatRow label={t("resources.cpu")} value={cpu == null ? "—" : `${cpu.toFixed(1)}%`} />
            <StatRow label={t("resources.threads")} value={resources?.threads == null ? "—" : String(resources.threads)} />
            {snapshot.sessions && (
              <StatRow
                label={t("resources.sessions")}
                value={`${snapshot.sessions.total} / ${snapshot.sessions.max} · ${t("resources.sessionsBusy", { busy: snapshot.sessions.busy })}`}
              />
            )}
          </dl>
        )}
      </div>
    </div>
  );
}
