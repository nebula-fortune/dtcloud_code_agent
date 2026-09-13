import { useTranslation } from "react-i18next";
import { ShortcutsDialogShell } from "@dtcloud/shared-ui/components/ShortcutsDialogShell";
import { APP_SHORTCUTS, displayShortcut } from "../../lib/shortcuts";

interface Props {
  onClose: () => void;
}

// 与 App.tsx 全局快捷键监听共用 APP_SHORTCUTS 注册表（lib/shortcuts.ts）：
// 同一 labelKey 的多个键位（如 Ctrl+P / Ctrl+K）合并为一行。
const ROWS: ReadonlyArray<{ labelKey: string; keys: string }> = APP_SHORTCUTS.reduce<
  Array<{ labelKey: string; keys: string }>
>((rows, def) => {
  const keys = displayShortcut(def.id);
  const existing = rows.find((row) => row.labelKey === def.labelKey);
  if (existing) existing.keys = `${existing.keys} / ${keys}`;
  else rows.push({ labelKey: def.labelKey, keys });
  return rows;
}, []);

/** 键盘快捷键说明对话框：外壳（遮罩/焦点陷阱/标题栏）在 shared-ui 的
 *  ShortcutsDialogShell，这里只保留本端快捷键数据与翻译。 */
export function ShortcutsDialog({ onClose }: Props) {
  const { t } = useTranslation();

  return (
    <ShortcutsDialogShell
      onClose={onClose}
      title={t("shortcuts.title")}
      closeLabel={t("common.close")}
      rows={ROWS.map((row) => ({ id: row.labelKey, label: t(row.labelKey), keys: row.keys }))}
    />
  );
}
