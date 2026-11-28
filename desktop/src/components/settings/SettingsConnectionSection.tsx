import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  DAEMON_CONNECTION_MODES,
  isDaemonConnectionMode,
  type DaemonConnectionMode,
} from "@dtcloud/shared-ui/types/daemon";
import {
  isDaemonAutostartState,
  tauriGetDaemonAutostart,
  tauriGetDaemonConnectionMode,
  tauriGetProjectPath,
  tauriSetDaemonAutostart,
  tauriSetDaemonConnectionMode,
  type DaemonAutostartState,
} from "../../lib/tauri";
import { useSessions } from "../../hooks/useSessions";

/**
 * daemon 连接设置（M4，RFC §D3 Desktop 行）：连接模式（本进程 / 共享
 * daemon）+ 登录自启开关（平台矩阵缺口 G1）+ 当前会话列表预览（chat 流、
 * session 列表两条打通路径的可见面）。
 * 默认 `in_process`——现状行为不变（D6-1：切换是用户显式动作，不隐式拉起
 * daemon；shared 模式 daemon 未运行时显示启动指引）。
 */
export function SettingsConnectionSection() {
  const { t } = useTranslation();
  const [mode, setMode] = useState<DaemonConnectionMode>("in_process");
  const [loaded, setLoaded] = useState(false);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [savedAt, setSavedAt] = useState(0);
  const { sessions, loading, error, refresh } = useSessions();

  // 登录自启：状态以 OS 启动项为准（后端读登记处，不读配置）。读取失败时开关
  // 保持禁用并显示原因——不能让用户对一个未知状态的登记项做切换。
  const [autostart, setAutostart] = useState<DaemonAutostartState>("disabled");
  const [autostartLoaded, setAutostartLoaded] = useState(false);
  const [autostartSaving, setAutostartSaving] = useState(false);
  const [autostartError, setAutostartError] = useState<string | null>(null);
  const [autostartProject, setAutostartProject] = useState("");

  useEffect(() => {
    let mounted = true;
    tauriGetDaemonAutostart()
      .then((value) => {
        if (!mounted) return;
        setAutostart(isDaemonAutostartState(value) ? value : "unsupported");
        setAutostartLoaded(true);
      })
      .catch((e) => {
        if (!mounted) return;
        setAutostartError(e instanceof Error ? e.message : String(e));
        setAutostartLoaded(true);
      });
    return () => {
      mounted = false;
    };
  }, []);

  const changeAutostart = async (next: boolean) => {
    if (autostartSaving) return;
    setAutostartSaving(true);
    setAutostartError(null);
    try {
      // 开启时把当前项目登记为 daemon 的工作区（daemon 是单工作区的）；没有
      // 项目时后端返回 [no_project] 前缀，照原样显示。
      const projectPath = next ? (await tauriGetProjectPath()) || null : null;
      await tauriSetDaemonAutostart(next, projectPath);
      setAutostart(next ? "enabled" : "disabled");
      if (next && projectPath) setAutostartProject(projectPath);
    } catch (e) {
      setAutostartError(e instanceof Error ? e.message : String(e));
    } finally {
      setAutostartSaving(false);
    }
  };

  useEffect(() => {
    let mounted = true;
    tauriGetDaemonConnectionMode()
      .then((value) => {
        if (!mounted) return;
        // 后端枚举是契约源；未知值回退默认并让后端告警。
        setMode(isDaemonConnectionMode(value) ? value : "in_process");
        setLoaded(true);
      })
      .catch(() => {
        if (mounted) setLoaded(true); // 读取失败保持默认，渲染仍可用
      });
    return () => {
      mounted = false;
    };
  }, []);

  const changeMode = async (next: DaemonConnectionMode) => {
    if (next === mode || saving) return;
    setSaving(true);
    setSaveError(null);
    try {
      await tauriSetDaemonConnectionMode(next);
      setMode(next);
      setSavedAt(Date.now());
      // 切模式后列表来源变了（daemon ↔ 本地），刷新预览。
      void refresh();
    } catch (e) {
      setSaveError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <section aria-labelledby="settings-connection-title" className="space-y-4">
      <div>
        <h3
          id="settings-connection-title"
          className="text-xs font-semibold uppercase tracking-wide text-muted"
        >
          {t("settings.daemon.title")}
        </h3>
        <p className="mt-1 text-xs text-muted">{t("settings.daemon.hint")}</p>
      </div>

      <div role="radiogroup" aria-label={t("settings.daemon.title")} className="space-y-2">
        {DAEMON_CONNECTION_MODES.map((value) => (
          <label
            key={value}
            className={`flex cursor-pointer items-start gap-3 rounded border p-3 text-sm transition-colors ${
              mode === value
                ? "border-primary bg-surface-2"
                : "border-border hover:bg-surface-2"
            }`}
          >
            <input
              type="radio"
              name="daemon-connection-mode"
              className="mt-1"
              checked={mode === value}
              disabled={!loaded || saving}
              onChange={() => void changeMode(value)}
            />
            <span>
              <span className="font-medium">
                {t(`settings.daemon.mode_${value}`)}
              </span>
              <span className="mt-0.5 block text-xs text-muted">
                {t(`settings.daemon.mode_${value}_desc`)}
              </span>
            </span>
          </label>
        ))}
      </div>

      {saveError && (
        <p role="alert" className="text-xs text-error">
          {saveError}
        </p>
      )}
      {savedAt > 0 && !saveError && (
        <p className="text-xs text-muted">
          {t("settings.daemon.restartHint")}
        </p>
      )}

      <div className="rounded border border-border bg-surface-2 p-3">
        <label className="flex cursor-pointer items-start gap-3 text-sm">
          <input
            type="checkbox"
            name="daemon-autostart"
            className="mt-1 h-4 w-4 accent-[var(--color-primary)]"
            checked={autostart === "enabled"}
            disabled={!autostartLoaded || autostartSaving || autostart === "unsupported"}
            onChange={(e) => void changeAutostart(e.target.checked)}
          />
          <span className="min-w-0">
            <span className="font-medium">
              {t("settings.daemon.autostartLabel")}
            </span>
            <span className="mt-0.5 block text-xs text-muted">
              {t("settings.daemon.autostartHint")}
            </span>
          </span>
        </label>
        {autostart === "unsupported" && (
          <p className="mt-2 text-xs text-muted">
            {t("settings.daemon.autostartUnsupported")}
          </p>
        )}
        {autostartError && (
          <p role="alert" className="mt-2 break-words text-xs text-error">
            {autostartError}
          </p>
        )}
        {autostart === "enabled" && !autostartError && autostartProject && (
          <p className="mt-2 break-all text-xs text-muted">
            {t("settings.daemon.autostartEnabledHint", { path: autostartProject })}
          </p>
        )}
      </div>

      <div className="rounded border border-border bg-surface-2 p-3">
        <div className="flex items-center justify-between gap-3">
          <h4 className="text-xs font-semibold text-muted">
            {t("settings.daemon.sessionsTitle")}
          </h4>
          <button
            type="button"
            onClick={() => void refresh()}
            className="rounded border border-border px-2 py-1 text-xs text-muted hover:text-content"
          >
            {t("settings.daemon.sessionsRefresh")}
          </button>
        </div>
        {loading ? (
          <p className="mt-2 text-xs text-muted">
            {t("settings.daemon.sessionsLoading")}
          </p>
        ) : error ? (
          <p className="mt-2 text-xs text-error">{error}</p>
        ) : sessions.length === 0 ? (
          <p className="mt-2 text-xs text-muted">
            {t("settings.daemon.sessionsEmpty")}
          </p>
        ) : (
          <ul className="mt-2 space-y-1">
            {sessions.slice(0, 5).map((s) => (
              <li key={s.id} className="flex items-baseline gap-2 text-xs">
                <span className="truncate font-medium">
                  {s.task_summary || s.id}
                </span>
                <span className="shrink-0 text-muted">
                  {s.message_count} · {s.updated_at}
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}
