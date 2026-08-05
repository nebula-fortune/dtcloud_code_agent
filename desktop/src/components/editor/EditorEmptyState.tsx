import { useTranslation } from "react-i18next";

/**
 * 编辑器空状态（无打开文件时显示）。
 * 独立成轻量组件：App 在未打开任何文件时渲染它，从而不必加载 Monaco 代码块。
 */
export function EditorEmptyState() {
  const { t } = useTranslation();
  return (
    <div className="flex-1 flex items-center justify-center bg-base text-muted text-sm">
      <div className="text-center space-y-2">
        <div
          className="w-12 h-12 rounded mx-auto flex items-center justify-center text-white font-bold text-xl"
          style={{ background: "var(--color-primary)" }}
        >
          D
        </div>
        <div>{t("app.name")}</div>
        <div className="text-xs">{t("codeEditor.openFileToEdit")}</div>
      </div>
    </div>
  );
}
