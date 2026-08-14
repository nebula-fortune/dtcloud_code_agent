import type { ReactNode } from "react";
import { ErrorBoundary as SharedErrorBoundary } from "@dtcloud/shared-ui/components/ErrorBoundary";
import i18n from "../../i18n";

export function ErrorBoundary({ children }: { children: ReactNode }) {
  return (
    <SharedErrorBoundary
      onError={(error, info) => console.error("[ErrorBoundary:webui]", error, info.componentStack ?? "")}
      fallback={(error) => (
        <div className="flex items-center justify-center h-full p-8" role="alert">
          <div className="text-center space-y-4 max-w-md">
            <div className="w-16 h-16 rounded-full mx-auto flex items-center justify-center" style={{ background: "var(--color-danger-light)" }} aria-hidden="true">
              <svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="var(--color-danger)" strokeWidth={2}>
                <circle cx="12" cy="12" r="10" />
                <line x1="12" y1="8" x2="12" y2="12" />
                <line x1="12" y1="16" x2="12.01" y2="16" />
              </svg>
            </div>
            <h2 className="text-lg font-bold text-content">{i18n.t("errorBoundary.title")}</h2>
            <p className="text-sm text-muted">{error.message || i18n.t("errorBoundary.unknown")}</p>
            <button onClick={() => window.location.reload()} className="px-4 py-2 text-white rounded text-sm font-medium" style={{ background: "var(--color-primary)" }}>
              {i18n.t("errorBoundary.reload")}
            </button>
          </div>
        </div>
      )}
    >
      {children}
    </SharedErrorBoundary>
  );
}
