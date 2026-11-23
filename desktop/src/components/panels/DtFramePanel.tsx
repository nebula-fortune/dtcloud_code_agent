import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  tauriDtframeCreateModule,
  tauriDtframeDeleteModule,
  tauriDtframeDetectWorkspace,
  tauriDtframeListModules,
  tauriDtframeSetupReference,
  type DtframeEnvironment,
  type DtframeModule,
} from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { PanelHeader, PanelPrimaryButton } from "./PanelPrimitives";

/** 与脚手架一致的命名规则：小写字母开头，可含数字与下划线。 */
const MODULE_NAME = /^[a-z][a-z0-9_]*$/;
const SECTION_TITLE = "mb-2 text-xs font-semibold uppercase tracking-wide text-muted";

/** 顶部的提示条：不在 dt_frame 工作区，或只是依赖它而没有源码检出。 */
function Notice({ text, hint }: { text: string; hint?: string }) {
  return (
    <div className="flex items-start gap-2 border-b border-border bg-warning/10 px-3 py-2 text-xs">
      <span aria-hidden="true" className="text-warning">
        <Icon name="alert" size={13} />
      </span>
      <div className="flex-1 text-content-2">
        <div>{text}</div>
        {hint && <div className="text-muted">{hint}</div>}
      </div>
    </div>
  );
}

/**
 * dt_frame 业务模块面板。
 *
 * 业务模块写在工作区检出的 `crates/dtadmin` 内，所以一切以“当前项目是不是 dt_frame
 * 工作区检出”为前提：不是就只给提示，不给任何会写文件的操作。
 */
