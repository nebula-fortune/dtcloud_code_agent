import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  tauriSshTest, tauriSshSave, tauriSshList, tauriSshDelete,
} from "../../lib/tauri";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";
import { PanelHeader, PanelInput, PanelPrimaryButton } from "./PanelPrimitives";

/** 远程连接面板。窄侧栏下表单纵向排布（label 在上、控件全宽），
 *  host/port/user 横排会把 host 压到 100px 以下。 */
export function RemotePanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [sshHost, setSshHost] = useState("");
  const [sshPort, setSshPort] = useState("22");
  const [sshUser, setSshUser] = useState("");
  const [sshPassword, setSshPassword] = useState("");
  const [sshName, setSshName] = useState("");
  const [sshList, setSshList] = useState<Array<{ name: string; host: string; port: number; user: string }>>([]);
  const [sshTesting, setSshTesting] = useState(false);
  const [showPassword, setShowPassword] = useState(false);
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const loadSsh = async () => {
    try { setSshList(await tauriSshList()); }
    catch (e) { toast(formatError(e, t("error.loadFailed")), "error"); }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(loadSsh);

  const portNumber = () => {
    const parsed = parseInt(sshPort, 10);
    return Number.isFinite(parsed) && parsed > 0 && parsed < 65536 ? parsed : 22;
  };

  const handleSshTest = async () => {
    if (!sshHost.trim()) return;
    setSshTesting(true);
    try {
      const result = await tauriSshTest(sshHost, portNumber(), sshUser, sshPassword || undefined);
      toast(t("remote.success", { result }), "success");
    } catch (e) {
      toast(t("remote.failed", { error: formatError(e, t("error.operationFailed")) }), "error");
    } finally { setSshTesting(false); }
  };

  const handleSshSave = async () => {
    if (!sshName.trim() || !sshHost.trim()) return;
    try {
      await tauriSshSave(sshName, sshHost, portNumber(), sshUser);
      setSshName("");
      loadSsh();
      // 明示：保存的连接不含密码（出于安全），密码仅本次会话用于测试
      toast(t("remote.savedNoPassword"), "info");
    } catch (e) {
      toast(formatError(e, t("remote.saveFailed", { error: formatError(e, t("error.operationFailed")) })), "error");
    }
  };

  const handleSshDelete = async (name: string) => {
    if (!await confirm({ message: t("error.deleteConfirm", { name }), confirmText: t("common.delete"), danger: true })) return;
    try {
      await tauriSshDelete(name);
      loadSsh();
    } catch (e) {
      toast(formatError(e, t("error.deleteFailed")), "error");
    }
  };

  const handleSshSelect = (config: { host: string; port: number; user: string }) => {
    setSshHost(config.host);
    setSshPort(String(config.port));
    setSshUser(config.user);
  };

  return (
    <div className="flex flex-col h-full">
      <PanelHeader icon="terminal" title={t("remote.title")} />

      <div className="flex-1 overflow-y-auto p-3">
        <div className="space-y-3">
          <div className="space-y-1">
            <label htmlFor="ssh-host" className="block text-xs font-medium text-content-2">{t("remote.host")}</label>
            <PanelInput id="ssh-host" value={sshHost} onChange={(e) => setSshHost(e.target.value)} placeholder={t("remote.host")} className="!h-9" />
          </div>
          <div className="flex gap-2">
            <div className="space-y-1">
              <label htmlFor="ssh-port" className="block text-xs font-medium text-content-2">{t("remote.port")}</label>
              <PanelInput
                id="ssh-port"
                type="number"
                value={sshPort}
                onChange={(e) => setSshPort(e.target.value)}
                aria-label={t("remote.port")}
                className="!h-9 w-20"
              />
            </div>
            <div className="min-w-0 flex-1 space-y-1">
              <label htmlFor="ssh-user" className="block text-xs font-medium text-content-2">{t("remote.user")}</label>
              <PanelInput id="ssh-user" value={sshUser} onChange={(e) => setSshUser(e.target.value)} placeholder={t("remote.user")} className="!h-9" />
            </div>
          </div>
          <div className="space-y-1">
            <label htmlFor="ssh-password" className="block text-xs font-medium text-content-2">{t("remote.password")}</label>
            <div className="relative">
              <input
                id="ssh-password"
                type={showPassword ? "text" : "password"}
                value={sshPassword}
                onChange={(e) => setSshPassword(e.target.value)}
                placeholder={t("remote.password")}
                className="h-9 w-full rounded border border-border bg-base px-3 pr-9 text-sm text-content outline-none focus:border-primary"
              />
              <Tooltip
                content={showPassword ? t("remote.hidePassword") : t("remote.showPassword")}
                wrapperClassName="absolute right-1.5 top-1/2 -translate-y-1/2"
              >
                <button
                  type="button"
                  onClick={() => setShowPassword((v) => !v)}
                  aria-label={showPassword ? t("remote.hidePassword") : t("remote.showPassword")}
                  aria-pressed={showPassword}
                  className="rounded p-1 font-mono text-[10px] text-muted hover:text-content"
                >
                  {showPassword ? "abc" : "***"}
                </button>
              </Tooltip>
            </div>
          </div>
          <div className="flex items-center gap-2 pt-1">
            <button
              onClick={handleSshTest}
              disabled={sshTesting || !sshHost.trim()}
              className="h-9 shrink-0 rounded border border-primary/40 px-3 text-xs text-primary transition-colors hover:bg-primary/10 disabled:cursor-not-allowed disabled:opacity-50"
            >
              {sshTesting ? t("remote.testing") : t("remote.testConn")}
            </button>
            <PanelInput
              value={sshName}
              onChange={(e) => setSshName(e.target.value)}
              placeholder={t("remote.saveName")}
              aria-label={t("remote.saveName")}
              className="!h-9 min-w-0 flex-1"
            />
            <PanelPrimaryButton
              onClick={handleSshSave}
              disabled={!sshName.trim() || !sshHost.trim()}
              className="!h-9 !w-auto shrink-0 !text-xs !font-normal"
            >
              {t("remote.save")}
            </PanelPrimaryButton>
          </div>

          {sshList.length > 0 && (
            <div className="mt-2">
              <p className="mb-1 text-xs text-muted">{t("remote.saved")}</p>
              <ul className="space-y-1">
                {sshList.map((s) => (
                  <li key={s.name} className="group flex items-center rounded bg-surface-2 px-2 py-1.5 text-xs">
                    <div className="min-w-0 flex-1">
                      <Tooltip content={`${s.user}@${s.host}:${s.port}`}>
                        <button
                          onClick={() => handleSshSelect(s)}
                          className="w-full truncate text-left text-content-2 hover:text-primary"
                        >
                          <span className="text-content">{s.name}</span>
                          <span className="text-muted"> · {s.user}@{s.host}:{s.port}</span>
                        </button>
                      </Tooltip>
                    </div>
                    <Tooltip content={t("common.delete")}>
                      <button
                        onClick={() => handleSshDelete(s.name)}
                        aria-label={t("error.deleteConfirm", { name: s.name })}
                        className="ml-2 shrink-0 p-1 text-muted opacity-0 transition-opacity hover:text-danger group-hover:opacity-100 focus-visible:opacity-100"
                      >
                        <Icon name="trash" size={12} />
                      </button>
                    </Tooltip>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
