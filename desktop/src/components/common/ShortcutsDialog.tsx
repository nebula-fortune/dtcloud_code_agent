import { useTranslation } from "react-i18next";
import { ShortcutsDialogShell } from "@dtcloud/shared-ui/components/ShortcutsDialogShell";
import { SHORTCUT_DIALOG_ROWS } from "../../lib/shortcuts";

interface Props {
  onClose: () => void;
}

/** 键盘快捷键说明对话框：外壳（遮罩/焦点陷阱/标题栏）在 shared-ui 的
 *  ShortcutsDialogShell，行数据与全局快捷键监听同源（lib/shortcuts.ts）。 */
export function ShortcutsDialog({ onClose }: Props) {
  const { t } = useTranslation();

  return (
    <ShortcutsDialogShell
      onClose={onClose}
      title={t("shortcuts.title")}
      closeLabel={t("common.close")}
      rows={SHORTCUT_DIALOG_ROWS.map((row) => ({ id: row.labelKey, label: t(row.labelKey), keys: row.keys }))}
    />
  );
}
