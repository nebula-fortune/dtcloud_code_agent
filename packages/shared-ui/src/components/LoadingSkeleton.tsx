import type { ReactNode } from "react";

interface Props {
  message: string;
  indicator?: ReactNode;
  className?: string;
}

export function LoadingSkeleton({ message, indicator, className = "flex items-center justify-center h-full p-8" }: Props) {
  return (
    <div className={className} role="status" aria-live="polite" aria-busy="true">
      <div className="flex items-center gap-3 text-muted text-sm">
        {indicator ?? <span className="h-4 w-4 animate-spin rounded-full border-2 border-current border-r-transparent" aria-hidden="true" />}
        <span>{message}</span>
      </div>
    </div>
  );
}
