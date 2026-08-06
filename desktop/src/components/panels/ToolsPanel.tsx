import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import type { UnlistenFn } from "@tauri-apps/api/event";
import {
  tauriSshTest, tauriSshSave, tauriSshList, tauriSshDelete,
  tauriSpecGenerate, onSpecEvent,
} from "../../lib/tauri";
import { formatError, parseCommandError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "../common/Icons";

export function ToolsPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  // SSH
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

  useEffect(() => {
    loadSsh();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- mount-only: 仅在挂载时加载一次
  }, []);

  const handleSshTest = async () => {
    setSshTesting(true); setSshResult(""); setSshStatus("success");
    try {
      const result = await tauriSshTest(sshHost, sshPort, sshUser, sshPassword || undefined);
      setSshResult(t("tools.ssh.success", { result }));
      setSshStatus("success");
    } catch (e) {
      setSshResult(t("tools.ssh.failed", { error: formatError(e) }));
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
      toast(t("tools.ssh.savedNoPassword"), "info");
    } catch (e) {
      toast(formatError(e, t("tools.ssh.saveFailed", { error: formatError(e) })), "error");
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

  // Spec 规格生成器
  const [specReq, setSpecReq] = useState("");
  const [specResult, setSpecResult] = useState("");
  const [specRunning, setSpecRunning] = useState(false);

  const handleSpec = async () => {
    if (!specReq.trim()) return;
    setSpecRunning(true);
    setSpecResult("");
    // 先注册监听，再发起调用，确保捕获结果事件
    let unlisten: UnlistenFn | undefined;
    try {
      unlisten = await onSpecEvent((data) => {
        setSpecResult((prev) => prev + data);
      });
      await tauriSpecGenerate(specReq);
    } catch (e) {
      // 后端返回 SPEC_* 错误码时走 i18n 映射，否则用 formatError 兜底
      const parsed = parseCommandError(e, "tools.spec.errors");
      if (parsed) {
        setSpecResult(t(parsed.i18nKey, parsed.params ?? {}));
      } else {
        setSpecResult(t("tools.spec.failed", { error: formatError(e) }));
      }
    } finally {
      setSpecRunning(false);
      unlisten?.();
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="tools" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("tools.title")}</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4 space-y-6">
        {/* SSH */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">{t("tools.ssh.title")}</h3>
          <div className="space-y-2">
            <div className="flex gap-2">
              <input value={sshHost} onChange={(e) => setSshHost(e.target.value)} placeholder={t("tools.ssh.host")} className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
              <input type="number" value={sshPort} onChange={(e) => setSshPort(parseInt(e.target.value) || 22)} className="w-20 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
              <input value={sshUser} onChange={(e) => setSshUser(e.target.value)} placeholder={t("tools.ssh.user")} className="w-28 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            </div>
            <div className="flex gap-2">
              <input type="password" value={sshPassword} onChange={(e) => setSshPassword(e.target.value)} placeholder={t("tools.ssh.password")} className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            </div>
            <div className="flex gap-2 items-center">
              <button onClick={handleSshTest} disabled={sshTesting}
                className="px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
                style={{ background: "var(--color-primary)" }}>
                {sshTesting ? t("tools.ssh.testing") : t("tools.ssh.testConn")}
              </button>
              <input value={sshName} onChange={(e) => setSshName(e.target.value)} placeholder={t("tools.ssh.saveName")} className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
              <button onClick={handleSshSave} className="px-3 py-1.5 rounded text-xs border border-border text-muted hover:text-content">{t("tools.ssh.save")}</button>
            </div>
            {sshResult && <p className="text-xs" style={{ color: sshStatus === "success" ? "var(--color-success)" : "var(--color-danger)" }}>{sshResult}</p>}
            {sshList.length > 0 && (
              <div className="mt-2">
                <p className="text-xs text-muted mb-1">{t("tools.ssh.saved")}</p>
                {sshList.map((s) => (
                  <div key={s.name} className="flex items-center justify-between text-xs px-2 py-1.5 bg-surface-2 rounded mb-1">
                    <button onClick={() => handleSshSelect(s)} className="flex-1 text-left hover:text-primary">
                      {s.name}: {s.user}@{s.host}:{s.port}
                    </button>
                    <button onClick={() => handleSshDelete(s.name)} aria-label={`${t("common.delete")} ${s.name}`} className="ml-2 text-danger hover:text-danger/80">{t("tools.ssh.delete")}</button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </section>

        {/* Spec Generator */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">{t("tools.spec.title")}</h3>
          <div className="space-y-2">
            <textarea value={specReq} onChange={(e) => setSpecReq(e.target.value)}
              placeholder={t("tools.spec.placeholder")}
              rows={3}
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none resize-y" />
            <button onClick={handleSpec} disabled={specRunning}
              className="px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
              style={{ background: "var(--color-primary)" }}>
              {specRunning ? t("tools.spec.generating") : t("tools.spec.generate")}
            </button>
            {specResult && (
              <pre className="mt-2 p-2 bg-base rounded text-xs text-content-2 font-mono whitespace-pre-wrap max-h-40 overflow-y-auto">{specResult}</pre>
            )}
          </div>
        </section>

        {/* DTCloud Module Creator - 已移至独立 DTCloud 面板 */}
      </div>
    </div>
  );
}
