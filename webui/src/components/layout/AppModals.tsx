import { lazy, Suspense } from "react";
import { useTranslation } from "react-i18next";
import { useToast } from "@dtcloud/shared-ui/components/Toast";
import { LoadingSkeleton } from "@dtcloud/shared-ui/components/LoadingSkeleton";
import type { AppModal } from "../../hooks/useAppShell";

// 模态按需加载：命令面板/快捷键对话框（连带 shared Modal 原语）移出 entry chunk。
// 二者本来就是条件渲染的按需 UI，懒加载只增加首开的 chunk 拉取。
const CommandPalette = lazy(() =>
  import("./CommandPalette").then((m) => ({ default: m.CommandPalette }))
);
const ShortcutsDialog = lazy(() =>
  import("../common/ShortcutsDialog").then((m) => ({ default: m.ShortcutsDialog }))
);
// 设置中心模态（xl 大窗），按需加载
const SettingsModalHost = lazy(() =>
  import("../settings/SettingsModalHost").then((m) => ({ default: m.SettingsModalHost }))
);

interface Props {
  modal: AppModal | null;
  onClose: () => void;
  onNewSession: () => void;
  onToggleTheme: () => void;
  onToggleSidebar: () => void;
  onShowShortcuts: () => void;
}

/** App 模态层：命令面板与快捷键对话框（互斥，由 shell modal 驱动）。 */
export function AppModals({ modal, onClose, onNewSession, onToggleTheme, onToggleSidebar, onShowShortcuts }: Props) {
  const { t } = useTranslation();
  const { toast } = useToast();
  // 模态 chunk 首开拉取期间给出遮罩 + loading，慢网下 Ctrl+K 不再无反馈
  return (
    <Suspense
      fallback={
        modal !== null ? (
          <div className="fixed inset-0 z-[var(--z-overlay)] grid place-items-center bg-black/35">
            <LoadingSkeleton message={t("sidebarPanel.loading")} />
          </div>
        ) : null
      }
    >
      {modal === "palette" && (
        <CommandPalette
          onClose={onClose}
          onNewSession={onNewSession}
          onToggleTheme={onToggleTheme}
          onToggleSidebar={onToggleSidebar}
          onShowShortcuts={onShowShortcuts}
          onClearChat={() => toast(t("app.clearHint"), "info")}
        />
      )}
      {modal === "shortcuts" && <ShortcutsDialog onClose={onClose} />}
      {modal === "settings" && <SettingsModalHost open onClose={onClose} />}
    </Suspense>
  );
}
