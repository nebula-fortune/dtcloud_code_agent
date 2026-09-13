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
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { PanelHeader } from "./PanelPrimitives";

interface ModuleInfo {
  name: string;
  path: string;
  version?: string;
  description?: string;
}

export function DTCloudPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const { confirm, state: confirmState, handleResult } = useConfirm();
  const [moduleName, setModuleName] = useState("");
  const [modules, setModules] = useState<ModuleInfo[]>([]);
  const [selectedModule, setSelectedModule] = useState<ModuleInfo | null>(null);
  const [moduleDetail, setModuleDetail] = useState<Record<string, unknown> | null>(null);
  const [loading, setLoading] = useState(false);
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
      toast(t("dtcloud.envInstalledSuccess"), "success");
      await loadEnv(); // 重新检测
    } catch (e) {
      toast(t("dtcloud.envInstallFailed", { error: formatError(e, t("error.operationFailed")) }), "error");
    } finally {
      setSetupRunning(false);
    }
  };

  const loadModules = async () => {
    setLoading(true);
    try {
      setModules(await tauriDtcloudListModules());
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
    setLoading(true);
    try {
      const path = await tauriDtcloudCreateModule(moduleName);
      toast(t("dtcloud.created", { path }), "success");
      setModuleName("");
      loadModules();
    } catch (e) {
      toast(formatError(e, t("dtcloud.createFailed", { error: formatError(e, t("error.operationFailed")) })), "error");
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
      toast(formatError(e, t("dtcloud.deleteFailed", { error: formatError(e, t("error.operationFailed")) })), "error");
    }
  };

  const handleSelect = async (mod: ModuleInfo) => {
    setSelectedModule(mod);
    try {
      setModuleDetail(await tauriDtcloudParseManifest(mod.path));
    } catch (e) {
      console.warn("[DTCloudPanel] parse manifest failed", mod.path, e);
      setModuleDetail(null);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <PanelHeader icon="dtcloud" title={t("dtcloud.title")} />

      {/* 环境状态条：未安装时显示一键安装按钮，引导用户而非让他们看错误提示 */}
      {env && !env.dtcloud_installed && (
        <div className="flex items-center gap-2 border-b border-border px-3 py-2 text-xs"
          style={{ background: "var(--color-warning-light)" }}>
          <span aria-hidden="true" style={{ color: "var(--color-warning)" }}>
            <Icon name="alert" size={13} />
          </span>
          <span className="flex-1 text-content-2">{t("dtcloud.envNotInstalled")}</span>
          <button
            onClick={handleAutoSetup}
            disabled={setupRunning}
            className="rounded px-2 py-1 text-xs text-white disabled:opacity-50"
            style={{ background: "var(--color-primary)" }}>
            {setupRunning ? t("dtcloud.envInstalling") : t("dtcloud.envAutoInstall")}
          </button>
        </div>
      )}
      {env && env.dtcloud_installed && (
        <div className="flex items-center gap-3 border-b border-border px-3 py-1.5 text-xs text-muted">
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

      <div className="flex-1 space-y-4 overflow-y-auto p-4">
        {/* 创建新模块 */}
        <section>
          <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("dtcloud.createNew")}</h3>
          <div className="flex gap-2">
            <input
              value={moduleName}
              onChange={(e) => setModuleName(e.target.value)}
              placeholder={t("dtcloud.moduleNamePlaceholder")}
              aria-label={t("dtcloud.moduleNamePlaceholder")}
              className="min-w-0 flex-1 rounded border border-border bg-base px-2 py-1.5 text-sm text-content outline-none focus:border-primary"
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) handleCreate(); }}
            />
            <button
              onClick={handleCreate}
              disabled={loading || !moduleName.trim()}
              className="rounded px-3 py-1.5 text-xs text-white disabled:opacity-50"
              style={{ background: "var(--color-primary)" }}
            >
              {t("common.create")}
            </button>
          </div>
        </section>

        {/* 模块列表 */}
        <section>
          <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-muted">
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
                  className={`group flex cursor-pointer items-center rounded px-2 py-1.5 text-xs outline-none focus-visible:ring-1 focus-visible:ring-primary ${
                    selectedModule?.name === mod.name ? "bg-surface-3" : "bg-surface-2 hover:bg-surface-3"
                  }`}
                  onClick={() => handleSelect(mod)}
                >
                  <div className="min-w-0 flex-1">
                    <span className="text-content">{mod.name}</span>
                    {mod.version && <span className="ml-2 text-muted">v{mod.version}</span>}
                  </div>
                  <Tooltip content={t("common.delete")}>
                    <button
                      onClick={(e) => { e.stopPropagation(); handleDelete(mod.name); }}
                      aria-label={t("common.delete")}
                      className="ml-2 shrink-0 p-1 text-muted opacity-0 transition-opacity hover:text-danger group-hover:opacity-100 focus-visible:opacity-100"
                    >
                      <Icon name="trash" size={12} />
                    </button>
                  </Tooltip>
                </div>
              ))}
            </div>
          )}
        </section>

        {/* 模块详情 */}
        {selectedModule && (
          <section>
            <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("dtcloud.moduleDetail")}</h3>
            <div className="space-y-2 rounded bg-surface-2 p-3 text-xs">
              <div>
                <span className="text-muted">{t("dtcloud.name")}: </span>
                <span className="text-content">{selectedModule.name}</span>
              </div>
              <div>
                <span className="text-muted">{t("dtcloud.path")}: </span>
                <span className="break-all text-content">{selectedModule.path}</span>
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
