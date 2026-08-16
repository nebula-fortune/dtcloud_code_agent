import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  tauriSshTest, tauriSshSave, tauriSshList, tauriSshDelete,
} from "../../lib/tauri";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";

/**
 * 远程连接面板（独立侧边栏项）。
 *
 * 从原 ToolsPanel 拆出。管理 SSH 远程连接：测试连通性、保存连接配置（不含密码）、
 * 删除已保存的连接。密码仅本次会话用于测试，不持久化。
 */
export function RemotePanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [sshHost, setSshHost] = useState("");
  const [sshPort, setSshPort] = useState(22);
  const [sshUser, setSshUser] = useState("");
  const [sshPassword, setSshPassword] = useState("");
  const [sshName, setSshName] = useState("");
  const [sshList, setSshList] = useState<Array<{ name: string; host: string; port: number; user: string }>>([]);
  const [sshTesting, setSshTesting] = useState(false);
  const [sshResult, setSshResult] = useState("");
  const [sshStatus, setSshStatus] = useState<"success" | "error">("success");

  const loadSsh = async () => {
    try { setSshList(await tauriSshList()); }
    catch (e) { toast(formatError(e, t("error.loadFailed")), "error"); }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(loadSsh);

  const handleSshTest = async () => {
    setSshTesting(true); setSshResult(""); setSshStatus("success");
    try {
      const result = await tauriSshTest(sshHost, sshPort, sshUser, sshPassword || undefined);
      setSshResult(t("remote.success", { result }));
      setSshStatus("success");
    } catch (e) {
      setSshResult(t("remote.failed", { error: formatError(e, t("error.operationFailed")) }));
      setSshStatus("error");
    } finally { setSshTesting(false); }
  };

  const handleSshSave = async () => {
    if (!sshName.trim()) return;
    try {
      await tauriSshSave(sshName, sshHost, sshPort, sshUser);
      setSshName("");
      loadSsh();
      // 明示：保存的连接不含密码（出于安全），密码仅本次会话用于测试
      toast(t("remote.savedNoPassword"), "info");
    } catch (e) {
      toast(formatError(e, t("remote.saveFailed", { error: formatError(e, t("error.operationFailed")) })), "error");
    }
  };

  const handleSshDelete = async (name: string) => {
    try {
      await tauriSshDelete(name);
      loadSsh();
    } catch (e) {
      toast(formatError(e, t("error.deleteFailed")), "error");
    }
  };

  const handleSshSelect = (config: { host: string; port: number; user: string }) => {
    setSshHost(config.host);
    setSshPort(config.port);
    setSshUser(config.user);
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="terminal" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("remote.title")}</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4">
        <div className="space-y-2">
          <div className="flex gap-2">
            <input value={sshHost} onChange={(e) => setSshHost(e.target.value)} placeholder={t("remote.host")} className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <input type="number" value={sshPort} onChange={(e) => setSshPort(parseInt(e.target.value) || 22)} className="w-20 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <input value={sshUser} onChange={(e) => setSshUser(e.target.value)} placeholder={t("remote.user")} className="w-28 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
          </div>
          <div className="flex gap-2">
            <input type="password" value={sshPassword} onChange={(e) => setSshPassword(e.target.value)} placeholder={t("remote.password")} className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
          </div>
          <div className="flex gap-2 items-center">
            <button onClick={handleSshTest} disabled={sshTesting}
              className="px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
              style={{ background: "var(--color-primary)" }}>
              {sshTesting ? t("remote.testing") : t("remote.testConn")}
            </button>
            <input value={sshName} onChange={(e) => setSshName(e.target.value)} placeholder={t("remote.saveName")} className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <button onClick={handleSshSave} className="px-3 py-1.5 rounded text-xs border border-border text-muted hover:text-content">{t("remote.save")}</button>
          </div>
          {sshResult && <p className="text-xs" style={{ color: sshStatus === "success" ? "var(--color-success)" : "var(--color-danger)" }}>{sshResult}</p>}
          {sshList.length > 0 && (
            <div className="mt-2">
              <p className="text-xs text-muted mb-1">{t("remote.saved")}</p>
              {sshList.map((s) => (
                <div key={s.name} className="flex items-center justify-between text-xs px-2 py-1.5 bg-surface-2 rounded mb-1">
                  <button onClick={() => handleSshSelect(s)} className="flex-1 text-left hover:text-primary">
                    {s.name}: {s.user}@{s.host}:{s.port}
                  </button>
                  <button onClick={() => handleSshDelete(s.name)} aria-label={`${t("common.delete")} ${s.name}`} className="ml-2 text-danger hover:text-danger/80">{t("remote.delete")}</button>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
