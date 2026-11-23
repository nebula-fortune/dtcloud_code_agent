import { useRef, useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { PanelEmptyState, PanelHeader } from "@dtcloud/shared-ui/components/panels/PanelPrimitives";
import { usePanelRefresh } from "@dtcloud/shared-ui/hooks/usePanelRefresh";
import { fetchSkills, type SkillEntry } from "../../lib/sidebarApi";

/** 已加载技能列表（数据来自 /api/skills）。 */
export function SkillsPanel() {
  const { t } = useTranslation();
  const [skills, setSkills] = useState<SkillEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const mountedRef = useRef(true);
  const inFlightRef = useRef(false);

  useEffect(() => () => { mountedRef.current = false; }, []);

  const load = () => {
    if (inFlightRef.current) return;
    inFlightRef.current = true;
    setLoading(true);
    fetchSkills()
      .then((entries) => {
        if (!mountedRef.current) return;
        setSkills(entries);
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
      <PanelHeader icon="skills" title={t("sidebarPanel.skillsLoaded")} />
      <div className="p-3">
        {loading ? <p className="text-xs text-content-4">{t("sidebarPanel.loading")}</p> : error ? (
          <p className="text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="ml-1 underline" onClick={load}>{t("sidebarPanel.retry")}</button></p>
        ) : skills.length === 0 ? (
          <PanelEmptyState>{t("sidebarPanel.noSkills")}</PanelEmptyState>
        ) : (
          skills.map((s) => (
            <div key={s.name} className="mb-1 p-2 rounded bg-surface-2">
              <div className="flex items-center gap-2">
                <span className="text-sm text-content font-mono">{s.name}</span>
                {s.builtin && (
                  <span className="rounded bg-surface-3 px-1.5 py-0.5 text-[10px] text-muted">
                    {t("sidebarPanel.builtin")}
                  </span>
                )}
              </div>
              {s.description && <div className="mt-0.5 text-xs text-muted">{s.description}</div>}
            </div>
          ))
        )}
      </div>
    </div>
  );
}
