import { useTranslation } from "react-i18next";
import { Modal } from "../overlay/Modal";
import { Icon } from "../Icons";
import { SettingsLayout, type SettingsSection } from "./SettingsLayout";

export interface SettingsModalProps {
  open: boolean;
  onClose: () => void;
  sections: readonly SettingsSection[];
  /** 标题 i18n key，默认 settings.title。 */
  titleKey?: string;
}

/**
 * 设置中心：居中模态大窗（VSCode 风格）。设置项多、表单宽，侧栏面板的
 * 窄空间会让 label 竖排、控件不可用——统一走 Modal xl + sections 宽版布局。
 * 两端共用；sections 由各端组装（外观/模型/性能/关于等）。
 */
export function SettingsModal({ open, onClose, sections, titleKey = "settings.title" }: SettingsModalProps) {
  const { t } = useTranslation();
  return (
    <Modal
      open={open}
      onClose={onClose}
      size="xl"
      position="center"
      label={t(titleKey)}
      className="flex h-[80vh] min-h-[420px] flex-col rounded-xl border border-border-1 bg-surface shadow-xl"
    >
      <header className="flex h-12 shrink-0 items-center justify-between border-b border-border-1 px-5">
        <div className="flex items-center gap-2">
          <Icon name="settings" size={16} className="text-primary" />
          <h2 className="text-sm font-semibold text-content-1">{t(titleKey)}</h2>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label={t("common.close")}
          className="rounded p-1.5 text-content-3 transition-colors hover:bg-surface-2 hover:text-content-1"
        >
          <Icon name="close" size={14} />
        </button>
      </header>
      <div className="min-h-0 flex-1">
        <SettingsLayout sections={sections} mode="sections" titleKey={titleKey} />
      </div>
    </Modal>
  );
}
