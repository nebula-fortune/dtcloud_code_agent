import type { ReactNode } from "react";
import { ErrorBoundary as SharedErrorBoundary } from "@dtcloud/shared-ui/components/ErrorBoundary";
import i18n from "../../i18n";

interface Props {
  children: ReactNode;
  fallback?: ((error: Error, reset: () => void, t: (key: string, params?: Record<string, unknown>) => string) => ReactNode) | null;
  name?: string;
}

export function ErrorBoundary({ children, fallback, name }: Props) {
  const t = i18n.t.bind(i18n);
  return (
    <SharedErrorBoundary
      name={name}
      onError={(error, info, boundaryName) => console.error(`[ErrorBoundary:${boundaryName ?? "unknown"}]`, error, info.componentStack ?? "")}
      fallback={(error, reset) => fallback ? fallback(error, reset, t) : (
        <div className="flex items-center justify-center h-full p-6" role="alert">
          <div className="text-center space-y-3 max-w-sm">
            <div className="w-14 h-14 rounded-full mx-auto flex items-center justify-center" style={{ background: "var(--color-danger-light)" }} aria-hidden="true">
              <svg width="28" height="28" viewBox="0 0 24 24" fill="none" stroke="var(--color-danger)" strokeWidth={2}>
                <circle cx="12" cy="12" r="10" />
                <line x1="12" y1="8" x2="12" y2="12" />
                <line x1="12" y1="16" x2="12.01" y2="16" />
              </svg>
            </div>
            <h3 className="text-base font-bold text-content">
              {name ? t("error.boundary.titled", { name }) : t("error.boundary.title")}
            </h3>
            <p className="text-xs text-muted break-all">{error.message || t("error.boundary.unknown")}</p>
            <div className="flex items-center justify-center gap-2 pt-1">
              <button onClick={reset} className="px-3 py-1.5 rounded text-xs font-medium border border-border text-content hover:bg-surface-2">{t("common.retry")}</button>
              <button onClick={() => window.location.reload()} className="px-3 py-1.5 text-white rounded text-xs font-medium" style={{ background: "var(--color-primary)" }}>{t("error.boundary.reload")}</button>
            </div>
          </div>
        </div>
      )}
    >
      {children}
    </SharedErrorBoundary>
  );
}
