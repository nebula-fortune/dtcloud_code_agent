import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";

interface EditorEmptyStateProps {
  onBrowseFiles?: () => void;
  onQuickOpen?: () => void;
  onOpenTerminal?: () => void;
}

/**
 * 编辑器空状态（无打开文件时显示）。
 * 独立成轻量组件：App 在未打开任何文件时渲染它，从而不必加载 Monaco 代码块。
 */
export function EditorEmptyState({ onBrowseFiles, onQuickOpen, onOpenTerminal }: EditorEmptyStateProps) {
  const { t } = useTranslation();

  const actions = [
    { id: "browse", label: t("codeEditor.browseFiles"), icon: "files" as const, onClick: onBrowseFiles },
    { id: "quick-open", label: t("codeEditor.quickOpen"), icon: "search" as const, onClick: onQuickOpen },
    { id: "terminal", label: t("codeEditor.openTerminal"), icon: "terminal" as const, onClick: onOpenTerminal },
  ].filter((action) => action.onClick);

  return (
    <div className="flex flex-1 items-center justify-center bg-base px-8 py-10 text-content">
      <div className="w-full max-w-xl">
        <div className="mb-8 flex items-center gap-4">
          <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-md bg-primary text-base font-bold text-white">
            D
          </div>
          <div className="min-w-0">
            <h1 className="text-lg font-semibold">{t("codeEditor.workspace")}</h1>
            <p className="mt-1 text-sm text-muted">{t("codeEditor.openFileToEdit")}</p>
          </div>
        </div>

        <div className="divide-y divide-border border-y border-border">
          {actions.map((action) => (
            <button
              key={action.id}
              type="button"
              onClick={action.onClick}
              className="group flex min-h-12 w-full items-center gap-3 px-3 text-left text-sm text-content-2 transition-colors hover:bg-surface hover:text-content focus-visible:bg-surface focus-visible:text-content"
            >
              <Icon name={action.icon} size={16} className="text-muted transition-colors group-hover:text-primary" />
              <span className="font-medium">{action.label}</span>
              <Icon name="chevronRight" size={14} className="ml-auto text-muted opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100" />
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
