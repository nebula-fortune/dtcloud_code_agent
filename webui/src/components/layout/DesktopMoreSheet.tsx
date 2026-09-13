import type { ReactNode, RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Popover } from "@dtcloud/shared-ui/components/overlay/Popover";

interface DesktopMoreSheetProps {
  onClose: () => void;
  /** 桌面"更多"按钮（定位锚点；Esc 关闭后焦点还原到它）。 */
  anchorRef: RefObject<HTMLElement | null>;
  children: ReactNode;
}

/** 桌面端"更多"浮层：shared Popover（锚定触发按钮，Esc/外点/滚动关闭）。
 *  独立文件以便 ActivityBar 经 React.lazy 引入——Popover/anchoredOverlay
 *  不进 entry chunk，首次打开付出一次 chunk 拉取。 */
export function DesktopMoreSheet({ onClose, anchorRef, children }: DesktopMoreSheetProps) {
  const { t } = useTranslation();
  return (
    <Popover open onClose={onClose} anchorRef={anchorRef} label={t("navigation.moreFeatures")} className="w-80 p-3">
      {children}
    </Popover>
  );
}
