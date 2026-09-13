import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { checkForUpdate, downloadAndInstallUpdate } from "../../lib/tauri";
import { formatError } from "../../lib/utils";

export function SettingsAboutSection() {
  const { t } = useTranslation();
  const [version, setVersion] = useState("");
  const [checking, setChecking] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<{ available: boolean; version: string; body: string } | null>(null);
  const [message, setMessage] = useState("");
  const [messageStatus, setMessageStatus] = useState<"success" | "error" | "info">("info");

  useEffect(() => {
    void import("@tauri-apps/api/app").then(({ getVersion }) => getVersion()).then(setVersion).catch(() => setVersion(""));
  }, []);

  const handleCheck = async () => {
    setChecking(true);
    setMessage("");
    try {
      const info = await checkForUpdate();
      if (info === null) {
        setUpdateInfo(null);
        setMessageStatus("info");
        setMessage(t("settings.about.notSupported"));
      } else if (info.available) {
        setUpdateInfo({ available: true, version: info.version, body: info.body });
        setMessageStatus("info");
        setMessage(t("settings.about.updateAvailable", { version: info.version }));
      } else {
        setUpdateInfo({ available: false, version: "", body: "" });
        setMessageStatus("success");
        setMessage(t("settings.about.upToDate"));
      }
    } catch (error) {
      setMessageStatus("error");
      setMessage(formatError(error, t("error.operationFailed")));
    } finally {
      setChecking(false);
    }
  };

  const handleInstall = async () => {
    setUpdating(true);
    setMessage("");
    try {
      await downloadAndInstallUpdate();
      setMessageStatus("success");
      setMessage(t("settings.about.installed"));
    } catch (error) {
      setMessageStatus("error");
      setMessage(formatError(error, t("error.operationFailed")));
    } finally {
      setUpdating(false);
    }
  };

  return (
    <section>
      <h3 className="mb-3 text-xs font-semibold uppercase tracking-wide text-muted">{t("settings.about.title")}</h3>
      <div className="space-y-3">
        <div className="flex items-center gap-3 text-sm">
          <span className="w-24 text-content-2">{t("settings.about.version")}</span>
          <span className="font-mono text-content">{version || "—"}</span>
        </div>
        <button onClick={handleCheck} disabled={checking} className="rounded border border-border px-3 py-1.5 text-xs text-content-2 transition-colors hover:border-primary hover:text-content disabled:opacity-50">
          {checking ? t("settings.about.checking") : t("settings.about.checkUpdate")}
        </button>
        {updateInfo?.available && (
          <button onClick={handleInstall} disabled={updating} className="ml-2 rounded bg-primary px-3 py-1.5 text-xs text-white disabled:opacity-50">
            {updating ? t("settings.about.installing") : t("settings.about.install", { version: updateInfo.version })}
          </button>
        )}
        {message && <p role={messageStatus === "error" ? "alert" : "status"} className="text-xs" style={{ color: messageStatus === "success" ? "var(--color-success)" : messageStatus === "error" ? "var(--color-danger)" : "var(--color-primary)" }}>{message}</p>}
        {updateInfo?.available && updateInfo.body && <pre className="mt-2 max-h-40 overflow-y-auto whitespace-pre-wrap rounded bg-base p-2 font-mono text-xs text-content-2">{updateInfo.body}</pre>}
      </div>
    </section>
  );
}
