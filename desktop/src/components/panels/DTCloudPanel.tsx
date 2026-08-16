import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  tauriDtcloudCreateModule,
  tauriDtcloudDeleteModule,
  tauriDtcloudListModules,
  tauriDtcloudParseManifest,
  tauriCheckDtcloudEnvironment,
  tauriSetupDtcloudFramework,
  type DtcloudEnvironment,
} from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";
import { Icon } from "@dtcloud/shared-ui/components/Icons";

interface ModuleInfo {
  name: string;
  path: string;
  version?: string;
  description?: string;
}

export function DTCloudPanel() {
  const { t } = useTranslation();
  const { confirm, state: confirmState, handleResult } = useConfirm();
  const [moduleName, setModuleName] = useState("");
  const [modules, setModules] = useState<ModuleInfo[]>([]);
  const [selectedModule, setSelectedModule] = useState<ModuleInfo | null>(null);
  const [moduleDetail, setModuleDetail] = useState<Record<string, unknown> | null>(null);
  const [loading, setLoading] = useState(false);
  const [result, setResult] = useState("");
  const [resultStatus, setResultStatus] = useState<"success" | "error">("success");
  // 环境状态：null=检测中，{dtcloud_installed:false}=未安装，{dtcloud_installed:true}=就绪
  const [env, setEnv] = useState<DtcloudEnvironment | null>(null);
  const [setupRunning, setSetupRunning] = useState(false);

  const loadEnv = async () => {
    try {
      setEnv(await tauriCheckDtcloudEnvironment());
    } catch {
      setEnv(null);
    }
  };

  const handleAutoSetup = async () => {
    if (setupRunning) return;
    setSetupRunning(true);
    try {
      await tauriSetupDtcloudFramework("auto");
      setResult(t("dtcloud.envInstalledSuccess"));
      setResultStatus("success");
      await loadEnv(); // 重新检测
    } catch (e) {
      setResult(t("dtcloud.envInstallFailed", { error: formatError(e, t("error.operationFailed")) }));
      setResultStatus("error");
    } finally {
      setSetupRunning(false);
    }
  };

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

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(() => {
    void loadModules();
    void loadEnv();
  });

  const handleCreate = async () => {
    if (!moduleName.trim()) return;
    setLoading(true); setResult(""); setResultStatus("success");
    try {
      const path = await tauriDtcloudCreateModule(moduleName);
      setResult(t("dtcloud.created", { path }));
      setResultStatus("success");
      setModuleName("");
      loadModules();
    } catch (e) {
      setResult(t("dtcloud.createFailed", { error: formatError(e, t("error.operationFailed")) }));
      setResultStatus("error");
    }
    setLoading(false);
  };

  const handleDelete = async (name: string) => {
    const ok = await confirm({
      message: t("dtcloud.deleteConfirm", { name }),
      danger: true,
    });
    if (!ok) return;
    try {
      await tauriDtcloudDeleteModule(name);
      loadModules();
      if (selectedModule?.name === name) {
        setSelectedModule(null);
        setModuleDetail(null);
      }
    } catch (e) {
      console.warn("[DTCloudPanel] delete module failed", name, e);
      setResult(t("dtcloud.deleteFailed", { error: formatError(e, t("error.operationFailed")) }));
      setResultStatus("error");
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

      {/* 环境状态条：未安装时显示一键安装按钮，引导用户而非让他们看错误提示 */}
      {env && !env.dtcloud_installed && (
        <div className="flex items-center gap-2 px-3 py-2 border-b border-border text-xs"
          style={{ background: "var(--color-warning-light)" }}>
          <span aria-hidden="true" style={{ color: "var(--color-warning)" }}>
            <Icon name="alert" size={13} />
          </span>
          <span className="text-content-2 flex-1">{t("dtcloud.envNotInstalled")}</span>
          <button
            onClick={handleAutoSetup}
            disabled={setupRunning}
            className="px-2 py-1 text-white rounded text-xs disabled:opacity-50"
            style={{ background: "var(--color-primary)" }}>
            {setupRunning ? t("dtcloud.envInstalling") : t("dtcloud.envAutoInstall")}
          </button>
        </div>
      )}
      {env && env.dtcloud_installed && (
        <div className="flex items-center gap-3 px-3 py-1.5 border-b border-border text-xs text-muted">
          <span style={{ color: "var(--color-success)" }}>{t("dtcloud.envOk")}</span>
          <span className="flex items-center gap-1">
            · {t("dtcloud.envDetailVenv")}:
            <span aria-hidden="true" className={env.venv_ok ? "text-success" : "text-danger"}>
              <Icon name={env.venv_ok ? "check" : "error"} size={12} />
            </span>
            <span className="sr-only">{env.venv_ok ? t("common.yes") : t("common.no")}</span>
          </span>
          <span className="flex items-center gap-1">
            · {t("dtcloud.envDetailDb")}:
            <span aria-hidden="true" className={env.db_ready ? "text-success" : "text-danger"}>
              <Icon name={env.db_ready ? "check" : "error"} size={12} />
            </span>
            <span className="sr-only">{env.db_ready ? t("common.yes") : t("common.no")}</span>
          </span>
        </div>
      )}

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
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) handleCreate(); }}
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
            <p className="mt-2 text-xs" style={{ color: resultStatus === "success" ? "var(--color-success)" : "var(--color-danger)" }}>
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
                  role="button"
                  tabIndex={0}
                  aria-pressed={selectedModule?.name === mod.name}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      handleSelect(mod);
                    }
                  }}
                  className={`flex items-center justify-between px-2 py-1.5 rounded text-xs cursor-pointer outline-none focus-visible:ring-1 focus-visible:ring-primary ${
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
                    aria-label={`${t("common.delete")} ${mod.name}`}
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
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
