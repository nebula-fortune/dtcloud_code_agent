import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { fetchSkills, type SkillEntry } from "../../lib/sidebarApi";

/** 已加载技能列表（数据来自 /api/skills）。 */
export function SkillsPanel() {
  const { t } = useTranslation();
  const [skills, setSkills] = useState<SkillEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);

  const load = () => {
    setLoading(true);
    fetchSkills()
      .then((entries) => { setSkills(entries); setError(false); })
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);

  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{t("sidebarPanel.skillsLoaded")}</h3>
      {loading ? <p className="text-xs text-content-4">{t("sidebarPanel.loading")}</p> : error ? (
        <p className="text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="ml-1 underline" onClick={load}>{t("sidebarPanel.retry")}</button></p>
      ) : skills.length === 0 ? (
        <p className="text-xs text-content-4">{t("sidebarPanel.noSkills")}</p>
      ) : (
        skills.map((s) => (
          <div key={s.name} className="mb-1 p-2 rounded bg-surface-2">
            <div className="text-sm text-content font-mono">{s.name}</div>
          </div>
        ))
      )}
    </div>
  );
}
