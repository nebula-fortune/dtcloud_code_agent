import type { ReactNode } from "react";

export interface SettingsRowProps {
  /** 行标签（关联控件 id）。 */
  label: string;
  htmlFor?: string;
  /** 标签下方的辅助说明。 */
  hint?: string;
  /** 右侧控件。 */
  children: ReactNode;
}

/**
 * 设置行：左 label + 辅助说明，右控件。宽版设置页（SettingsModal）内的标准
 * 排版单元，避免窄栏布局里 label 被挤压换行、控件过窄的问题。
 */
export function SettingsRow({ label, htmlFor, hint, children }: SettingsRowProps) {
  return (
    <div className="flex items-center justify-between gap-8 border-b border-border-1/60 py-3.5 last:border-b-0">
      <div className="min-w-0">
        {htmlFor ? (
          <label htmlFor={htmlFor} className="block text-sm text-content-1">{label}</label>
        ) : (
          <div className="text-sm text-content-1">{label}</div>
        )}
        {hint && <p className="mt-0.5 text-xs text-content-4">{hint}</p>}
      </div>
      <div className="flex shrink-0 items-center">{children}</div>
    </div>
  );
}