export function DtFramePanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const { confirm, state: confirmState, handleResult } = useConfirm();
  const [env, setEnv] = useState<DtframeEnvironment | null>(null);
  const [modules, setModules] = useState<DtframeModule[]>([]);
  const [moduleName, setModuleName] = useState("");
  const [moduleLabel, setModuleLabel] = useState("");
  const [selected, setSelected] = useState<DtframeModule | null>(null);
  const [loading, setLoading] = useState(false);
  const [referenceRunning, setReferenceRunning] = useState(false);

  const isCheckout = env?.is_checkout === true;

  // 模块列表依赖检测结果：先确认是工作区检出，再去扫源码。
  const refresh = async () => {
    let detected: DtframeEnvironment | null = null;
    try {
      detected = await tauriDtframeDetectWorkspace();
    } catch {
      detected = null;
    }
    setEnv(detected);
    if (!detected?.is_checkout) {
      setModules([]);
      return;
    }
    try {
      setModules(await tauriDtframeListModules());
    } catch (e) {
      toast(formatError(e, t("error.loadFailed")), "error");
    }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(() => {
    void refresh();
  });

  const handleSetupReference = async () => {
    if (referenceRunning) return;
    setReferenceRunning(true);
    try {
      toast(await tauriDtframeSetupReference(), "success");
      await refresh();
    } catch (e) {
      toast(formatError(e, t("error.operationFailed")), "error");
    } finally {
      setReferenceRunning(false);
    }
  };

  const handleCreate = async () => {
    const name = moduleName.trim();
    if (!name || loading) return;
    if (!MODULE_NAME.test(name)) {
      toast(t("dtframe.invalidName"), "error");
      return;
    }
    setLoading(true);
    try {
      const output = await tauriDtframeCreateModule(name, moduleLabel.trim() || undefined);
      toast(t("dtframe.created", { module: output.module }), "success");
      setModuleName("");
      setModuleLabel("");
      await refresh();
    } catch (e) {
      toast(formatError(e, t("error.operationFailed")), "error");
    } finally {
      setLoading(false);
    }
  };

  const handleDelete = async (name: string) => {
    // 只删 handler 文件；另外四处要手动清理，确认框里写明。
    const ok = await confirm({ message: t("dtframe.deleteConfirm", { name }), danger: true });
    if (!ok) return;
    try {
      await tauriDtframeDeleteModule(name);
      if (selected?.name === name) setSelected(null);
      await refresh();
    } catch (e) {
      toast(formatError(e, t("error.operationFailed")), "error");
    }
  };

  const toolchainReady = Boolean(env?.cargo && env?.rustc);

  return (
    <div className="flex flex-col h-full">
      <PanelHeader icon="tools" title={t("dtframe.title")} />

      {env && !env.in_workspace && (
        <Notice text={t("dtframe.notWorkspace")} hint={t("dtframe.notWorkspaceHint")} />
      )}
      {env && env.in_workspace && !env.is_checkout && (
        <Notice text={t("dtframe.downstreamOnly")} hint={t("dtframe.requiresCheckout")} />
      )}
      {env && isCheckout && (
        <div className="space-y-1 border-b border-border px-3 py-1.5 text-xs text-muted">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="text-success">{t("dtframe.workspaceOk")}</span>
            {env.version && (
              <span>
                · {t("dtframe.version")}: <span className="text-content">{env.version}</span>
              </span>
            )}
            {toolchainReady ? (
              <span>
                · {t("dtframe.toolchain")}: <span className="text-content">{env.cargo} / {env.rustc}</span>
              </span>
            ) : (
              <span className="text-warning">· {t("dtframe.toolchainMissing")}</span>
            )}
          </div>
          {env.workspace && <div className="break-all">{env.workspace}</div>}
          <div className="flex items-center gap-2">
            <span>{env.reference_installed ? t("dtframe.referenceInstalled") : t("dtframe.referenceMissing")}</span>
            {!env.reference_installed && (
              <PanelPrimaryButton
                onClick={() => { void handleSetupReference(); }}
                disabled={referenceRunning}
                className="!h-6 !w-auto shrink-0 !text-xs !font-normal">
                {referenceRunning ? t("dtframe.referenceWorking") : t("dtframe.referenceSetup")}
              </PanelPrimaryButton>
            )}
          </div>
        </div>
      )}

      <div className="flex-1 space-y-4 overflow-y-auto p-4">
        {isCheckout && (
          <section>
            <h3 className={SECTION_TITLE}>{t("dtframe.createNew")}</h3>
            <div className="flex flex-col gap-2">
              <input
                value={moduleName}
                onChange={(e) => setModuleName(e.target.value)}
                placeholder={t("dtframe.moduleNamePlaceholder")}
                aria-label={t("dtframe.moduleNamePlaceholder")}
                className="min-w-0 rounded border border-border bg-base px-2 py-1.5 text-sm text-content outline-none focus:border-primary"
                onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) void handleCreate(); }}
              />
              <input
                value={moduleLabel}
                onChange={(e) => setModuleLabel(e.target.value)}
                placeholder={t("dtframe.labelPlaceholder")}
                aria-label={t("dtframe.labelPlaceholder")}
                className="min-w-0 rounded border border-border bg-base px-2 py-1.5 text-sm text-content outline-none focus:border-primary"
                onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) void handleCreate(); }}
              />
              <div>
                <PanelPrimaryButton
                  onClick={() => { void handleCreate(); }}
                  disabled={loading || !moduleName.trim()}
                  className="!h-9 !w-auto shrink-0 !text-xs !font-normal">
                  {t("common.create")}
                </PanelPrimaryButton>
              </div>
            </div>
            <p className="mt-2 text-xs text-muted">{t("dtframe.createHint")}</p>
          </section>
        )}

        {isCheckout && (
          <section>
            <h3 className={SECTION_TITLE}>{t("dtframe.existing", { count: modules.length })}</h3>
            {modules.length === 0 ? (
              <p className="text-xs text-muted">{t("dtframe.noModules")}</p>
            ) : (
              <div className="space-y-1">
                {modules.map((mod) => (
                  <div
                    key={mod.name}
                    role="button"
                    tabIndex={0}
                    aria-pressed={selected?.name === mod.name}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        setSelected(mod);
                      }
                    }}
                    className={`group flex cursor-pointer items-center rounded px-2 py-1.5 text-xs outline-none focus-visible:ring-1 focus-visible:ring-primary ${
                      selected?.name === mod.name ? "bg-surface-3" : "bg-surface-2 hover:bg-surface-3"
                    }`}
                    onClick={() => setSelected(mod)}>
                    <div className="min-w-0 flex-1">
                      <span className="text-content">{mod.name}</span>
                      {mod.generated && <span className="ml-2 text-muted">({t("dtframe.generated")})</span>}
                    </div>
                    <Tooltip content={t("common.delete")}>
                      <button
                        onClick={(e) => { e.stopPropagation(); void handleDelete(mod.name); }}
                        aria-label={t("dtframe.delete", { name: mod.name })}
                        className="ml-2 shrink-0 p-1 text-muted opacity-0 transition-opacity hover:text-danger group-hover:opacity-100 focus-visible:opacity-100">
                        <Icon name="trash" size={12} />
                      </button>
                    </Tooltip>
                  </div>
                ))}
              </div>
            )}
          </section>
        )}

        {selected && (
          <section>
            <h3 className={SECTION_TITLE}>{t("dtframe.moduleDetail")}</h3>
            <div className="space-y-2 rounded bg-surface-2 p-3 text-xs">
              {selected.doc && (
                <div>
                  <span className="text-muted">{t("dtframe.doc")}: </span>
                  <span className="text-content">{selected.doc}</span>
                </div>
              )}
              <div>
                <span className="text-muted">{t("dtframe.path")}: </span>
                <span className="break-all text-content">{selected.path}</span>
              </div>
              <div>
                <span className="text-muted">{t("dtframe.tables")}: </span>
                <span className="text-content">{selected.tables.join(", ") || "—"}</span>
              </div>
              <div>
                <span className="text-muted">{t("dtframe.perms")}: </span>
                <span className="break-all text-content">{selected.perms.join(", ") || "—"}</span>
              </div>
              <div>
                <span className="text-muted">{t("dtframe.routes")}: </span>
                <ul className="mt-1 space-y-0.5">
                  {selected.routes.map((route) => (
                    <li key={route} className="text-content">{route}</li>
                  ))}
                </ul>
              </div>
            </div>
          </section>
        )}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
