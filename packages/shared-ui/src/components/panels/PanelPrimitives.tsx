import type { ButtonHTMLAttributes, InputHTMLAttributes, ReactNode, TextareaHTMLAttributes } from "react";
import { Icon, type IconName } from "../Icons";

export function PanelHeader({ icon, title, action }: { icon: IconName; title: string; action?: ReactNode }) {
  return (
    <div className="flex h-11 shrink-0 items-center gap-2 border-b border-border bg-surface px-3">
      <Icon name={icon} size={15} className="text-primary" />
      <h2 className="min-w-0 flex-1 truncate text-xs font-semibold text-content-2">{title}</h2>
      {/* action 带 stable class：宿主壳可用 CSS 给浮动控件（如 webui 侧栏
          双横条去重后的浮动关闭钮）让位。 */}
      {action != null && <span className="panel-header-action inline-flex items-center">{action}</span>}
    </div>
  );
}

export function PanelCreateForm({ children }: { children: ReactNode }) {
  return <div className="mb-4 space-y-2 border-b border-border bg-surface-2 p-3.5">{children}</div>;
}

export function PanelInput({ className = "", ...props }: InputHTMLAttributes<HTMLInputElement>) {
  const ariaLabel = props["aria-label"] ?? (typeof props.placeholder === "string" ? props.placeholder : undefined);
  return (
    <input
      {...props}
      aria-label={ariaLabel}
      className={`h-10 w-full rounded-md border border-border bg-base px-3 text-sm text-content outline-none placeholder:text-muted focus:border-primary focus:ring-2 focus:ring-[var(--focus-ring)] disabled:opacity-60 ${className}`}
    />
  );
}

export function PanelTextarea({ className = "", ...props }: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  const ariaLabel = props["aria-label"] ?? (typeof props.placeholder === "string" ? props.placeholder : undefined);
  return (
    <textarea
      {...props}
      aria-label={ariaLabel}
      className={`w-full resize-none rounded-md border border-border bg-base px-3 py-2.5 text-sm text-content outline-none placeholder:text-muted focus:border-primary focus:ring-2 focus:ring-[var(--focus-ring)] disabled:opacity-60 ${className}`}
    />
  );
}

export function PanelPrimaryButton({ className = "", children, ...props }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button
      type="button"
      {...props}
      className={`flex h-10 w-full items-center justify-center gap-2 rounded-md bg-primary px-3 text-sm font-semibold text-white hover:bg-brand-hover disabled:cursor-not-allowed disabled:opacity-50 ${className}`}
    >
      {children}
    </button>
  );
}

export function PanelEmptyState({ children }: { children: ReactNode }) {
  return <div className="flex min-h-32 items-center justify-center border-y border-border/70 px-5 text-center text-xs leading-5 text-muted">{children}</div>;
}
