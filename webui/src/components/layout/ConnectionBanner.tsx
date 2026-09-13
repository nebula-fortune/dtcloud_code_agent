import { useTranslation } from "react-i18next";

interface Props {
  connectionState: "connecting" | "connected" | "offline";
  error: string | null;
  onRetry: () => void;
}

/** 非 connected 时的连接横幅；connected 时不渲染。 */
export function ConnectionBanner({ connectionState, error, onRetry }: Props) {
  const { t } = useTranslation();
  if (connectionState === "connected") return null;
  return (
    <div className="connection-banner" role="status">
      <span className={`connection-indicator ${connectionState}`} />
      <span className="min-w-0 flex-1">
        {connectionState === "connecting" ? t("app.connecting") : (error || t("app.offline"))}
      </span>
      <button type="button" onClick={onRetry} disabled={connectionState === "connecting"}>
        {t("app.retryNow")}
      </button>
    </div>
  );
}
