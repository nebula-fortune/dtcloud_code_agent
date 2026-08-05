import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import {
  tauriDtcloudCreateModule,
  tauriDtcloudDeleteModule,
  tauriDtcloudListModules,
  tauriDtcloudParseManifest,
} from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { Icon } from "../common/Icons";

interface ModuleInfo {
  name: string;
  path: string;
  version?: string;
  description?: string;
}

export function DTCloudPanel() {
  const { t } = useTranslation();
  const [moduleName, setModuleName] = useState("");
  const [modules, setModules] = useState<ModuleInfo[]>([]);
  const [selectedModule, setSelectedModule] = useState<ModuleInfo | null>(null);
  const [moduleDetail, setModuleDetail] = useState<Record<string, unknown> | null>(null);
  const [loading, setLoading] = useState(false);
  const [result, setResult] = useState("");

  const loadModules = async () => {
    setLoading(true);
    try {
      const list = await tauriDtcloudListModules();
      setModules(list);
    } catch (e) {
      console.warn("[DTCloudPanel] load modules failed", e);
    }
    setLoading(false);
  };

  useEffect(() => {
    loadModules();
  }, []);

  const handleCreate = async () => {
    if (!moduleName.trim()) return;
    setLoading(true); setResult("");
    try {
      const path = await tauriDtcloudCreateModule(moduleName);
      setResult(t("dtcloud.created", { path }));
      setModuleName("");
      loadModules();
    } catch (e) { setResult(t("dtcloud.createFailed", { error: formatError(e) })); }
    setLoading(false);
  };

  const handleDelete = async (name: string) => {
    if (!confirm(t("dtcloud.deleteConfirm", { name }))) return;
    try {
      await tauriDtcloudDeleteModule(name);
      loadModules();
      if (selectedModule?.name === name) {
        setSelectedModule(null);
        setModuleDetail(null);
      }
    } catch (e) {
      console.warn("[DTCloudPanel] delete module failed", name, e);
      setResult(t("dtcloud.deleteFailed", { error: formatError(e) }));
    }
  };

  const handleSelect = async (mod: ModuleInfo) => {
    setSelectedModule(mod);
    try {
      const detail = await tauriDtcloudParseManifest(mod.path);
      setModuleDetail(detail);
    } catch (e) {
      console.warn("[DTCloudPanel] parse manifest failed", mod.path, e);
      setModuleDetail(null);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="dtcloud" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("dtcloud.title")}</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4 space-y-4">
        {/* 创建新模块 */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">{t("dtcloud.createNew")}</h3>
          <div className="flex gap-2">
            <input
              value={moduleName}
              onChange={(e) => setModuleName(e.target.value)}
              placeholder={t("dtcloud.moduleNamePlaceholder")}
              className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none"
              onKeyDown={(e) => e.key === "Enter" && handleCreate()}
            />
            <button
              onClick={handleCreate}
              disabled={loading || !moduleName.trim()}
              className="px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
              style={{ background: "var(--color-primary)" }}
            >
              {t("common.create")}
            </button>
          </div>
          {result && (
            <p className="mt-2 text-xs" style={{ color: result.startsWith("✓") ? "var(--color-success)" : "var(--color-danger)" }}>
              {result}
            </p>
          )}
        </section>

        {/* 模块列表 */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">
            {t("dtcloud.existing", { count: modules.length })}
          </h3>
          {modules.length === 0 ? (
            <p className="text-xs text-muted">{t("dtcloud.noModules")}</p>
          ) : (
            <div className="space-y-1">
              {modules.map((mod) => (
                <div
                  key={mod.name}
                  className={`flex items-center justify-between px-2 py-1.5 rounded text-xs cursor-pointer ${
                    selectedModule?.name === mod.name ? "bg-surface-3" : "bg-surface-2 hover:bg-surface-3"
                  }`}
                  onClick={() => handleSelect(mod)}
                >
                  <div className="flex-1 min-w-0">
                    <span className="text-content font-medium">{mod.name}</span>
                    {mod.version && <span className="ml-2 text-muted">v{mod.version}</span>}
                  </div>
                  <button
                    onClick={(e) => { e.stopPropagation(); handleDelete(mod.name); }}
                    className="ml-2 text-danger hover:text-danger/80"
                  >
                    {t("dtcloud.deleteBtn")}
                  </button>
                </div>
              ))}
            </div>
          )}
        </section>

        {/* 模块详情 */}
        {selectedModule && (
          <section>
            <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">{t("dtcloud.moduleDetail")}</h3>
            <div className="bg-surface-2 rounded p-3 text-xs space-y-2">
              <div>
                <span className="text-muted">{t("dtcloud.name")}: </span>
                <span className="text-content">{selectedModule.name}</span>
              </div>
              <div>
                <span className="text-muted">{t("dtcloud.path")}: </span>
                <span className="text-content break-all">{selectedModule.path}</span>
              </div>
              {moduleDetail && (
                <>
                  {moduleDetail.version && (
                    <div>
                      <span className="text-muted">{t("dtcloud.version")}: </span>
                      <span className="text-content">{String(moduleDetail.version)}</span>
                    </div>
                  )}
                  {moduleDetail.description && (
                    <div>
                      <span className="text-muted">{t("dtcloud.description")}: </span>
                      <span className="text-content">{String(moduleDetail.description)}</span>
                    </div>
                  )}
                  {moduleDetail.depends && (
                    <div>
                      <span className="text-muted">{t("dtcloud.depends")}: </span>
                      <span className="text-content">{String(moduleDetail.depends)}</span>
                    </div>
                  )}
                </>
              )}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}
