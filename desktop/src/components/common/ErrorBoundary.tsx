import { Component, type ReactNode } from "react";
import i18n from "../../i18n";

interface Props {
  children: ReactNode;
  /** 自定义渲染 fallback；不传则使用默认错误界面。设为 null 表示仅捕获不渲染（不推荐）。 */
  fallback?: ((error: Error, reset: () => void, t: (key: string, params?: Record<string, unknown>) => string) => ReactNode) | null;
  /** 错误边界名称，用于日志定位（如 "FileExplorer"）。 */
  name?: string;
}

interface State {
  hasError: boolean;
  error?: Error;
  /** 每次重置时递增，强制刷新子树 */
  resetToken: number;
}

/**
 * 错误边界组件。
 *
 * 用法：
 *   <ErrorBoundary name="FileExplorer">{children}</ErrorBoundary>
 *   <ErrorBoundary name="ChatPanel" fallback={(e, reset, t) => <MyErrorUI .../>}>...</ErrorBoundary>
 *
 * 支持局部隔离：单个面板抛错不会让整个应用白屏丢失其他面板状态。
 * 文案走 i18n（key 前缀 error.boundary.*）。
 */
export class ErrorBoundary extends Component<Props, State> {
  override state: State = { hasError: false, resetToken: 0 };

  static getDerivedStateFromError(error: Error): Partial<State> {
    return { hasError: true, error };
  }

  override componentDidCatch(error: Error, info: { componentStack?: string }) {
    const name = this.props.name ?? "unknown";
    console.error(`[ErrorBoundary:${name}]`, error, info?.componentStack ?? "");
  }

  handleReload = () => {
    window.location.reload();
  };

  handleReset = () => {
    this.setState((s) => ({ hasError: false, error: undefined, resetToken: s.resetToken + 1 }));
  };

  override render() {
    if (this.state.hasError) {
      const t = i18n.t.bind(i18n);
      // 自定义 fallback
      if (this.props.fallback) {
        return this.props.fallback(this.state.error ?? new Error(t("error.boundary.unknown")), this.handleReset, t);
      }
      const name = this.props.name;
      return (
        <div className="flex items-center justify-center h-full p-6">
          <div className="text-center space-y-3 max-w-sm">
            <div
              className="w-14 h-14 rounded-full mx-auto flex items-center justify-center"
              style={{ background: "rgba(220,53,69,0.15)" }}
            >
              <svg width="28" height="28" viewBox="0 0 24 24" fill="none" stroke="var(--color-danger)" strokeWidth={2}>
                <circle cx="12" cy="12" r="10" />
                <line x1="12" y1="8" x2="12" y2="12" />
                <line x1="12" y1="16" x2="12.01" y2="16" />
              </svg>
            </div>
            <h3 className="text-base font-bold text-content">
              {name ? t("error.boundary.titled", { name }) : t("error.boundary.title")}
            </h3>
            <p className="text-xs text-muted break-all">
              {this.state.error?.message || t("error.boundary.unknown")}
            </p>
            <div className="flex items-center justify-center gap-2 pt-1">
              <button
                onClick={this.handleReset}
                className="px-3 py-1.5 rounded text-xs font-medium border border-border text-content hover:bg-surface-2"
              >
                {t("common.retry")}
              </button>
              <button
                onClick={this.handleReload}
                className="px-3 py-1.5 text-white rounded text-xs font-medium"
                style={{ background: "var(--color-primary)" }}
              >
                {t("error.boundary.reload")}
              </button>
            </div>
          </div>
        </div>
      );
    }
    return <>{this.props.children}</>;
  }
}
